//! `hive storage backup move` (OV170-109): copy the backups that earlier versions left in the
//! default folder to the chosen folder, verify every file by SHA-256, and only then remove the
//! old copies. Nothing moves on its own: a preview comes first and `--confirm` needs its digest.
use super::super::{
    io_internal, lock_user_setup, open_canonical_user_root, portable, InstallError,
};
use super::location::{self, BackupLocation};
use super::{read_manifest, success, valid_id, write_private, FILE_LIMIT, MANIFEST};
use crate::ActionResult;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// One regular file of a backup, relative to the backup folder.
struct Copy {
    path: PathBuf,
    digest: String,
}

/// What happens to one old backup.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Plan {
    /// Copy, verify, then remove the old copy.
    Move,
    /// The chosen folder already has the same files; only the old copy is removed.
    AlreadyCopied,
    /// The chosen folder has a different backup with this name; both are left alone.
    Conflict,
    /// The old backup holds something other than folders and regular files; left alone.
    Skipped,
}

impl Plan {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::AlreadyCopied => "already-copied",
            Self::Conflict => "conflict",
            Self::Skipped => "skipped",
        }
    }
}

struct Item {
    name: String,
    files: Vec<Copy>,
    folders: Vec<PathBuf>,
    bytes: u64,
    plan: Plan,
}

/// A date folder (`2026-12-15`) or a dated knowledge backup that earlier Hive versions made.
fn hive_made(folder: &Dir, name: &str) -> Result<bool, InstallError> {
    let dated = name.len() >= 10
        && name.as_bytes()[..10]
            .iter()
            .enumerate()
            .all(|(index, byte)| {
                if index == 4 || index == 7 {
                    *byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            });
    Ok(dated || read_manifest(folder, name)?.is_some())
}

/// Every regular file and folder below `name`; `None` when anything else is inside.
#[allow(clippy::type_complexity)]
fn walk(folder: &Dir, name: &str) -> Result<Option<(Vec<PathBuf>, Vec<PathBuf>)>, InstallError> {
    let mut files = Vec::new();
    let mut folders = vec![PathBuf::from(name)];
    let mut pending = vec![PathBuf::from(name)];
    while let Some(relative) = pending.pop() {
        let directory = folder
            .open_dir(&relative)
            .map_err(|error| io_internal("open", &relative, error))?;
        for entry in directory
            .entries()
            .map_err(|error| io_internal("list", &relative, error))?
        {
            let entry = entry.map_err(|error| io_internal("list", &relative, error))?;
            let kind = entry
                .file_type()
                .map_err(|error| io_internal("inspect", &relative, error))?;
            let path = relative.join(entry.file_name());
            if kind.is_symlink() {
                return Ok(None);
            } else if kind.is_dir() {
                folders.push(path.clone());
                pending.push(path);
            } else if kind.is_file() {
                files.push(path);
            } else {
                return Ok(None);
            }
        }
    }
    files.sort();
    Ok(Some((files, folders)))
}

fn read(folder: &Dir, path: &Path) -> Result<Vec<u8>, InstallError> {
    super::read_optional_regular(folder, path, FILE_LIMIT)?.ok_or_else(|| {
        InstallError::Conflict(format!(
            "{} disappeared while backups were being moved; nothing more was changed",
            portable(path)
        ))
    })
}

fn digests(folder: &Dir, files: &[PathBuf]) -> Result<Vec<Copy>, InstallError> {
    files
        .iter()
        .map(|path| {
            Ok(Copy {
                path: path.clone(),
                digest: sha256_digest(&read(folder, path)?),
            })
        })
        .collect()
}

fn plan(old: &Dir, new: Option<&Dir>) -> Result<Vec<Item>, InstallError> {
    let mut items = Vec::new();
    for entry in old
        .entries()
        .map_err(|error| io_internal("list", Path::new(location::DEFAULT_DIR), error))?
    {
        let entry =
            entry.map_err(|error| io_internal("list", Path::new(location::DEFAULT_DIR), error))?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        // Only what Hive made moves; anything a person put there by hand stays.
        if !valid_id(&name)
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
            || !hive_made(old, &name)?
        {
            continue;
        }
        let Some((paths, folders)) = walk(old, &name)? else {
            items.push(Item {
                name,
                files: Vec::new(),
                folders: Vec::new(),
                bytes: 0,
                plan: Plan::Skipped,
            });
            continue;
        };
        let files = digests(old, &paths)?;
        let mut bytes = 0_u64;
        for path in &paths {
            bytes = bytes.saturating_add(
                old.symlink_metadata(path)
                    .map_err(|error| io_internal("inspect", path, error))?
                    .len(),
            );
        }
        let plan = match new.map(|new| new.symlink_metadata(&name)) {
            None | Some(Err(_)) => Plan::Move,
            Some(Ok(_)) => {
                let new = new.expect("checked above");
                let same = match walk(new, &name)? {
                    Some((existing, _)) if existing == paths => digests(new, &existing)?
                        .iter()
                        .zip(&files)
                        .all(|(left, right)| left.digest == right.digest),
                    _ => false,
                };
                if same {
                    Plan::AlreadyCopied
                } else {
                    Plan::Conflict
                }
            }
        };
        items.push(Item {
            name,
            files,
            folders,
            bytes,
            plan,
        });
    }
    items.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(items)
}

fn preview(items: &[Item]) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            let listing = item.files.iter().fold(String::new(), |mut listing, file| {
                listing.push_str(&portable(&file.path));
                listing.push('\0');
                listing.push_str(&file.digest);
                listing.push('\n');
                listing
            });
            json!({
                "name": item.name,
                "plan": item.plan.as_str(),
                "files": item.files.len(),
                "bytes": item.bytes,
                "digest": sha256_digest(listing.as_bytes()),
            })
        })
        .collect()
}

/// Copy one backup and verify each file; the manifest goes last so that an interrupted copy is
/// an incomplete backup that is never restored.
fn copy(old: &Dir, new: &Dir, item: &Item) -> Result<(), InstallError> {
    let manifest = Path::new(&item.name).join(MANIFEST);
    let (last, rest): (Vec<&Copy>, Vec<&Copy>) =
        item.files.iter().partition(|file| file.path == manifest);
    for file in rest.into_iter().chain(last) {
        let bytes = read(old, &file.path)?;
        if sha256_digest(&bytes) != file.digest {
            return Err(InstallError::Conflict(format!(
                "{} changed after the preview; preview again",
                portable(&file.path)
            )));
        }
        write_private(new, &file.path, &bytes)?;
        if sha256_digest(&read(new, &file.path)?) != file.digest {
            return Err(InstallError::Verification(format!(
                "the copy of {} does not match its SHA-256; the old copy was kept",
                portable(&file.path)
            )));
        }
    }
    Ok(())
}

/// Remove the old copy: the manifest first, so a half-removed backup is never restored, then
/// each file still equal to what was copied, then the emptied folders.
fn remove_old(old: &Dir, item: &Item) -> Result<(), InstallError> {
    let manifest = Path::new(&item.name).join(MANIFEST);
    let (first, rest): (Vec<&Copy>, Vec<&Copy>) =
        item.files.iter().partition(|file| file.path == manifest);
    for file in first.into_iter().chain(rest) {
        if sha256_digest(&read(old, &file.path)?) != file.digest {
            return Err(InstallError::Conflict(format!(
                "{} changed while it was moved; it was kept",
                portable(&file.path)
            )));
        }
        old.remove_file(&file.path)
            .map_err(|error| io_internal("remove", &file.path, error))?;
    }
    let mut folders = item.folders.clone();
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
    for folder in folders {
        old.remove_dir(&folder)
            .map_err(|error| io_internal("remove", &folder, error))?;
    }
    Ok(())
}

fn relocate(user_root: &Path, confirm: Option<&str>) -> Result<ActionResult, InstallError> {
    let (_, root) = open_canonical_user_root(user_root)?;
    let _lease = confirm
        .map(|_| lock_user_setup(&root).map_err(InstallError::Conflict))
        .transpose()?;
    let target = location::load(&root)?;
    if target == BackupLocation::Default {
        return Err(InstallError::Input(
            "no other backup folder is set, so there is nothing to move. Choose one with `hive setup --scope user --section backup`"
                .to_owned(),
        ));
    }
    let Some(old) = BackupLocation::Default.open(&root, false)? else {
        let mut result = success(
            "MoveHiveBackups",
            "hive.backup-move-previewed",
            "the default backup folder does not exist; nothing to move",
        );
        result.data =
            Some(json!({"from": location::DEFAULT_DIR, "to": target.label(), "items": []}));
        return Ok(result);
    };
    let new = target.open(&root, confirm.is_some())?;
    let items = plan(&old, new.as_ref())?;
    let shown = preview(&items);
    let approval = sha256_digest(
        json!([location::DEFAULT_DIR, target.label(), shown])
            .to_string()
            .as_bytes(),
    );
    let movable = items
        .iter()
        .any(|item| matches!(item.plan, Plan::Move | Plan::AlreadyCopied));

    let Some(confirm) = confirm else {
        let mut result = success(
            "MoveHiveBackups",
            "hive.backup-move-previewed",
            "backup move preview only; nothing was changed",
        );
        if movable {
            result.next_action = Some(format!(
                "hive storage backup move --user-root \"{}\" --confirm {approval}",
                user_root.display()
            ));
        }
        result.data = Some(json!({"from": location::DEFAULT_DIR, "to": target.label(),
            "items": shown, "approval_digest": approval}));
        return Ok(result);
    };
    if confirm != approval {
        return Err(InstallError::Conflict(
            "backups changed after the move preview; preview again. Nothing was moved".to_owned(),
        ));
    }
    let new = new.ok_or_else(|| {
        InstallError::Conflict(format!(
            "cannot open the backup folder {}; nothing was moved",
            target.label()
        ))
    })?;
    apply(&old, &new, &target, &items)
}

/// Move every planned backup, one at a time; a failure keeps the old copy of that backup and
/// of every one after it.
fn apply(
    old: &Dir,
    new: &Dir,
    target: &BackupLocation,
    items: &[Item],
) -> Result<ActionResult, InstallError> {
    let mut result = success(
        "MoveHiveBackups",
        "hive.backups-moved",
        "old backups were copied, verified by SHA-256 and then removed from the default folder",
    );
    let mut moved = Vec::new();
    for item in items
        .iter()
        .filter(|item| matches!(item.plan, Plan::Move | Plan::AlreadyCopied))
    {
        let step = (|| {
            if item.plan == Plan::Move {
                copy(old, new, item)?;
            }
            remove_old(old, item)
        })();
        if let Err(error) = step {
            let done = if moved.is_empty() {
                String::new()
            } else {
                format!("; already moved: {}", moved.join(", "))
            };
            return Err(error.with_suffix(&format!(
                "{done}. Old copies that were not moved are kept in {}",
                location::DEFAULT_DIR
            )));
        }
        result
            .changed_paths
            .push(portable(&target.entry(&item.name)));
        result
            .changed_paths
            .push(portable(&BackupLocation::Default.entry(&item.name)));
        moved.push(item.name.clone());
    }
    result.data = Some(json!({"from": location::DEFAULT_DIR, "to": target.label(),
        "moved": moved,
        "left": items.iter()
            .filter(|item| matches!(item.plan, Plan::Conflict | Plan::Skipped))
            .map(|item| json!({"name": item.name, "plan": item.plan.as_str()}))
            .collect::<Vec<_>>()}));
    Ok(result)
}

pub(crate) fn move_command(user_root: &Path, confirm: Option<&str>) -> ActionResult {
    relocate(user_root, confirm)
        .unwrap_or_else(|error| super::super::failure("MoveHiveBackups", &error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PROJECTS: &str = ".hive/config/projects.yml";

    fn chosen(user: &Path, folder: &Path) {
        let setup = user.join(".hive/config/user-setup.yml");
        let old = fs::read_to_string(&setup).unwrap_or_default();
        fs::write(
            setup,
            format!("{old}backup:\n  location: '{}'\n", folder.display()),
        )
        .unwrap();
    }

    #[test]
    fn old_backups_move_only_after_a_confirmed_preview() {
        let user = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let other_path = other.path().canonicalize().unwrap().join("chosen");
        let (user_path, root) = open_canonical_user_root(user.path()).unwrap();
        fs::create_dir_all(user_path.join(".hive/config")).unwrap();
        fs::write(user_path.join(PROJECTS), b"two projects\n").unwrap();
        let saved = super::super::create(&root, "install", Vec::new())
            .unwrap()
            .unwrap();
        let id = saved.file_name().unwrap().to_str().unwrap().to_owned();
        // A folder a person made by hand never moves.
        fs::create_dir_all(user_path.join("hive-backups/my-notes")).unwrap();
        fs::write(user_path.join("hive-backups/my-notes/a.txt"), b"mine").unwrap();
        // An older dated backup without a manifest moves whole.
        fs::create_dir_all(user_path.join("hive-backups/2026-01-01/project-claims/x")).unwrap();
        fs::write(
            user_path.join("hive-backups/2026-01-01/project-claims/x/claimed.bin"),
            b"claim",
        )
        .unwrap();

        assert!(relocate(&user_path, None).is_err(), "no folder chosen yet");
        chosen(&user_path, &other_path);

        let listed = super::super::list(&user_path).unwrap().data.unwrap();
        assert_eq!(listed["items"], json!([]));
        assert_eq!(listed["old_items"][0]["name"], id);

        let preview = relocate(&user_path, None).unwrap();
        assert!(!other_path.exists(), "a preview changes nothing");
        let approval = preview.data.unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(relocate(&user_path, Some("sha256:wrong")).is_err());

        let moved = relocate(&user_path, Some(&approval)).unwrap();
        assert_eq!(moved.data.unwrap()["moved"], json!(["2026-01-01", id]));
        assert_eq!(
            fs::read(other_path.join(&id).join("files").join(PROJECTS)).unwrap(),
            b"two projects\n"
        );
        assert_eq!(
            fs::read(other_path.join("2026-01-01/project-claims/x/claimed.bin")).unwrap(),
            b"claim"
        );
        assert!(!user_path.join("hive-backups").join(&id).exists());
        assert!(!user_path.join("hive-backups/2026-01-01").exists());
        assert!(user_path.join("hive-backups/my-notes/a.txt").exists());

        // The moved backup is listed and restored from the chosen folder.
        let listed = super::super::list(&user_path).unwrap().data.unwrap();
        assert_eq!(listed["items"][0]["name"], id);
        fs::write(user_path.join(PROJECTS), b"projects: []\n").unwrap();
        let approval = super::super::restore(&user_path, &id, None, None)
            .unwrap()
            .data
            .unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        super::super::restore(&user_path, &id, None, Some(&approval)).unwrap();
        assert_eq!(
            fs::read(user_path.join(PROJECTS)).unwrap(),
            b"two projects\n"
        );
    }

    #[test]
    fn a_different_backup_with_the_same_name_is_left_alone() {
        let user = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let other_path = other.path().canonicalize().unwrap().join("chosen");
        let (user_path, _) = open_canonical_user_root(user.path()).unwrap();
        fs::create_dir_all(user_path.join("hive-backups/2026-01-01")).unwrap();
        fs::write(user_path.join("hive-backups/2026-01-01/a.bin"), b"old").unwrap();
        fs::create_dir_all(other_path.join("2026-01-01")).unwrap();
        fs::write(other_path.join("2026-01-01/a.bin"), b"different").unwrap();
        fs::create_dir_all(user_path.join(".hive/config")).unwrap();
        chosen(&user_path, &other_path);
        let preview = relocate(&user_path, None).unwrap();
        assert_eq!(preview.next_action, None);
        assert_eq!(preview.data.unwrap()["items"][0]["plan"], "conflict");
        // Same bytes on both sides: only the old copy goes.
        fs::write(other_path.join("2026-01-01/a.bin"), b"old").unwrap();
        let approval = relocate(&user_path, None).unwrap().data.unwrap()["approval_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        relocate(&user_path, Some(&approval)).unwrap();
        assert!(!user_path.join("hive-backups/2026-01-01").exists());
        assert_eq!(
            fs::read(other_path.join("2026-01-01/a.bin")).unwrap(),
            b"old"
        );
    }
}
