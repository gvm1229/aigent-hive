//! OV170-307: a project whose Hive upgrade stopped part-way and that Hive cannot finish alone.
//!
//! [`project_stall`] is the one judgement of that state. `hive project repair`, `hive doctor`,
//! the session-start line and the first-run report all ask it, so they never disagree. It only
//! reads. An interrupted upgrade that `--recover` or the first run finishes is not a stall.
//!
//! `hive project repair` writes the material an AI agent needs (each file before the upgrade,
//! as this Hive writes it, and now) into an ignored folder. `--finish <decisions>` takes one
//! decision per file, backs the project up, and completes the conversion or puts every byte
//! back. `repair_id` only rejects decisions made for an older state; it approves nothing.
use super::{
    canonical_json, capability_parent, claim_directory_path, claim_quarantine_name, extract_marker,
    io_error, is_development_base, is_prior_package, is_shared, keep_local_line_ends,
    ledger_package, lf_line_ends, open_target_capability, package_relation, partly_written_files,
    protection, read_base_ledger, read_bounded_optional, read_full_optional, read_mergeable,
    replace_marker, sync, unexplained_files, validate_journal, BaseLedger, PackageRelation,
    ProjectEvidence, ProjectResult, UpgradeJournal, BASE_PATH, CLOSE_HOLDER, JOURNAL_PATH,
    MAX_LEDGER_BYTES,
};
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use hive_core::held_file;
use hive_core::project_store::{
    lock_contents, stored, Home, ANSWERS_PATH, LOCK_PATH, SETTINGS_PATH, STORED,
};
use hive_core::{ensure_consumer_target, is_hive_directive_projection_path, sha256_digest};
use hive_update::{three_way_merge, three_way_merge_hive_directive, UpdateError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::user_setup::InterfaceLanguage;

/// Result code of a project that needs the repair.
pub(crate) const NEEDED: &str = "hive.project-repair-needed";

/// Why Hive cannot finish the upgrade alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum StallReason {
    /// A file changed after the upgrade stopped.
    UserEdited,
    /// The record of the stopped upgrade, or its backup, cannot be read.
    JournalDamaged,
    /// Files hold this Hive's text, the installed record an earlier one, and no upgrade record
    /// is left.
    HalfApplied,
}

/// A stopped upgrade that needs decisions, with the files that caused it (empty when unknown).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectStall {
    pub(crate) reason: StallReason,
    pub(crate) files: Vec<String>,
}

/// The stall of one project, or `None` when Hive finishes or has nothing to finish. Reads the
/// journal first; without one, only what an upgrade itself wrote proves it stopped part-way: a
/// file with this Hive's text (OV170-346), or settings still in their old files (OV170-350),
/// which stays true when every file changed since. A local edit, a Skill a host plugin provides and the record of a development
/// build are no stall: the ordinary sync handles them.
pub(crate) fn project_stall(target: &Path) -> Option<ProjectStall> {
    let dir = open_target_capability(target).ok()?;
    if journal_held(&dir).is_some() {
        return None;
    }
    match journal(&dir) {
        JournalState::Damaged => Some(ProjectStall {
            reason: StallReason::JournalDamaged,
            files: Vec::new(),
        }),
        JournalState::Valid(journal) => journal_stall(&dir, &journal),
        JournalState::None => {
            let ledger = read_base_ledger(&dir, None).ok()??;
            let files = unexplained_files(&dir, &ledger).ok()?;
            if !files.is_empty() {
                return Some(ProjectStall {
                    reason: StallReason::HalfApplied,
                    files: present(&dir, files),
                });
            }
            if !is_prior_package(&ledger) || is_development_base(&ledger) {
                return None;
            }
            let files = partly_written_files(&dir, &ledger).ok()?;
            (!files.is_empty()).then_some(ProjectStall {
                reason: StallReason::HalfApplied,
                files,
            })
        }
    }
}

/// Whether a recovery or repair of this project can still read its upgrade backups, however old
/// they are.
pub(crate) fn needs_backups(target: &Path) -> bool {
    open_target_capability(target).is_ok_and(|dir| !matches!(journal(&dir), JournalState::None))
        || project_stall(target).is_some()
}

impl StallReason {
    fn words(self, ko: bool) -> &'static str {
        match (self, ko) {
            (Self::UserEdited, true) => "멈춘 뒤 파일이 바뀜",
            (Self::UserEdited, false) => "a file changed after it stopped",
            (Self::JournalDamaged, true) => "갱신 기록이 손상됨",
            (Self::JournalDamaged, false) => "its record is damaged",
            (Self::HalfApplied, true) => "일부 파일만 바뀜",
            (Self::HalfApplied, false) => "only some files were changed",
        }
    }
}

/// The command that starts the repair of one project.
fn command(target: &Path) -> String {
    format!("hive project repair --target \"{}\"", target.display())
}

/// One stopped project for a report a person reads: what repairs it, and the command.
pub(crate) fn report_line(target: &Path, stall: &ProjectStall, ko: bool) -> String {
    let (path, why, command) = (target.display(), stall.reason.words(ko), command(target));
    if ko {
        format!("{path}의 갱신이 중간에 멈춤({why}). 이 프로젝트에서 AI 에이전트 세션을 열면 자동으로 고쳐짐. 직접 시작: `{command}`")
    } else {
        format!("the upgrade of {path} stopped part-way ({why}); open an AI agent session in that project and it is repaired. To start it yourself: `{command}`")
    }
}

/// A failed project command names the repair when that is what the project needs.
pub(super) fn point_to_repair(target: &Path, result: &mut ProjectResult) {
    if result.exit_code != 0 && project_stall(target).is_some() {
        result.next_action = Some(format!("repair the stopped upgrade: `{}`", command(target)));
    }
}

pub(super) enum JournalState {
    None,
    Damaged,
    Valid(UpgradeJournal),
}

/// The files that exist: a stopped upgrade can name many that it never wrote (OV170-409).
pub(super) fn present(dir: &Dir, mut files: Vec<String>) -> Vec<String> {
    files.retain(|path| dir.symlink_metadata(path).is_ok());
    files
}

/// The error of a journal that another program keeps open. Its content is unknown, not damaged.
fn journal_held(dir: &Dir) -> Option<UpdateError> {
    read_bounded_optional(dir, Path::new(JOURNAL_PATH), MAX_LEDGER_BYTES)
        .err()
        .filter(|error| error.to_string().contains(held_file::HELD))
}

/// The upgrade journal at its own path or, when it was being replaced, in its claim folder.
pub(super) fn journal(dir: &Dir) -> JournalState {
    let path = Path::new(JOURNAL_PATH);
    let read = |path: &Path| read_bounded_optional(dir, path, MAX_LEDGER_BYTES);
    let bytes = match read(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => match claimed_bytes(dir, path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return JournalState::None,
            Err(_) => return JournalState::Damaged,
        },
        Err(_) => return JournalState::Damaged,
    };
    serde_json::from_slice::<UpgradeJournal>(&bytes)
        .ok()
        .filter(|journal| {
            validate_journal(journal).is_ok()
                && canonical_json(journal).is_ok_and(|canonical| canonical == bytes)
        })
        .map_or(JournalState::Damaged, JournalState::Valid)
}

/// The bytes a project path holds now; a file caught between two versions is in its claim.
pub(super) fn current_bytes(dir: &Dir, path: &str) -> Result<Option<Vec<u8>>, UpdateError> {
    let relative = Path::new(path);
    match read_full_optional(dir, relative)? {
        Some(bytes) => Ok(Some(bytes)),
        None => claimed_bytes(dir, relative),
    }
}

/// `claimed.bin` of the claim folder beside `relative`: the file as it was when Hive took it.
fn claimed_bytes(dir: &Dir, relative: &Path) -> Result<Option<Vec<u8>>, UpdateError> {
    let Some((parent, _)) = capability_parent(dir, relative, false)? else {
        return Ok(None);
    };
    match parent.open_dir_nofollow(claim_quarantine_name(relative)?) {
        Ok(claim) => read_full_optional(&claim, Path::new("claimed.bin")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn journal_stall(dir: &Dir, journal: &UpgradeJournal) -> Option<ProjectStall> {
    let mut edited = Vec::new();
    let mut unrestorable = Vec::new();
    let mut applied = Vec::new();
    for change in &journal.changes {
        let Ok(current) = current_bytes(dir, &change.path) else {
            edited.push(change.path.clone());
            continue;
        };
        let digest = current.as_deref().map(sha256_digest);
        if digest == change.after_digest {
            applied.push(change);
        } else if digest != change.before_digest {
            edited.push(change.path.clone());
        }
    }
    // Going back needs the backup of every applied file; a finished upgrade needs none.
    if applied.len() < journal.changes.len() {
        for change in applied {
            let Some(backup) = &change.backup_path else {
                continue;
            };
            let relative = Path::new(&journal.backup_root).join(backup);
            let bytes = read_bounded_optional(dir, &relative, MAX_LEDGER_BYTES);
            if !bytes.is_ok_and(|bytes| bytes.as_deref().map(sha256_digest) == change.before_digest)
            {
                unrestorable.push(change.path.clone());
            }
        }
    }
    let (reason, files) = if unrestorable.is_empty() {
        (StallReason::UserEdited, edited)
    } else {
        unrestorable.extend(edited);
        (StallReason::JournalDamaged, unrestorable)
    };
    (!files.is_empty()).then_some(ProjectStall { reason, files })
}

/// [`current_bytes`] of the setup answers, for the fresh render.
pub(super) fn claimed_answers(target: &Path) -> Option<Vec<u8>> {
    let dir = open_target_capability(target).ok()?;
    claimed_bytes(&dir, Path::new(ANSWERS_PATH)).ok().flatten()
}

const ACTION: &str = "RepairProjectUpgrade";
const NONE: &str = "hive.project-repair-none";
const REFUSED: &str = "hive.project-repair-refused";
const FAILED: &str = "hive.project-repair-failed";
const DONE: &str = "hive.project-repaired";
const WAITS: &str = "hive.project-repair-waits";
/// Derived material, removed when the repair finishes.
const MATERIALS: &str = ".hive/runtime/project-repair";
const BACKUPS: &str = ".hive/backups/project-upgrade";
pub(crate) const USAGE: &str = "\
Finish a project upgrade that stopped part-way and that Hive cannot finish alone.

USAGE:
    hive project repair --target <folder> [--finish <decisions.json>] [--user-root <home>] [--output json]

Without --finish no project file changes: the result names why the upgrade stopped and, per file,
where to read its content before the upgrade, from this Hive and now. The decisions file is
{\"repair_id\": \"...\", \"files\": [{\"path\": \"...\", \"take\": \"current|incoming|merged\",
\"content\": \"...\"}]}, with content only for merged. --finish backs the project up first and either
completes the upgrade or puts every file back. While Hive files hold uncommitted changes of
yours, the repair waits and changes nothing, as `hive project sync` does.
";

const USAGE_KO: &str = "\
멈춘 프로젝트 갱신 중 Hive가 혼자 끝낼 수 없는 것을 마무리.

USAGE:
    hive project repair --target <folder> [--finish <decisions.json>] [--user-root <home>] [--output json]

--finish가 없으면 프로젝트 파일 변경 없음. 결과에 갱신이 멈춘 이유와, 파일마다
갱신 전 내용·이 Hive의 내용·현재 내용을 읽을 위치 표시. 결정 파일 형식:
{\"repair_id\": \"...\", \"files\": [{\"path\": \"...\", \"take\": \"current|incoming|merged\",
\"content\": \"...\"}]}. content는 merged에만 사용. --finish는 프로젝트를 먼저 백업한 뒤
갱신을 끝내거나 모든 파일을 되돌림. Hive 파일에 커밋하지 않은 변경이 있으면
`hive project sync`처럼 아무것도 바꾸지 않고 대기.
";

pub(crate) fn usage(language: InterfaceLanguage) -> &'static str {
    match language {
        InterfaceLanguage::Ko => USAGE_KO,
        InterfaceLanguage::En => USAGE,
    }
}

/// One file that needs a decision.
struct Item {
    path: String,
    before: Option<Vec<u8>>,
    incoming: Option<Vec<u8>>,
    current: Option<Vec<u8>>,
}

/// Everything one repair knows about the project, read before any change.
struct Inspection {
    stall: ProjectStall,
    journal: Option<UpgradeJournal>,
    items: Vec<Item>,
    /// Settings with the user's own changes and recorded local overrides; their bytes stay. A
    /// setting is named by its old path even when its text lives in `project.toml`.
    kept: Vec<String>,
    /// Hive files nobody changed; the finish brings them to this Hive's version.
    hive: BTreeSet<String>,
    /// Uncommitted files that the stopped upgrade merged with the text the user had committed.
    merged: BTreeSet<String>,
    /// The installed records found in the project, the one from before the upgrade first.
    ledgers: Vec<BaseLedger>,
    fresh: BTreeMap<String, Vec<u8>>,
    /// Every path an installed record, or this Hive, manages.
    managed: BTreeSet<String>,
    /// Every path that can have a claim folder.
    known: BTreeSet<String>,
    repair_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decisions {
    repair_id: String,
    files: Vec<Decision>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    path: String,
    take: Take,
    #[serde(default)]
    content: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Take {
    Current,
    Incoming,
    Merged,
}

/// The accepted final bytes of one file (`None`: the file is removed).
struct Decided {
    take: Take,
    bytes: Option<Vec<u8>>,
}

fn is_record(path: &str) -> bool {
    STORED
        .iter()
        .any(|entry| entry.path == path && entry.home == Home::Lock)
}

/// A base ledger whose own digest holds; the running inventory is not asked.
fn ledger_in(bytes: &[u8]) -> Option<BaseLedger> {
    let ledger: BaseLedger = serde_json::from_slice(bytes).ok()?;
    let mut value = serde_json::to_value(&ledger).ok()?;
    value.as_object_mut()?.remove("ledger_digest");
    let canonical = serde_json_canonicalizer::to_vec(&value).ok()?;
    (ledger.ledger_digest == sha256_digest(&canonical)
        && ledger.files.iter().all(|file| {
            super::validate_merge_path(Path::new(&file.path)).is_ok()
                && file.content_digest == sha256_digest(file.content.as_bytes())
        }))
    .then_some(ledger)
}

/// Installed records found in the project, the one from before the upgrade first: the backup of
/// the newest stopped upgrade, the last one Git holds, then the record in place.
fn ledgers(target: &Path, dir: &Dir) -> Vec<BaseLedger> {
    let mut found = Vec::new();
    let mut backups: Vec<PathBuf> = std::fs::read_dir(target.join(BACKUPS))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let modified = |path: &PathBuf| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    };
    backups.sort_by_key(|path| std::cmp::Reverse(modified(path)));
    if let Some(newest) = backups.first() {
        for entry in std::fs::read_dir(newest.join("files"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_LEDGER_BYTES)
            {
                found.extend(
                    std::fs::read(entry.path())
                        .ok()
                        .and_then(|bytes| ledger_in(&bytes)),
                );
            }
        }
    }
    found.extend(last_complete_record(target));
    let relative = Path::new(BASE_PATH);
    for bytes in [
        read_bounded_optional(dir, relative, MAX_LEDGER_BYTES),
        claimed_bytes(dir, relative),
    ] {
        found.extend(
            bytes
                .ok()
                .flatten()
                .and_then(|bytes| ledger_in(&lf_line_ends(bytes))),
        );
    }
    found
}

/// The record of the last finished upgrade in the Git history (OV170-350). Only a finished one
/// stores its record inside `project.lock`, so a committed half-applied state is passed over.
fn last_complete_record(target: &Path) -> Option<BaseLedger> {
    let commits = sync::git(target, &["log", "-n", "20", "--format=%H", "--", LOCK_PATH])?;
    commits.lines().find_map(|commit| {
        let lock = sync::git(target, &["show", &format!("{commit}:./{LOCK_PATH}")])?;
        let stored = lock_contents(&lock.replace("\r\n", "\n")).ok()?;
        ledger_in(stored.get(BASE_PATH)?.as_bytes())
    })
}

/// Every installed record in the recent Git history of the project, the newest first (OV170-407).
pub(super) fn recorded_in_git(target: &Path) -> Vec<BaseLedger> {
    let mut found: Vec<BaseLedger> = Vec::new();
    let commits = sync::git(
        target,
        &["log", "-n", "20", "--format=%H", "--", LOCK_PATH, BASE_PATH],
    );
    for commit in commits.unwrap_or_default().lines() {
        let show = |path: &str| sync::git(target, &["show", &format!("{commit}:./{path}")]);
        let stored = show(LOCK_PATH)
            .and_then(|lock| lock_contents(&lock.replace("\r\n", "\n")).ok())
            .and_then(|stored| ledger_in(stored.get(BASE_PATH)?.as_bytes()));
        let record =
            stored.or_else(|| ledger_in(show(BASE_PATH)?.replace("\r\n", "\n").as_bytes()));
        found.extend(record.filter(|record| {
            !found
                .iter()
                .any(|known| known.ledger_digest == record.ledger_digest)
        }));
    }
    found
}

/// The text of one file in a record.
fn recorded<'a>(ledger: &'a BaseLedger, path: &str) -> Option<&'a [u8]> {
    ledger
        .files
        .iter()
        .find(|file| file.path == path)
        .map(|file| file.content.as_bytes())
}

/// What a record can hold of a file: its text with LF line ends, or its Hive block.
fn comparable(path: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if is_shared(path) {
        marker_of(path, bytes)
    } else {
        Some(lf_line_ends(bytes.to_vec()))
    }
}

/// OV170-409: whether the stopped upgrade itself wrote `current`: the text the user had committed,
/// merged from an older record to the text of `incoming`, as the upgrade does it.
fn merged_by_upgrade(
    path: &str,
    committed: &[u8],
    current: &[u8],
    ledgers: &[BaseLedger],
    incoming: &BaseLedger,
) -> bool {
    let Some(incoming) = recorded(incoming, path) else {
        return false;
    };
    let (relative, Some(committed)) = (Path::new(path), comparable(path, committed)) else {
        return false;
    };
    let merge = if is_shared(path) || is_hive_directive_projection_path(relative) {
        three_way_merge_hive_directive
    } else {
        three_way_merge
    };
    ledgers
        .iter()
        .filter_map(|ledger| recorded(ledger, path))
        .filter(|base| *base != incoming)
        .any(|base| {
            merge(relative, Some(base), Some(&committed), Some(incoming))
                .is_ok_and(|merged| merged.bytes.as_deref() == Some(current))
        })
}

fn marker_of(path: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    extract_marker(path, &lf_line_ends(bytes.to_vec())).ok()
}

/// The file as this Hive writes it: for a file with Hive markers, the text around them stays.
fn incoming_for(path: &str, current: Option<&[u8]>, fresh: Option<&Vec<u8>>) -> Option<Vec<u8>> {
    let fresh = fresh?;
    if !is_shared(path) {
        return Some(fresh.clone());
    }
    let marker = marker_of(path, fresh)?;
    let current = lf_line_ends(current.unwrap_or_default().to_vec());
    Some(replace_marker(path, &current, &marker).unwrap_or(marker))
}

/// The text outside the Hive markers, with LF line ends; `None` when the markers are not one
/// well-formed pair. A file without any marker is all outside text.
fn outside(path: &str, bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let bytes = lf_line_ends(bytes.to_vec());
    let marker = extract_marker(path, &bytes).ok()?;
    let marker = marker.strip_suffix(b"\n")?;
    let start = bytes
        .windows(marker.len())
        .position(|window| window == marker)?;
    Some((
        bytes[..start].to_vec(),
        bytes[start + marker.len()..].to_vec(),
    ))
}

fn backup_bytes(dir: &Dir, journal: &UpgradeJournal, path: &str) -> Option<Vec<u8>> {
    let change = journal.changes.iter().find(|change| change.path == path)?;
    let relative = Path::new(&journal.backup_root).join(change.backup_path.as_ref()?);
    read_bounded_optional(dir, &relative, MAX_LEDGER_BYTES)
        .ok()
        .flatten()
        .filter(|bytes| Some(sha256_digest(bytes)) == change.before_digest)
}

fn inspect(target: &Path, dir: &Dir, user_root: &Path) -> Result<Option<Inspection>, UpdateError> {
    let Some(stall) = project_stall(target) else {
        return Ok(None);
    };
    let ledgers = ledgers(target, dir);
    if let Some(newer) = ledgers.iter().find(|ledger| {
        package_relation(ledger, env!("HIVE_PACKAGE_VERSION")) == PackageRelation::Newer
            || sync::version(&ledger.product_version) > sync::version(env!("CARGO_PKG_VERSION"))
    }) {
        return Err(UpdateError::Unsupported(format!(
            "the stopped upgrade was started by Hive {}, newer than this Hive; update Hive first",
            super::ledger_package(newer)
        )));
    }
    let (_stage, stage) = sync::render_fresh(target, user_root).map_err(io_error)?;
    let mut fresh = BTreeMap::new();
    for relative in sync::relative_files(&stage) {
        let bytes = std::fs::read(stage.join(&relative)).map_err(io_error)?;
        fresh.insert(relative.to_string_lossy().replace('\\', "/"), bytes);
    }
    let journal = match journal(dir) {
        JournalState::Valid(journal) => Some(journal),
        _ => None,
    };
    let fresh_ledger = fresh.get(BASE_PATH).and_then(|bytes| ledger_in(bytes));
    let managed: BTreeSet<String> = ledgers
        .iter()
        .chain(&fresh_ledger)
        .flat_map(|ledger| ledger.files.iter().map(|file| file.path.clone()))
        .collect();
    let mut known: BTreeSet<String> = fresh.keys().chain(&managed).cloned().collect();
    known.extend(STORED.iter().map(|entry| entry.path.to_owned()));
    known.extend([ANSWERS_PATH, JOURNAL_PATH].map(str::to_owned));
    if let Some(journal) = &journal {
        known.extend(journal.changes.iter().map(|change| change.path.clone()));
    }

    let mut inspection = Inspection {
        stall,
        journal,
        items: Vec::new(),
        kept: Vec::new(),
        hive: BTreeSet::new(),
        merged: BTreeSet::new(),
        ledgers,
        managed: managed.clone(),
        fresh,
        known,
        repair_id: String::new(),
    };
    if inspection.stall.reason == StallReason::UserEdited {
        for path in inspection.stall.files.clone() {
            let current = current_bytes(dir, &path)?;
            if path.starts_with(".hive/") {
                // Hive's own records are rebuilt; settings belong to the user.
                if !is_record(&path) {
                    inspection.kept.push(path);
                }
                continue;
            }
            inspection.items.push(Item {
                before: inspection
                    .journal
                    .as_ref()
                    .and_then(|journal| backup_bytes(dir, journal, &path)),
                incoming: incoming_for(&path, current.as_deref(), inspection.fresh.get(&path)),
                current,
                path,
            });
        }
    } else {
        classify(
            target,
            dir,
            &mut inspection,
            &managed,
            fresh_ledger.as_ref(),
        )?;
    }
    for path in STORED.iter().map(|entry| entry.path).chain([ANSWERS_PATH]) {
        if protection::protection_for(path).needs_approval()
            && read_full_optional(dir, Path::new(path))?.is_some()
        {
            inspection.kept.push(path.to_owned());
        }
    }
    inspection.repair_id = repair_id(dir, &inspection)?;
    Ok(Some(inspection))
}

/// Without a usable journal, bytes decide: a file equal to a record found in the project or to
/// this Hive's own render is Hive's; what the stopped upgrade itself merged stays; every other
/// existing file needs a decision.
fn classify(
    target: &Path,
    dir: &Dir,
    inspection: &mut Inspection,
    managed: &BTreeSet<String>,
    fresh_ledger: Option<&BaseLedger>,
) -> Result<(), UpdateError> {
    let ledgers = std::mem::take(&mut inspection.ledgers);
    let overrides = sync::recorded_overrides(dir).unwrap_or_default();
    let paths: Vec<String> = managed.iter().cloned().collect();
    let uncommitted: BTreeSet<String> = sync::uncommitted_paths(target, &paths)
        .into_iter()
        .collect();
    for path in managed {
        let Some(current) = current_bytes(dir, path)? else {
            continue;
        };
        let compared = comparable(path, &current);
        let compared_digest = compared.as_deref().map(sha256_digest);
        let from_hive = compared.as_deref().is_some_and(|bytes| {
            ledgers
                .iter()
                .chain(fresh_ledger)
                .any(|ledger| recorded(ledger, path) == Some(bytes))
        });
        let recorded_override =
            compared_digest.is_some() && overrides.get(path) == compared_digest.as_ref();
        if from_hive {
            inspection.hive.insert(path.clone());
            continue;
        }
        if recorded_override {
            // Hive already recorded this text as the user's: nothing to decide.
            inspection.kept.push(path.clone());
            continue;
        }
        let mut merged_by = inspection.journal.as_ref().is_some_and(|journal| {
            journal.changes.iter().any(|change| {
                change.path == *path && change.after_digest == Some(sha256_digest(&current))
            })
        });
        if let Some(text) = compared.filter(|_| !merged_by && uncommitted.contains(path)) {
            let committed = sync::committed_bytes(target, path);
            let merged = |incoming: &BaseLedger| {
                committed.as_deref().is_some_and(|committed| {
                    merged_by_upgrade(path, committed, &text, &ledgers, incoming)
                })
            };
            // A merge to this Hive's text is finished; one to a text in between is not.
            merged_by = fresh_ledger.is_some_and(merged);
            if merged_by || ledgers.iter().any(merged) {
                inspection.merged.insert(path.clone());
            }
        }
        if !merged_by {
            inspection.items.push(Item {
                path: path.clone(),
                before: ledgers
                    .first()
                    .and_then(|ledger| recorded(ledger, path))
                    .map(<[u8]>::to_vec),
                incoming: incoming_for(path, Some(&current), inspection.fresh.get(path)),
                current: Some(current),
            });
        }
    }
    inspection.ledgers = ledgers;
    Ok(())
}

/// The state a decision was made for: this package, the journal and every file involved.
fn repair_id(dir: &Dir, inspection: &Inspection) -> Result<String, UpdateError> {
    let mut files = Vec::new();
    for path in &inspection.known {
        let current = current_bytes(dir, path)?.map(|bytes| sha256_digest(&bytes));
        // Rendered settings under `.hive/` carry the render time, so they never match twice.
        let incoming = inspection
            .fresh
            .get(path)
            .filter(|_| !path.starts_with(".hive/"))
            .map(|bytes| sha256_digest(bytes));
        files.push(json!([path, current, incoming]));
    }
    let state = canonical_json(&json!({
        "package": env!("HIVE_PACKAGE_VERSION"), "reason": inspection.stall.reason,
        "files": files}))?;
    Ok(sha256_digest(&state))
}

fn result(
    (status, exit_code, code): (&'static str, u8, &'static str),
    message: String,
    next_action: Option<String>,
    data: Value,
) -> ProjectResult {
    ProjectResult {
        schema_version: 1,
        action: ACTION,
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action,
        data: Some(data),
    }
}

fn folder_name(repair_id: &str) -> &str {
    &repair_id["sha256:".len()..][..16]
}

/// Write the material folder and describe it. The folder ignores itself in Git, because it
/// holds copies of the user's files.
fn materials(target: &Path, inspection: &Inspection) -> Result<ProjectResult, UpdateError> {
    remove_materials(target);
    let folder = format!("{MATERIALS}/{}", folder_name(&inspection.repair_id));
    let root = target.join(&folder);
    std::fs::create_dir_all(&root).map_err(io_error)?;
    std::fs::write(target.join(MATERIALS).join(".gitignore"), "*\n").map_err(io_error)?;
    let mut files = Vec::new();
    for (index, item) in inspection.items.iter().enumerate() {
        let extension = Path::new(&item.path)
            .extension()
            .map_or("txt".into(), |extension| extension.to_string_lossy());
        let write = |name: &str, bytes: Option<&Vec<u8>>| -> Result<Value, UpdateError> {
            let Some(bytes) = bytes else {
                return Ok(Value::Null);
            };
            let file = format!("{index:04}-{name}.{extension}");
            std::fs::write(root.join(&file), bytes).map_err(io_error)?;
            Ok(json!({"file": format!("{folder}/{file}"), "digest": sha256_digest(bytes)}))
        };
        files.push(json!({
            "path": item.path,
            "reason": inspection.stall.reason,
            "hive_markers": is_shared(&item.path),
            "before": write("before", item.before.as_ref())?,
            "incoming": write("incoming", item.incoming.as_ref())?,
            "current": write("current", item.current.as_ref())?,
        }));
    }
    let count = files.len();
    let (kept, moves) = planned(target, inspection);
    Ok(result(
        ("blocked", 3, NEEDED),
        format!("a stopped Hive upgrade needs a decision for {count} file(s); no project file changed"),
        Some(format!(
            "an AI agent session in this project reads the files, writes the decisions and runs `{} --finish <decisions.json>`",
            command(target)
        )),
        json!({"reasons": [inspection.stall.reason], "repair_id": inspection.repair_id,
            "materials": folder, "files": files, "kept_as_is": kept, "will_move": moves}),
    ))
}

fn on_disk(target: &Path, path: &str) -> bool {
    std::fs::symlink_metadata(target.join(path)).is_ok()
}

/// The old settings file `path` and the file that holds its text from this Hive on.
fn new_home(path: &str) -> Option<Value> {
    let home = match stored(Path::new(path))?.home {
        Home::Settings => SETTINGS_PATH,
        Home::Lock => LOCK_PATH,
    };
    Some(json!({"from": path, "to": home}))
}

/// The files a finish leaves alone, and the old settings files whose text it moves.
fn planned(target: &Path, inspection: &Inspection) -> (Vec<String>, Vec<Value>) {
    let (mut kept, mut moves) = (Vec::new(), Vec::new());
    let paths: BTreeSet<&String> = inspection.kept.iter().collect();
    for path in paths.into_iter().filter(|path| on_disk(target, path)) {
        match new_home(path) {
            Some(entry) => moves.push(entry),
            None => kept.push(path.clone()),
        }
    }
    (kept, moves)
}

/// What a finished repair did to the user's files, read from the disk (OV170-375).
#[derive(Default)]
struct Done {
    kept: Vec<String>,
    moved: Vec<Value>,
}

/// The files a repair reports, as they are on disk. A file caught in its claim counts with the
/// bytes it holds there; a setting already stored in `project.toml` has no file.
fn user_files(
    target: &Path,
    dir: &Dir,
    inspection: &Inspection,
    decided: &BTreeMap<String, Decided>,
) -> Result<BTreeMap<String, Option<Vec<u8>>>, UpdateError> {
    inspection
        .kept
        .iter()
        .chain(decided.keys())
        .map(|path| {
            let bytes = if stored(Path::new(path)).is_some() && !on_disk(target, path) {
                None
            } else {
                current_bytes(dir, path)?
            };
            Ok((path.clone(), bytes))
        })
        .collect()
}

fn compare(target: &Path, before: BTreeMap<String, Option<Vec<u8>>>) -> Done {
    let mut done = Done::default();
    for (path, before) in before {
        // The repair is complete here: a file that cannot be read now is no reason to fail it.
        let after = std::fs::read(target.join(&path)).ok();
        let gone = !on_disk(target, &path);
        match new_home(&path) {
            _ if before.is_none() && gone => {}
            Some(entry) if gone => done.moved.push(entry),
            _ if before.is_some() && before == after => done.kept.push(path),
            _ => {}
        }
    }
    done
}

#[cfg(test)]
thread_local! {
    /// Refuse to delete the material folder, as Windows does while a shell stands in it.
    pub(super) static MATERIALS_IN_USE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Delete the derived material. An agent that reads it often has its shell inside, and Windows then
/// refuses; that never fails a repair (OV170-415). Returns the folder that is still there.
fn remove_materials(target: &Path) -> Option<&'static str> {
    if !on_disk(target, MATERIALS) {
        return None;
    }
    #[cfg(test)]
    if MATERIALS_IN_USE.with(std::cell::Cell::get) {
        return Some(MATERIALS);
    }
    let _ = remove_folder(target, MATERIALS);
    on_disk(target, MATERIALS).then_some(MATERIALS)
}

/// The next sync deletes material that a finished repair could not. A repair still needs its own.
pub(super) fn remove_leftover_materials(target: &Path) {
    if on_disk(target, MATERIALS) && project_stall(target).is_none() {
        remove_materials(target);
    }
}

/// Uncommitted changes of a person in Hive files, which the repair leaves alone until they are
/// committed or undone, as the sync does (OV170-346). What the stopped upgrade itself wrote is
/// uncommitted too and never counts: files equal to a Hive text, files its record names, files it
/// removed because this Hive no longer has them, the old settings files it writes, and
/// `project.toml` and `project.lock` without the settings it moved there (OV170-350). Outside Git
/// nothing can be told apart; the repair then goes on, because it keeps every byte in its backup.
fn uncommitted_by_a_person(target: &Path, inspection: &Inspection) -> Vec<String> {
    let managed: Vec<String> = inspection.managed.iter().cloned().collect();
    if sync::skip_reason(target, &managed) != Some("uncommitted-hive-changes") {
        return Vec::new();
    }
    let by_upgrade = |path: &str| {
        inspection.hive.contains(path)
            || inspection.merged.contains(path)
            || (!inspection.fresh.contains_key(path)
                && std::fs::symlink_metadata(target.join(path)).is_err())
            || (path.starts_with(".hive/") && path != SETTINGS_PATH)
            || (path == SETTINGS_PATH && only_moved_out(target))
            || inspection
                .journal
                .as_ref()
                .is_some_and(|journal| journal.changes.iter().any(|change| change.path == path))
    };
    sync::uncommitted_paths(target, &managed)
        .into_iter()
        .filter(|path| !by_upgrade(path))
        .collect()
}

/// Whether `project.toml` is the committed one with its stored settings moved out, which a
/// journaled upgrade does before it writes, and nothing else.
fn only_moved_out(target: &Path) -> bool {
    let committed = sync::git(target, &["show", &format!("HEAD:./{SETTINGS_PATH}")]);
    let current = std::fs::read_to_string(target.join(SETTINGS_PATH));
    let (Some(committed), Ok(current)) = (committed, current) else {
        return false;
    };
    super::store::moved_out(&committed.replace("\r\n", "\n"))
        .is_some_and(|left| left.trim() == current.replace("\r\n", "\n").trim())
}

fn waits(files: &[String]) -> ProjectResult {
    result(
        ("success", 0, WAITS),
        format!(
            "the repair of the stopped upgrade waits for a later session: uncommitted changes in {}; no files changed",
            files.join(", ")
        ),
        Some("commit or undo these changes; the next agent session repairs the project".to_owned()),
        json!({"reason": "uncommitted-hive-changes", "files": files}),
    )
}

fn load_decisions(path: &Path) -> Result<Decisions, UpdateError> {
    let limit = 4 * MAX_LEDGER_BYTES;
    let meta = std::fs::symlink_metadata(path).map_err(|error| {
        UpdateError::Input(format!("the decisions file cannot be read: {error}"))
    })?;
    if !meta.is_file() || meta.len() > limit {
        return Err(UpdateError::Input(
            "the decisions file must be a regular file within the size limit".to_owned(),
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| {
        UpdateError::Input(format!("the decisions file cannot be read: {error}"))
    })?;
    // The parser's position is safe to show; the content is not repeated.
    serde_json::from_slice(&bytes).map_err(|error| {
        UpdateError::Input(format!(
            "the decisions file has the wrong shape at line {}, column {}; expected {{\"repair_id\", \"files\": [{{\"path\", \"take\", \"content\"}}]}}",
            error.line(),
            error.column()
        ))
    })
}

/// Every decision checked at once, so one correction can fix them all.
fn check(
    inspection: &Inspection,
    decisions: Decisions,
) -> Result<BTreeMap<String, Decided>, Vec<Value>> {
    let mut problems = Vec::new();
    let mut accepted = BTreeMap::new();
    let mut problem = |path: Option<&str>, problem: &str, fix: &str| {
        problems.push(json!({"path": path, "problem": problem, "fix": fix}));
    };
    if decisions.repair_id != inspection.repair_id {
        problem(
            None,
            "stale-repair-id",
            "the project changed since the decisions were made: run `hive project repair --target \"<project>\"` again, read the files it names and use its repair_id",
        );
        return Err(problems);
    }
    let mut seen = BTreeSet::new();
    for decision in decisions.files {
        let path = decision.path.as_str();
        if !seen.insert(path.to_owned()) {
            problem(Some(path), "duplicate", "keep one decision for this path");
            continue;
        }
        let Some(item) = inspection.items.iter().find(|item| item.path == path) else {
            problem(
                Some(path),
                "not-asked",
                "remove this entry; Hive handles or keeps this file by itself",
            );
            continue;
        };
        let bytes = match (decision.take, decision.content) {
            (Take::Merged, Some(content)) => Some(content.into_bytes()),
            (Take::Merged, None) => {
                problem(
                    Some(path),
                    "content-missing",
                    "add the merged text as content",
                );
                continue;
            }
            (_, Some(_)) => {
                problem(
                    Some(path),
                    "content-unexpected",
                    "use take merged, or remove content",
                );
                continue;
            }
            (Take::Current, None) => item.current.clone(),
            (Take::Incoming, None) => item.incoming.clone(),
        };
        if let Some((name, fix)) = content_problem(item, decision.take, bytes.as_deref()) {
            problem(Some(path), name, fix);
            continue;
        }
        let bytes = if decision.take == Take::Current {
            bytes
        } else {
            keep_local_line_ends(item.current.as_deref(), bytes)
        };
        let take = decision.take;
        accepted.insert(decision.path, Decided { take, bytes });
    }
    for item in &inspection.items {
        if !seen.contains(&item.path) {
            problem(Some(&item.path), "missing", "add a decision for this path");
        }
    }
    if problems.is_empty() {
        Ok(accepted)
    } else {
        Err(problems)
    }
}

fn content_problem(
    item: &Item,
    take: Take,
    bytes: Option<&[u8]>,
) -> Option<(&'static str, &'static str)> {
    let bytes = bytes?;
    if take == Take::Merged && std::str::from_utf8(bytes).is_ok_and(sync::has_conflict_markers) {
        return Some((
            "conflict-markers",
            "resolve the conflict markers in content and remove them",
        ));
    }
    if is_shared(&item.path) {
        let Some(merged) = outside(&item.path, bytes) else {
            return Some((
                "markers-malformed",
                "use take merged with exactly one pair of Hive markers around the Hive text from incoming",
            ));
        };
        // Without one well-formed pair now, nothing says which part was outside.
        let current = item
            .current
            .as_deref()
            .and_then(|bytes| outside(&item.path, bytes));
        if current.is_some_and(|current| current != merged) {
            return Some((
                "outside-markers-changed",
                "copy the text before and after the Hive markers from current without any change",
            ));
        }
    }
    if take == Take::Merged && item.path.ends_with("/SKILL.md") {
        if let Some(incoming) = &item.incoming {
            if super::skill_merge::skill_name(bytes) != super::skill_merge::skill_name(incoming) {
                return Some((
                    "skill-name-changed",
                    "keep the name line in the header as incoming has it",
                ));
            }
        }
    }
    None
}

fn refused(target: &Path, problems: &[Value]) -> ProjectResult {
    let mut problems = problems.to_vec();
    for problem in &mut problems {
        if let Some(fix) = problem["fix"].as_str() {
            problem["fix"] = json!(fix.replace("<project>", &target.display().to_string()));
        }
    }
    let named = problems
        .iter()
        .take(5)
        .map(|problem| {
            format!(
                "{}: {}",
                problem["path"].as_str().unwrap_or("repair_id"),
                problem["problem"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    result(
        ("blocked", 3, REFUSED),
        format!("the decisions were not accepted and nothing changed: {named}"),
        Some(format!(
            "fix each entry of data.problems and run again: `{} --finish <decisions.json>`",
            command(target)
        )),
        json!({"problems": problems}),
    )
}

/// An error that names its file once.
fn named(path: &str, error: &std::io::Error) -> String {
    let error = error.to_string();
    if error.starts_with(path) {
        error
    } else {
        format!("{path}: {error}")
    }
}

fn write(target: &Path, path: &str, bytes: Option<&[u8]>) -> Result<(), String> {
    let file = target.join(path);
    held_file::wait_for(path, || match bytes {
        Some(bytes) => file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, bytes)),
        None => match std::fs::remove_file(&file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            done => done,
        },
    })
    .map_err(|error| named(path, &error))
}

/// The bytes of a project file, `None` without one.
fn read(target: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
    match held_file::wait_for(path, || std::fs::read(target.join(path))) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(named(path, &error)),
    }
}

fn remove_folder(target: &Path, folder: &str) -> Result<(), String> {
    match held_file::wait_for(folder, || std::fs::remove_dir_all(target.join(folder))) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(named(folder, &error)),
        _ => Ok(()),
    }
}

/// Existing claim folders of the paths this repair knows, relative to the project.
fn claims(target: &Path, inspection: &Inspection) -> Vec<(String, String)> {
    inspection
        .known
        .iter()
        .filter_map(|path| {
            let folder = claim_directory_path(Path::new(path)).ok()?;
            std::fs::symlink_metadata(target.join(&folder))
                .is_ok_and(|meta| meta.is_dir())
                .then(|| (path.clone(), folder.to_string_lossy().replace('\\', "/")))
        })
        .collect()
}

/// Put files caught in a claim back in place and drop the claims (all already backed up).
fn settle_claims(target: &Path, inspection: &Inspection) -> Result<(), String> {
    for (path, folder) in claims(target, inspection) {
        let claimed = target.join(&folder).join("claimed.bin");
        if std::fs::symlink_metadata(target.join(&path)).is_err() && claimed.is_file() {
            let bytes = held_file::wait_for(&path, || std::fs::read(&claimed))
                .map_err(|error| named(&path, &error))?;
            write(target, &path, Some(&bytes))?;
        }
        remove_folder(target, &folder)?;
    }
    Ok(())
}

fn back_up(
    target: &Path,
    user_root: &Path,
    inspection: &Inspection,
) -> Result<PathBuf, UpdateError> {
    let failed = |error: String| io_error(format!("backup failed, nothing changed: {error}"));
    let folder = crate::user_install::backup::location::load_path(user_root)
        .and_then(|location| location.prepare(user_root))
        .map_err(failed)?
        .join(crate::upgrade::first_run::today())
        .join(format!(
            "project-repair-{}",
            folder_name(&inspection.repair_id)
        ));
    let mut paths: Vec<String> = inspection
        .known
        .iter()
        .filter(|path| !path.starts_with(".hive/"))
        .cloned()
        .collect();
    paths.extend(
        claims(target, inspection)
            .into_iter()
            .map(|(_, folder)| folder),
    );
    let backup = sync::back_up_project(target, &paths, &folder)
        .map_err(|error| failed(error.to_string()))?;
    // `.hive/runtime` is left out of a project copy; the upgrade record in it is needed.
    let journal = target.join(JOURNAL_PATH);
    if journal.is_file() {
        let copy = backup.join(JOURNAL_PATH);
        std::fs::create_dir_all(copy.parent().unwrap_or(&backup))
            .and_then(|()| held_file::wait_for(JOURNAL_PATH, || std::fs::copy(&journal, &copy)))
            .map_err(|error| failed(error.to_string()))?;
    }
    for item in &inspection.items {
        let source = read(target, &item.path).map_err(failed)?;
        if std::fs::read(backup.join(&item.path)).ok() != source {
            return Err(failed(format!("the copy of {} does not match", item.path)));
        }
    }
    Ok(backup)
}

/// Go back to the state before the stopped upgrade, then put the decided files in place.
fn undo_upgrade(
    target: &Path,
    dir: &Dir,
    inspection: &Inspection,
    decided: &BTreeMap<String, Decided>,
) -> Result<(), String> {
    let journal = inspection
        .journal
        .as_ref()
        .ok_or("the upgrade record is missing")?;
    let mut kept = Vec::new();
    for path in &inspection.stall.files {
        if inspection.kept.contains(path) {
            kept.push((
                path,
                current_bytes(dir, path).map_err(|error| error.to_string())?,
            ));
        }
        let folder = claim_directory_path(Path::new(path)).map_err(|error| error.to_string())?;
        remove_folder(target, &folder.to_string_lossy().replace('\\', "/"))?;
        let before = backup_bytes(dir, journal, path);
        let existed = journal
            .changes
            .iter()
            .any(|change| change.path == *path && change.before_digest.is_some());
        if existed && before.is_none() {
            return Err(format!(
                "{path}: the backup of the stopped upgrade is missing"
            ));
        }
        write(target, path, before.as_deref())?;
    }
    super::recover(dir).map_err(|error| error.to_string())?;
    for (path, bytes) in kept {
        write(target, path, bytes.as_deref())?;
    }
    write_decided(target, decided)
}

fn write_decided(target: &Path, decided: &BTreeMap<String, Decided>) -> Result<(), String> {
    decided
        .iter()
        .try_for_each(|(path, decided)| write(target, path, decided.bytes.as_deref()))
}

/// The Hive files nobody had changed before the stopped upgrade, once it is undone. Only a record of
/// an earlier package of this product gives an answer: every other one is a merge base itself, and
/// what the ordinary conversion says about it is final (OV170-407).
fn untouched_files(dir: &Dir, inspection: &Inspection) -> Result<Option<BTreeSet<String>>, String> {
    let text = |error: UpdateError| error.to_string();
    let Some(ledger) = read_base_ledger(dir, None).map_err(text)? else {
        return Ok(None);
    };
    if !is_prior_package(&ledger) && !is_development_base(&ledger) {
        return Ok(None);
    }
    let mut untouched = BTreeSet::new();
    for path in &inspection.managed {
        let Some(old) = recorded(&ledger, path) else {
            continue;
        };
        let current = current_bytes(dir, path).map_err(text)?;
        if current
            .and_then(|bytes| comparable(path, &bytes))
            .as_deref()
            == Some(old)
        {
            untouched.insert(path.clone());
        }
    }
    Ok(Some(untouched))
}

/// Bring Hive's own files to this version, keep every other file, and leave a base the sync
/// treats as unproven, so it never overwrites a file that differs from it. Returns whether shared
/// Skill copies were on their way back.
fn rebuild(
    target: &Path,
    dir: &Dir,
    inspection: &Inspection,
    hive: &BTreeSet<String>,
    decided: &BTreeMap<String, Decided>,
) -> Result<bool, String> {
    write(target, JOURNAL_PATH, None)?;
    settle_claims(target, inspection)?;
    super::store::unfold(dir).map_err(|error| error.to_string())?;
    let mut added: BTreeMap<String, &Vec<u8>> = inspection
        .fresh
        .iter()
        .map(|(path, bytes)| (path.clone(), bytes))
        .collect();
    let copies =
        super::RecordedDelivery::strip_fresh(dir, &mut added).map_err(|error| error.to_string())?;
    for path in hive {
        let current = read(target, path)?;
        let fresh = inspection.fresh.get(path);
        let bytes = if is_shared(path) {
            // Text around the markers is the user's; an unused marker block is left to the sync.
            match incoming_for(path, current.as_deref(), fresh) {
                Some(bytes) => Some(bytes),
                None => continue,
            }
        } else {
            fresh.cloned()
        };
        let bytes = keep_local_line_ends(current.as_deref(), bytes);
        write(target, path, bytes.as_deref())?;
    }
    write_decided(target, decided)?;
    for (path, bytes) in &added {
        if path == BASE_PATH {
            let base = sync::untrusted_base(bytes)?;
            write(target, path, Some(&base))?;
        } else if !decided.contains_key(path)
            && std::fs::symlink_metadata(target.join(path)).is_err()
        {
            write(target, path, Some(bytes))?;
        }
    }
    // The lock is derived; the sync writes it again from the base above.
    write(target, LOCK_PATH, None)?;
    Ok(copies)
}

fn convert(target: &Path, copies: bool) -> Result<(), String> {
    let version = sync::version(env!("CARGO_PKG_VERSION")).ok_or("product version is invalid")?;
    let synced = sync::sync_with(
        target,
        env!("HIVE_PACKAGE_VERSION"),
        Some(sync::Range::of(version)),
        true,
        sync::Found::JustSettled { copies },
    )
    .map_err(|error| error.to_string())?;
    if matches!(
        synced.code,
        "hive.project-synced" | "hive.project-sync-current" | "hive.project-sync-recorded"
    ) {
        Ok(())
    } else {
        Err(format!("{}: {}", synced.code, synced.message))
    }
}

/// Convert, and prove that each merged or kept file holds exactly the decided text.
fn convert_and_check(
    target: &Path,
    decided: &BTreeMap<String, Decided>,
    copies: bool,
) -> Result<(), String> {
    convert(target, copies)?;
    let differs = |(path, decided): &(&String, &Decided)| {
        let Some(wanted) = decided
            .bytes
            .as_deref()
            .filter(|_| decided.take != Take::Incoming)
        else {
            return false;
        };
        let now = read(target, path).ok().flatten().unwrap_or_default();
        if is_shared(path) {
            outside(path, &now) != outside(path, wanted)
        } else {
            now != wanted
        }
    };
    let changed: Vec<_> = decided.iter().filter(differs).collect();
    if !changed.is_empty() {
        for (path, decided) in changed {
            write(target, path, decided.bytes.as_deref())?;
        }
        convert(target, copies)?;
        if let Some((path, _)) = decided.iter().find(differs) {
            return Err(format!("{path} did not keep the decided text"));
        }
    }
    #[cfg(test)]
    if sync::FAIL_AFTER_CONVERSION.with(std::cell::Cell::get) {
        return Err("injected failure after the conversion wrote its files".to_owned());
    }
    if project_stall(target).is_some() || super::needs_first_run(target) {
        return Err("the project is still not in this Hive's structure".to_owned());
    }
    Ok(())
}

/// OV170-407: the files that a conversion called finished left behind. Every Hive file must hold
/// this Hive's text unless its text is the user's; an older Hive text is nobody's edit. The user's
/// files are the ones decided here and the ones Hive had recorded before.
fn left_behind(
    dir: &Dir,
    inspection: &Inspection,
    decided: &BTreeMap<String, Decided>,
) -> Result<Vec<String>, UpdateError> {
    let Some(installed) = read_base_ledger(dir, None)? else {
        return Ok(vec![BASE_PATH.to_owned()]);
    };
    if ledger_package(&installed) != env!("HIVE_PACKAGE_VERSION") {
        return Ok(vec![BASE_PATH.to_owned()]);
    }
    let known = |path: &str| {
        inspection
            .ledgers
            .iter()
            .any(|ledger| recorded(ledger, path).is_some())
    };
    let missing: BTreeSet<String> = sync::file_states(dir, &installed)?
        .into_iter()
        .filter(|(path, state)| *state == sync::FileState::Missing && !known(path))
        .map(|(path, _)| path)
        .collect();
    let mut left = Vec::new();
    for path in &inspection.managed {
        let of_the_user = inspection.kept.contains(path)
            || decided
                .get(path)
                .is_some_and(|decided| decided.take != Take::Incoming);
        if of_the_user {
            continue;
        }
        let new = recorded(&installed, path);
        let now = read_mergeable(dir, path)?;
        let old = now.as_deref().is_some_and(|now| {
            new != Some(now)
                && (new.is_some() || !is_shared(path))
                && inspection
                    .ledgers
                    .iter()
                    .any(|ledger| recorded(ledger, path) == Some(now))
        });
        if old || missing.contains(path) {
            left.push(path.clone());
        }
    }
    Ok(left)
}

/// Success needs this proof, whatever the conversion reported.
fn ensure_forward(
    dir: &Dir,
    inspection: &Inspection,
    decided: &BTreeMap<String, Decided>,
) -> Result<(), String> {
    let left = left_behind(dir, inspection, decided).map_err(|error| error.to_string())?;
    if left.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} file(s) did not reach the text of this Hive: {}",
        left.len(),
        left[..left.len().min(5)].join(", ")
    ))
}

fn finish(
    target: &Path,
    dir: &Dir,
    user_root: &Path,
    inspection: &Inspection,
    decided: &BTreeMap<String, Decided>,
) -> Result<ProjectResult, UpdateError> {
    let before = user_files(target, dir, inspection, decided)?;
    let backup = back_up(target, user_root, inspection)?;
    let reading = |error: std::io::Error| {
        io_error(format!(
            "reading the project failed, nothing changed: {error}"
        ))
    };
    let mut paths: Vec<String> = inspection.known.iter().cloned().collect();
    paths.extend(
        claims(target, inspection)
            .into_iter()
            .map(|(_, folder)| folder),
    );
    let mut rollback = sync::Rollback::take(target, &paths).map_err(reading)?;
    rollback.hold(JOURNAL_PATH).map_err(reading)?;
    for (path, folder) in claims(target, inspection) {
        if path == JOURNAL_PATH {
            rollback
                .hold(&format!("{folder}/claimed.bin"))
                .map_err(reading)?;
            rollback
                .hold(&format!("{folder}/replacement.bin"))
                .map_err(reading)?;
        }
    }
    let rebuilt = |hive: &BTreeSet<String>| {
        rebuild(target, dir, inspection, hive, decided)
            .and_then(|copies| convert_and_check(target, decided, copies))
    };
    let outcome = if inspection.stall.reason == StallReason::UserEdited {
        // The record is intact: undo the stopped upgrade and run it again with the decisions.
        undo_upgrade(target, dir, inspection, decided)
            .and_then(|()| convert_and_check(target, decided, false))
            .or_else(|first| {
                // An earlier test package is no merge base once a file differs from it.
                rollback.restore().map_err(|error| {
                    format!("{first}; putting the project back failed: {error}")
                })?;
                undo_upgrade(target, dir, inspection, &BTreeMap::new())?;
                let Some(untouched) = untouched_files(dir, inspection)? else {
                    return Err(first);
                };
                rebuilt(&untouched).map_err(|second| format!("{second}; first attempt: {first}"))
            })
    } else {
        rebuilt(&inspection.hive)
    };
    let outcome = outcome.and_then(|()| ensure_forward(dir, inspection, decided));
    if let Err(reason) = outcome {
        let back = rollback.restore();
        let state = back.map_or_else(
            |error| format!("putting the project back failed: {error}; the backup has every file"),
            |()| "every file is back as it was".to_owned(),
        );
        return Ok(result(
            ("error", 4, FAILED),
            format!("the repair did not finish: {reason}; {state}"),
            Some(if reason.contains(held_file::HELD) {
                format!(
                    "{CLOSE_HOLDER}: `{} --finish <decisions.json>`",
                    command(target)
                )
            } else {
                format!(
                    "correct the file or decision the message names, then start again: `{}`",
                    command(target)
                )
            }),
            json!({"reason": reason, "backup": backup.display().to_string()}),
        ));
    }
    // The repair is committed here: nothing below may report a failure.
    let leftover = remove_materials(target);
    let files = compare(target, before);
    let mut done = result(
        ("success", 0, DONE),
        "the stopped Hive upgrade is finished; your text was kept as decided".to_owned(),
        None,
        json!({"backup": backup.display().to_string(), "repair_id": inspection.repair_id,
            "kept_as_is": files.kept, "moved_files": &files.moved, "settings": SETTINGS_PATH}),
    );
    // A moved settings file has its own list.
    let moved = |path: &String| files.moved.iter().any(|entry| entry["from"] == **path);
    let mut changed = rollback.changed();
    changed.retain(|path| !moved(path));
    done.changed_paths = changed;
    if let Ok(lock) = std::fs::read(target.join(LOCK_PATH)) {
        done.evidence.push(ProjectEvidence {
            kind: "file",
            locator: LOCK_PATH.to_owned(),
            digest: sha256_digest(&lock),
        });
    }
    Ok(with_leftover(done, leftover))
}

/// Name the material folder that could not be deleted; the result stays a success.
fn with_leftover(mut result: ProjectResult, leftover: Option<&str>) -> ProjectResult {
    if let (Some(folder), Some(data)) = (leftover, result.data.as_mut()) {
        data["leftover_folder"] = json!(folder);
        result.message = format!(
            "{}; the temporary folder {folder} is still in use, so Hive deletes it at the next sync or repair",
            result.message
        );
    }
    result
}

pub(super) fn execute(
    target: &Path,
    decisions: Option<&Path>,
    user_root: Option<PathBuf>,
) -> Result<ProjectResult, UpdateError> {
    ensure_consumer_target(target).map_err(|error| UpdateError::Input(error.to_string()))?;
    let dir = open_target_capability(target)?;
    super::ensure_pinned_consumer_target(&dir)?;
    let user_root = match user_root {
        Some(root) => root,
        None => crate::user_install::resolve_user_root_path().map_err(UpdateError::Input)?,
    };
    if let Some(error) = journal_held(&dir) {
        return Err(error);
    }
    let Some(inspection) = inspect(target, &dir, &user_root)? else {
        // A second run of the same finish lands here too.
        let leftover = remove_materials(target);
        return Ok(with_leftover(
            result(
                ("success", 0, NONE),
                "no stopped Hive upgrade needs a repair here; no files changed".to_owned(),
                None,
                json!({}),
            ),
            leftover,
        ));
    };
    let uncommitted = uncommitted_by_a_person(target, &inspection);
    if !uncommitted.is_empty() {
        return Ok(waits(&uncommitted));
    }
    let Some(decisions) = decisions else {
        return materials(target, &inspection);
    };
    let decisions = load_decisions(decisions)?;
    if sync::merge_in_progress(target) {
        return Ok(refused(
            target,
            &[json!({"path": null, "problem": "merge-in-progress",
                "fix": "finish the Git merge, rebase or cherry-pick first"})],
        ));
    }
    match check(&inspection, decisions) {
        Ok(decided) => finish(target, &dir, &user_root, &inspection, &decided),
        Err(problems) => Ok(refused(target, &problems)),
    }
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let parsed = parse(arguments);
    let target = parsed.as_ref().ok().map(|(target, ..)| target.clone());
    let mut done = parsed
        .map_err(UpdateError::Input)
        .and_then(|(target, decisions, user_root)| {
            execute(&target, decisions.as_deref(), user_root)
        })
        .unwrap_or_else(|error| {
            let mut failed = super::failure(&error);
            failed.action = ACTION;
            // Every error comes before the first change; a later failure is a result of `finish`.
            if !failed.message.contains("nothing changed") {
                failed.message.push_str("; no project file changed");
            }
            failed
        });
    if let Some(target) = target {
        super::name_target(&target, &mut done);
    }
    super::emit(&done);
    ExitCode::from(done.exit_code)
}

/// The project, the decisions file and the user root.
type RepairArguments = (PathBuf, Option<PathBuf>, Option<PathBuf>);

pub(super) fn parse(arguments: &[String]) -> Result<RepairArguments, String> {
    let mut values: BTreeMap<&str, &String> = BTreeMap::new();
    for pair in arguments.chunks(2) {
        let option = pair[0].as_str();
        if !matches!(option, "--target" | "--finish" | "--user-root" | "--output") {
            return Err(format!("unknown project repair option: {option}"));
        }
        let value = pair
            .get(1)
            .ok_or_else(|| format!("missing value for {option}"))?;
        if values.insert(option, value).is_some() {
            return Err(format!("duplicate project repair option: {option}"));
        }
    }
    if values.get("--output").is_some_and(|value| *value != "json") {
        return Err("project repair requires --output json".to_owned());
    }
    let target = values.get("--target").ok_or("missing --target")?;
    let path = |name: &str| values.get(name).map(PathBuf::from);
    Ok((PathBuf::from(target), path("--finish"), path("--user-root")))
}
