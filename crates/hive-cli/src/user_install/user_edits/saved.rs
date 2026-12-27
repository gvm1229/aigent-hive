//! Which files of the user Hive saved, and whether a result named them (OV170-420, OV170-422).
//!
//! Claude Code and Codex load a plugin copy of their own and delete it when Hive registers the
//! plugin again or removes it. A Hive file changed there is an edit ([`super::host_copies`]), but
//! a file the user added there was lost without a word. [`save_added`] copies such files to the
//! folder of the changed files before Hive asks the host for anything, from every version folder
//! the host still has. What cannot be copied (a link, a huge file, one without the right to read
//! it) moves, unread, to `.hive/quarantine/`. A file that can do neither stops this host.
//!
//! [`LIST`] holds every saved file, where it was and where its copy is. An entry that no result
//! named yet waits for the next one ([`name_new`]), so no step in between has to carry it, and a
//! run that was cut off is caught up on. A removal names every copy that still exists
//! ([`name_kept`]).

use std::cell::{LazyCell, OnceCell};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    claim_recovery, copy_path, host_copies, is_managed_ownership, json_line, load as load_ledger,
    manifest_relative, plan_digest, plugin_shape, read_installed_manifest, read_optional_regular,
    record_recovery, save, sha256_digest, InstallError, UserHost, ANTIGRAVITY_SOURCE_RELATIVE,
    FOLDER, HOSTS, MAX_USER_FILE_BYTES, OWN,
};
use crate::user_install::{capability_parent, open_user_root_for_setup, portable};
use crate::ActionResult;

pub(in crate::user_install) const LIST: &str = ".hive/backups/user-edits/saved.json";
/// What the refusal of a file that can neither be copied nor moved starts with.
pub(in crate::user_install) const UNSAVED: &str = "a file you added to the plugin copy of ";
/// The machine result of an update has an 8 KiB budget. The list names what is not shown.
const SHOWN: usize = 20;
/// A folder with more than this moves as a whole instead of being copied file by file.
const MOST_FILES: usize = 1_000;
const MOST_BYTES: u64 = 256 * 1024 * 1024;
/// What Claude Code itself writes into a version folder.
const OF_THE_HOST: [&str; 2] = [".orphaned_at", ".in_use"];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Added,
    Edited,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Saved {
    host: UserHost,
    path: String,
    kind: Kind,
    /// `None`: moved unread.
    digest: Option<String>,
    /// Where the copy, or the moved file, is.
    copy: String,
    /// The same file is still where it was found. Once it is gone, the same content there again
    /// is a new file of the user.
    there: bool,
    /// A result named it.
    named: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct List {
    schema_version: u32,
    files: Vec<Saved>,
}

impl List {
    /// A damaged list only means that the files are named once more.
    fn load(root: &Dir) -> Self {
        read_optional_regular(root, Path::new(LIST), MAX_USER_FILE_BYTES)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|list| list.schema_version == 1)
            .unwrap_or_default()
    }

    fn store(&mut self, root: &Dir) -> Result<(), InstallError> {
        if let Err(InstallError::Conflict(_)) =
            read_optional_regular(root, Path::new(LIST), MAX_USER_FILE_BYTES)
        {
            claim_recovery::set_aside(root, Path::new(LIST))?;
        }
        self.schema_version = 1;
        self.files.sort_by(|left, right| {
            (left.host.as_str(), &left.path, &left.copy).cmp(&(
                right.host.as_str(),
                &right.path,
                &right.copy,
            ))
        });
        save(root, Path::new(LIST), &json_line(self)?)
    }

    fn position(&self, host: UserHost, path: &str, digest: Option<&str>) -> Option<usize> {
        self.files.iter().position(|file| {
            file.host == host && file.path == path && file.digest.as_deref() == digest
        })
    }

    /// Adds a file, or notes that it is there again.
    fn put(&mut self, file: Saved) {
        match self.position(file.host, &file.path, file.digest.as_deref()) {
            Some(index) if self.files[index].there => {}
            Some(index) => self.files[index] = file,
            None => self.files.push(file),
        }
    }

    /// Brings the list in line with the disk and with the list of the changed files.
    fn refresh(&mut self, root: &Dir) {
        let edits = load_ledger(root).files;
        self.files
            .retain(|file| record_recovery::exists(root, Path::new(&file.copy)));
        for file in &mut self.files {
            file.there = file.there
                && if in_cache(file.host, &file.path) {
                    record_recovery::exists(root, Path::new(&file.path))
                } else {
                    edits.iter().any(|edit| {
                        edit.host == file.host
                            && edit.path == file.path
                            && std::iter::once(&edit.edited_digest)
                                .chain(&edit.others)
                                .any(|digest| Some(digest) == file.digest.as_ref())
                    })
                };
        }
        for edit in &edits {
            for digest in std::iter::once(&edit.edited_digest).chain(&edit.others) {
                let copy = copy_path(&edit.path, digest);
                if record_recovery::exists(root, Path::new(&copy)) {
                    self.put(Saved {
                        host: edit.host,
                        path: edit.path.clone(),
                        kind: if edit.original_digest == OWN {
                            Kind::Added
                        } else {
                            Kind::Edited
                        },
                        digest: Some(digest.clone()),
                        copy,
                        there: true,
                        named: false,
                    });
                }
            }
        }
    }
}

fn in_cache(host: UserHost, path: &str) -> bool {
    host_copies::cache_of(host).is_some_and(|(_, cache)| Path::new(path).starts_with(cache))
}

/// The name differs from the copies of changed files: those also say which bytes at a path of
/// Hive are the user's, and an added file says nothing about that.
fn copy_of_added(path: &str, digest: &str) -> String {
    let copy = copy_path(path, digest);
    copy.strip_prefix(&format!("{FOLDER}/"))
        .map_or_else(|| copy.clone(), |name| format!("{FOLDER}/added-{name}"))
}

/// Something the user added to a host's own copy.
struct Found {
    path: PathBuf,
    /// `None`: it cannot be copied.
    digest: Option<String>,
}

/// One item, file by file.
#[derive(Default)]
struct Contents {
    files: Vec<PathBuf>,
    /// Links, huge files, folders that do not open and names that are no text.
    other: Vec<PathBuf>,
    bytes: u64,
}

impl Contents {
    /// `false`: too much to copy.
    fn add(&mut self, parent: &Dir, name: &OsStr, path: &Path) -> bool {
        let Ok(metadata) = parent.symlink_metadata(name) else {
            return true;
        };
        let link = metadata.file_type().is_symlink();
        if metadata.is_dir() && !link {
            let entries = parent
                .open_dir_nofollow(name)
                .and_then(|folder| Ok((folder.entries()?.collect::<Result<Vec<_>, _>>()?, folder)));
            let Ok((entries, folder)) = entries else {
                self.other.push(path.to_path_buf());
                return true;
            };
            return entries.into_iter().all(|entry| {
                let name = entry.file_name();
                self.add(&folder, &name, &path.join(&name))
            });
        }
        if metadata.is_file()
            && !link
            && metadata.len() <= MAX_USER_FILE_BYTES
            && path.to_str().is_some()
        {
            self.bytes = self.bytes.saturating_add(metadata.len());
            self.files.push(path.to_path_buf());
        } else {
            self.other.push(path.to_path_buf());
        }
        self.files.len() + self.other.len() <= MOST_FILES && self.bytes <= MOST_BYTES
    }
}

/// The files of the install record, below the plugin folder. None when it cannot be trusted.
fn recorded_names(root: &Dir, host: UserHost, source: &str) -> BTreeSet<String> {
    read_installed_manifest(root, &manifest_relative(host), host)
        .ok()
        .flatten()
        .filter(|manifest| manifest.plan_digest == plan_digest(manifest))
        .map_or_else(BTreeSet::new, |manifest| {
            let paths = manifest
                .entries
                .iter()
                .filter(|entry| is_managed_ownership(&entry.ownership))
                .map(|entry| entry.path.as_str());
            plugin_shape::names_in(paths, source)
        })
}

/// What the user added to the copies `host` made of Hive's plugin folder, in every version folder
/// it still has. Reads only. Nothing while Hive is not installed for the host.
fn look(root: &Dir, host: UserHost) -> Result<Vec<Found>, InstallError> {
    let Some((source, cache)) = host_copies::cache_of(host) else {
        return Ok(Vec::new());
    };
    if !record_recovery::exists(root, Path::new(source))
        && !record_recovery::exists(root, &manifest_relative(host))
    {
        return Ok(Vec::new());
    }
    let Some(directory) = plugin_shape::open_folder(root, cache) else {
        return Ok(Vec::new());
    };
    let evidence = LazyCell::new(|| record_recovery::Evidence::of_installs(root, host));
    let recorded = recorded_names(root, host, source);
    // An older copy also holds files that only earlier releases shipped.
    let shipped = LazyCell::new(|| {
        let paths = evidence.paths();
        let mut names = plugin_shape::names_in(paths.iter().map(String::as_str), source);
        names.extend(recorded.iter().cloned());
        names
    });
    let current = host_copies::current_folder(root, host)?;
    let mut found = Vec::new();
    for entry in directory.entries().into_iter().flatten().flatten() {
        let name = entry.file_name();
        let whole = Path::new(cache).join(&name);
        let folder = name
            .to_str()
            .filter(|_| {
                directory
                    .symlink_metadata(&name)
                    .is_ok_and(|kind| kind.is_dir() && !kind.file_type().is_symlink())
            })
            .map(|name| format!("{cache}/{name}"));
        let items = match &folder {
            None => vec![whole],
            Some(folder) if current.as_ref() == Some(folder) && !recorded.is_empty() => {
                plugin_shape::added(root, folder, &recorded)
            }
            Some(folder) => plugin_shape::added(root, folder, &shipped),
        };
        for item in items {
            let inside = folder.as_ref().and_then(|own| item.strip_prefix(own).ok());
            if inside
                .and_then(|inside| inside.iter().next())
                .is_some_and(|first| OF_THE_HOST.iter().any(|own| first == *own))
            {
                continue;
            }
            let mut contents = Contents::default();
            let copyable = match (item.parent(), item.file_name()) {
                (Some(_), Some(name)) => match capability_parent(root, &item, false)? {
                    Some((parent, _)) => contents.add(&parent, name, &item),
                    None => continue,
                },
                _ => continue,
            };
            if !copyable {
                found.push(Found {
                    path: item,
                    digest: None,
                });
                continue;
            }
            for path in contents.files {
                let digest = match read_optional_regular(root, &path, MAX_USER_FILE_BYTES) {
                    Ok(Some(bytes)) => Some(sha256_digest(&bytes)),
                    Ok(None) => continue,
                    Err(_) => None,
                };
                // An older release may have shipped exactly this.
                let hives = digest.as_ref().is_some_and(|digest| {
                    folder
                        .as_ref()
                        .and_then(|folder| path.strip_prefix(folder).ok())
                        .map(|inside| format!("{source}/{}", portable(inside)))
                        .is_some_and(|known| {
                            evidence.knows_path(&known) && evidence.proves(&known, digest)
                        })
                });
                if !hives {
                    found.push(Found { path, digest });
                }
            }
            found.extend(
                contents
                    .other
                    .into_iter()
                    .map(|path| Found { path, digest: None }),
            );
        }
    }
    found.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(found)
}

/// Saves what the user added to `host`'s own copies. The caller holds the setup lock and has not
/// asked the host for anything yet. Doing it again changes nothing.
pub(in crate::user_install) fn save_added(root: &Dir, host: UserHost) -> Result<(), InstallError> {
    let found = look(root, host)?;
    if found.is_empty() {
        return Ok(());
    }
    let mut list = List::load(root);
    let before = list.clone();
    list.refresh(root);
    let quarantine = OnceCell::new();
    for item in found {
        let path = portable(&item.path);
        if item.digest.is_some() {
            // Read once more: the user may write to it right now.
            if let Ok(Some(bytes)) = read_optional_regular(root, &item.path, MAX_USER_FILE_BYTES) {
                let digest = sha256_digest(&bytes);
                let copy = copy_of_added(&path, &digest);
                save(root, Path::new(&copy), &bytes)?;
                list.put(Saved {
                    host,
                    path,
                    kind: Kind::Added,
                    digest: Some(digest),
                    copy,
                    there: true,
                    named: false,
                });
                continue;
            }
        }
        if quarantine.get().is_none() {
            let _ = quarantine.set(claim_recovery::quarantine_folder(plugin_shape::ADDED)?);
        }
        let target = quarantine
            .get()
            .map_or_else(PathBuf::new, |folder| folder.join(&item.path));
        list.files
            .retain(|file| file.digest.is_some() || file.host != host || file.path != path);
        list.put(Saved {
            host,
            path: path.clone(),
            kind: Kind::Added,
            digest: None,
            copy: portable(&target),
            there: false,
            named: false,
        });
        // First the note: a run that stops after the move still names the file later.
        list.store(root)?;
        claim_recovery::move_aside(root, &item.path, &target).map_err(|error| {
            InstallError::Conflict(format!(
                "{UNSAVED}{} can be neither copied nor moved, so that copy was left as it is: {path}: {}",
                host.as_str(),
                error.message()
            ))
        })?;
    }
    if list == before {
        return Ok(());
    }
    list.store(root)
}

/// An item that [`plugin_shape`] moved out of a plugin folder. That step names it itself; the
/// note lets a later removal say where it is. Without the note only that is lost.
pub(in crate::user_install) fn note_moved(root: &Dir, host: UserHost, path: &str, target: &str) {
    let mut list = List::load(root);
    list.files.push(Saved {
        host,
        path: path.to_owned(),
        kind: Kind::Added,
        digest: None,
        copy: target.to_owned(),
        there: false,
        named: true,
    });
    let _ = list.store(root);
}

/// The files that [`save_added`] would save now. Reads only.
pub(in crate::user_install) fn unsaved(root: &Dir, host: UserHost) -> Vec<String> {
    let mut list = List::load(root);
    list.refresh(root);
    look(root, host)
        .unwrap_or_default()
        .into_iter()
        .map(|found| (portable(&found.path), found.digest))
        .filter(|(path, digest)| {
            digest.is_none()
                || !list
                    .position(host, path, digest.as_deref())
                    .is_some_and(|index| list.files[index].there)
        })
        .map(|(path, _)| path)
        .collect()
}

/// After the host replaced or dropped its copy: what is gone there counts as new when it comes
/// back. A failure only means that the next look notes it.
pub(in crate::user_install) fn note_new_copy(root: &Dir) {
    let mut list = List::load(root);
    let before = list.clone();
    list.refresh(root);
    if list != before {
        let _ = list.store(root);
    }
}

/// The host and the path below its plugin folder; with the version for a copy of the host.
fn label(host: UserHost, path: &str) -> String {
    let host_name = host.as_str();
    let source = match host {
        UserHost::Antigravity => ANTIGRAVITY_SOURCE_RELATIVE.to_owned(),
        _ => format!(".hive/marketplaces/{host_name}/plugins/aigent-hive"),
    };
    let short = host_copies::cache_of(host)
        .map(|(_, cache)| cache)
        .into_iter()
        .chain([source.as_str()])
        .find_map(|folder| path.strip_prefix(folder)?.strip_prefix('/'));
    format!("{host_name} {}", short.unwrap_or(path))
}

fn joined(parts: &[String], korean: bool) -> String {
    let shown = parts[..parts.len().min(SHOWN)].join(", ");
    match (parts.len().saturating_sub(SHOWN), korean) {
        (0, _) => shown,
        (more, true) => format!("{shown} 외 {more}개(전체 목록: {LIST})"),
        (more, false) => format!("{shown} and {more} more (full list: {LIST})"),
    }
}

/// Each file with the place of its copy: the name inside [`FOLDER`], or the whole path.
fn with_copies(files: &[&Saved], korean: bool) -> String {
    let parts = files
        .iter()
        .map(|file| {
            let copy = file
                .copy
                .strip_prefix(&format!("{FOLDER}/"))
                .unwrap_or(&file.copy);
            format!("{} → {copy}", label(file.host, &file.path))
        })
        .collect::<Vec<_>>();
    joined(&parts, korean)
}

fn append(result: &mut ActionResult, text: &str) {
    if !result.message.ends_with(['.', '!', '?']) {
        result.message.push('.');
    }
    result.message.push(' ');
    result.message.push_str(text);
}

fn sentence(files: &[&Saved], korean: bool) -> String {
    let (copied, moved): (Vec<&Saved>, Vec<&Saved>) =
        files.iter().partition(|file| file.digest.is_some());
    let mut text = Vec::new();
    if !copied.is_empty() {
        let (count, names) = (copied.len(), with_copies(&copied, korean));
        text.push(if korean {
            format!("직접 고치거나 넣은 파일 {count}개의 사본을 {FOLDER}에 저장했습니다: {names}.")
        } else {
            format!(
                "Copies of {count} file(s) you changed or added are saved in {FOLDER}: {names}."
            )
        });
    }
    if !moved.is_empty() {
        let (count, names) = (moved.len(), with_copies(&moved, korean));
        text.push(if korean {
            format!("직접 넣은 항목 중 복사할 수 없는 {count}개는 지우지 않고 옮겼습니다: {names}.")
        } else {
            format!("{count} item(s) you added could not be copied, so they were moved and not deleted: {names}.")
        });
    }
    text.join(" ")
}

/// Names every saved file that no result named yet, once. The caller holds the setup lock; when
/// the note cannot be written, the next result names the files again.
pub(super) fn name_new(user_root: &Path, korean: bool, result: &mut ActionResult) {
    let Ok(root) = open_user_root_for_setup(user_root) else {
        return;
    };
    let mut list = List::load(&root);
    let before = list.clone();
    list.refresh(&root);
    let new = list
        .files
        .iter()
        .filter(|file| !file.named)
        .collect::<Vec<_>>();
    if !new.is_empty() {
        let text = sentence(&new, korean);
        append(result, &text);
        let count = new.len();
        result.data.get_or_insert_with(|| json!({}))["saved_user_files"] =
            json!({"count": count, "folder": FOLDER, "list": LIST});
        // An older updater shows only this line of the result.
        if result.exit_code == 0 {
            let line = if korean {
                format!("직접 고치거나 넣은 파일 {count}개의 사본 위치: {FOLDER}")
            } else {
                format!("Copies of {count} file(s) you changed or added: {FOLDER}")
            };
            result.next_action = Some(match result.next_action.take() {
                Some(next) => format!("{next}; {line}"),
                None => line,
            });
        }
    }
    for file in &mut list.files {
        file.named = true;
    }
    if list != before {
        let _ = list.store(&root);
    }
}

/// A removal names every copy that still exists, also those an earlier command saved.
pub(in crate::user_install) fn name_kept(
    user_root: &Path,
    korean: bool,
    removed: bool,
    result: &mut ActionResult,
) {
    let Ok(root) = open_user_root_for_setup(user_root) else {
        return;
    };
    let mut list = List::load(&root);
    let before = list.clone();
    list.refresh(&root);
    if !list.files.is_empty() {
        let files = list.files.iter().collect::<Vec<_>>();
        let (count, names) = (files.len(), with_copies(&files, korean));
        let text = if korean {
            format!("직접 고치거나 넣은 파일의 사본 {count}개가 남아 있습니다. 위치는 {FOLDER}이고, 다른 곳에 있으면 전체 경로로 적었습니다: {names}.")
        } else {
            format!("{count} saved copies of files you changed or added stay on this computer, in {FOLDER} or at the full path shown: {names}.")
        };
        append(result, &text);
        result.data.get_or_insert_with(|| json!({}))["saved_copies"] = files
            .iter()
            .map(|file| json!({"host": file.host.as_str(), "path": file.path, "copy": file.copy}))
            .collect();
    }
    // A preview writes nothing.
    if !removed {
        return;
    }
    for file in &mut list.files {
        file.named = true;
    }
    if list != before {
        let _ = list.store(&root);
    }
}

/// A preview names what the command would save first.
pub(in crate::user_install) fn name_planned(
    files: &[(UserHost, String)],
    korean: bool,
    result: &mut ActionResult,
) {
    if files.is_empty() {
        return;
    }
    let labels = files
        .iter()
        .map(|(host, path)| label(*host, path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let (count, names) = (labels.len(), joined(&labels, korean));
    let text = if korean {
        format!("실행하면 직접 고치거나 넣은 파일 {count}개의 사본을 먼저 {FOLDER}에 저장합니다: {names}.")
    } else {
        format!("Running it first saves copies of {count} file(s) you changed or added in {FOLDER}: {names}.")
    };
    append(result, &text);
    result.data.get_or_insert_with(|| json!({}))["files_to_save"] = files
        .iter()
        .map(|(host, path)| json!({"host": host.as_str(), "path": path}))
        .collect();
}

/// Every changed or added file of `hosts` that an apply would save first. Reads only.
pub(in crate::user_install) fn planned(root: &Dir, hosts: &[UserHost]) -> Vec<(UserHost, String)> {
    let mut files = Vec::new();
    for host in HOSTS.into_iter().filter(|host| hosts.contains(host)) {
        let mut paths = super::edited_paths(root, host)
            .into_iter()
            .chain(host_copies::paths_changed_in_copy(root, host))
            .collect::<BTreeSet<_>>();
        paths.extend(unsaved(root, host));
        files.extend(paths.into_iter().map(|path| (host, path)));
    }
    files
}
