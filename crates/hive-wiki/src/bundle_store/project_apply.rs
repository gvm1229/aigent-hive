//! The files of shared project knowledge (OV170-411 C1b): commands on claim files become rows of
//! the own column, and received columns become claim files.
//!
//! Nothing here opens a connection, and nothing happens for a project without a state file. Only
//! [`link_project`] makes one, and no command calls it yet.
//!
//! Two files hold the state of one project: `.hive/config/cloud-projects/<collection>.json` what
//! must be kept, and `.hive/runtime/cloud/projects/<collection>.json` the copy of all columns,
//! which can be received again. A command writes both in the transaction of its claims, so
//! knowledge and what the other computers will hear about it never differ.

use super::cloud_folders::OwnFolders;
use super::{
    activate_import, load_registry, pin_absolute_directory, read_bounded_optional, reject_dirty,
    wiki_indexing_enabled, ImportPlan, PlannedWrite, TargetRoot,
};
use crate::collection::{CollectionRegistry, USER_ROOT_COLLECTION_ID};
use crate::project_columns::{
    fact_id, text_id, Columns, Fact, Heading, Kept, Refusal, Row, Shared, Shown,
    COLUMN_SCHEMA_VERSION, FORGOTTEN,
};
use crate::rag::{
    claim_digest, is_kept_here, is_retired, parse_claim_markdown, render_claim_markdown,
    AssertionStatus, CanonicalClaim, ClaimDeprecation, ClaimKind, ClaimLifetime, ClaimProvenance,
    RagVisibility, RememberRequest, RememberSourceKind,
};
use crate::scan::{ScanClaimMetadata, ScanPromotionStatus};
use crate::store::CLAIMS_RELATIVE;
use crate::WikiError;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What must be kept, one file for each shared project.
pub(crate) const KEPT_FOLDER: &str = ".hive/config/cloud-projects";
/// The received columns, one file for each shared project.
pub(crate) const COPY_FOLDER: &str = ".hive/runtime/cloud/projects";
/// Upper bound of one state file: every row of every computer.
pub(crate) const MAX_STATE_BYTES: usize = 64 * 1024 * 1024;
/// Where received knowledge came from, as its claim names it.
const RECEIVED: &str = "cloud:project-knowledge";

fn state_path(folder: &str, collection: &str) -> PathBuf {
    Path::new(folder).join(format!("{collection}.json"))
}

fn json<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, WikiError> {
    serde_json::to_vec(value).map_err(|error| WikiError::Io(error.to_string()))
}

/// The state of a shared project; `None` when the project is not shared.
fn load_columns(root: &Dir, collection: &str) -> Result<Option<Columns>, WikiError> {
    let read = |folder, what| {
        read_bounded_optional(root, &state_path(folder, collection), MAX_STATE_BYTES, what)
    };
    let Some(kept) = read(KEPT_FOLDER, "shared project state")? else {
        return Ok(None);
    };
    let kept = serde_json::from_slice::<Kept>(&kept).map_err(|error| {
        // Going on would lose what was not sent and what must stay private.
        WikiError::Verification(format!("the state of a shared project is damaged: {error}"))
    })?;
    if kept.schema_version != COLUMN_SCHEMA_VERSION {
        return Err(WikiError::Verification(
            "another version of Hive wrote the state of a shared project; update Hive first"
                .to_owned(),
        ));
    }
    // A damaged copy is as good as none: it is received again.
    let copy = read(COPY_FOLDER, "received project columns")?
        .and_then(|copy| serde_json::from_slice::<Shared>(&copy).ok());
    Ok(Some(Columns::from_parts(kept, copy)))
}

/// Both files of a state. The copy stays away while it is lost, so half of one never looks whole.
fn state_writes(collection: &str, columns: &Columns) -> Result<Vec<(PathBuf, Vec<u8>)>, WikiError> {
    let (kept, copy) = columns.parts();
    let copy = if columns.is_lost() {
        Vec::new()
    } else {
        json(copy)?
    };
    Ok(vec![
        (state_path(KEPT_FOLDER, collection), json(&kept)?),
        (state_path(COPY_FOLDER, collection), copy),
    ])
}

/// What a claim says to other computers.
fn fact_of(claim: &CanonicalClaim) -> Fact {
    Fact {
        topic: claim.claim_key.clone(),
        text: claim.normalized_fact.trim().to_owned(),
        kind: claim.kind,
        // The replacement says that a claim ended; the fact keeps how it was known.
        status: if claim.status == AssertionStatus::Superseded {
            AssertionStatus::Observed
        } else {
            claim.status
        },
        visibility: claim.visibility,
        scan: claim.scan_metadata.clone(),
    }
}

/// The values beside the text, by the names other computers know.
fn labels_of(claim: &CanonicalClaim) -> BTreeMap<&'static str, Value> {
    let none = ClaimLifetime::default();
    let lifetime = claim.lifetime.as_ref().unwrap_or(&none);
    BTreeMap::from([
        ("subject", claim.subject.clone().into()),
        ("review_after", lifetime.review_after.clone().into()),
        ("expires_at", lifetime.expires_at.clone().into()),
        ("pinned", lifetime.pinned.into()),
        ("aliases", lifetime.aliases.clone().into()),
        ("reconfirmed_at", lifetime.reconfirmed_at.clone().into()),
    ])
}

fn is_default(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(set) => !set,
        Value::Array(values) => values.is_empty(),
        _ => false,
    }
}

/// Decides what may leave this computer (rule 13).
struct Privacy(OwnFolders);

impl Privacy {
    fn new(root_path: &Path, registry: &CollectionRegistry) -> Self {
        Self(OwnFolders::new(root_path, registry))
    }

    fn hold(&self, claim: &CanonicalClaim) -> Result<Hold, WikiError> {
        Ok(
            if is_kept_here(claim) || claim.visibility == RagVisibility::Confidential {
                Hold::Marked
            } else if self.hides(&json(&(fact_of(claim), labels_of(claim)))?) {
                Hold::Content
            } else {
                Hold::Open
            },
        )
    }

    /// What a claim tells others, without how far its promotion on this computer is.
    fn comparable(&self, claim: &CanonicalClaim) -> Fact {
        let mut fact = fact_of(claim);
        fact.hide_notes(&|said| self.hides(said));
        if let Some(scan) = &mut fact.scan {
            scan.global_promotion_candidate = false;
            scan.promotion_status = ScanPromotionStatus::NotCandidate;
        }
        fact
    }

    /// A likely secret, or a path of a folder of this computer.
    fn hides(&self, said: &[u8]) -> bool {
        crate::reject_likely_credentials(said).is_err() || self.0.named_in(said)
    }

    /// Whether the claim belongs in the private column. Words another computer sent already hide
    /// nothing any more, so only a mark counts for them.
    fn keeps(&self, claim: &CanonicalClaim, columns: &Columns) -> Result<bool, WikiError> {
        Ok(match self.hold(claim)? {
            Hold::Marked => true,
            Hold::Content => !columns.is_shared(&fact_of(claim).id()),
            Hold::Open => false,
        })
    }
}

/// Why a claim may not leave.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Hold {
    /// The user said so: "keep only on this computer" or confidential.
    Marked,
    /// What it says would tell a secret or a folder of this computer.
    Content,
    Open,
}

fn refused(refusal: Refusal) -> WikiError {
    WikiError::Conflict(refusal.to_string())
}

fn random() -> String {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 8];
    // Without a random number no tag is unique, and two statements would end together.
    getrandom::fill(&mut bytes).expect("the operating system has no random numbers");
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// Whether a file is part of a state. After an interrupted write either file can be missing the
/// last command: the next sync makes files and columns agree again, so the journal, which must
/// find all of its files, does not name them.
pub(crate) fn is_state(path: &Path) -> bool {
    path.starts_with(KEPT_FOLDER) || path.starts_with(COPY_FOLDER)
}

fn planned(root: &Dir, relative: PathBuf, bytes: Vec<u8>) -> Result<PlannedWrite, WikiError> {
    Ok(PlannedWrite {
        root_index: 0,
        logical_locator: relative.to_string_lossy().replace('\\', "/"),
        expected_bytes: read_bounded_optional(root, &relative, MAX_STATE_BYTES, "knowledge file")?,
        relative,
        bytes,
    })
}

fn claim_place(path: &Path) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(CLAIMS_RELATIVE).ok()?;
    let mut parts = rest.iter().map(|part| part.to_str());
    let (collection, file) = (parts.next()??, parts.next()??);
    (parts.next().is_none() && collection != USER_ROOT_COLLECTION_ID).then_some((collection, file))
}

/// Read the claims of one project as they are now. Files that are no knowledge are skipped, as
/// everywhere else.
fn claims_of(root: &Dir, collection: &str) -> Result<BTreeMap<PathBuf, CanonicalClaim>, WikiError> {
    let folder = Path::new(CLAIMS_RELATIVE).join(collection);
    let Some(claims) = super::open_optional_dir(root, &folder, "claim collection")? else {
        return Ok(BTreeMap::new());
    };
    let mut found = BTreeMap::new();
    for name in super::directory_names(&claims, "claim collection")? {
        let file = name.to_string_lossy().into_owned();
        if Path::new(&file).extension().and_then(|end| end.to_str()) != Some("md") {
            continue;
        }
        if let Ok(Some(bytes)) = crate::left_out::read(&claims, &name, super::MAX_CLAIM_BYTES) {
            if let Ok(claim) = crate::left_out::claim(&bytes, collection, &file) {
                found.insert(folder.join(&file), claim);
            }
        }
    }
    Ok(found)
}

/// The writes that tell the other computers what `writes` does to shared projects. They belong in
/// the same transaction.
///
/// # Errors
///
/// Returns an error when the copy of the columns is gone, when shared knowledge would become
/// private, or for a damaged state. The command then changes nothing.
pub(crate) fn record_writes(
    root: &Dir,
    root_path: &Path,
    registry: impl FnOnce() -> Result<CollectionRegistry, WikiError>,
    writes: &[(PathBuf, Vec<u8>)],
) -> Result<Vec<(PathBuf, Vec<u8>)>, WikiError> {
    record(root, root_path, registry, writes, false)
}

/// [`record_writes`] for an import: what it makes current was not said now, so it ends nothing
/// and brings nothing back that was forgotten (rule 16).
pub(super) fn record_import(
    root: &Dir,
    root_path: &Path,
    writes: &[PlannedWrite],
) -> Result<Vec<PlannedWrite>, WikiError> {
    let claims = writes
        .iter()
        .filter(|write| write.root_index == 0)
        .map(|write| (write.relative.clone(), write.bytes.clone()))
        .collect::<Vec<_>>();
    let registry = || Ok(load_registry(root_path, root)?.registry);
    record(root, root_path, registry, &claims, true)?
        .into_iter()
        .map(|(relative, bytes)| planned(root, relative, bytes))
        .collect()
}

fn record(
    root: &Dir,
    root_path: &Path,
    registry: impl FnOnce() -> Result<CollectionRegistry, WikiError>,
    writes: &[(PathBuf, Vec<u8>)],
    import: bool,
) -> Result<Vec<(PathBuf, Vec<u8>)>, WikiError> {
    let collections = writes
        .iter()
        .filter_map(|(path, _)| Some(claim_place(path)?.0.to_owned()))
        .collect::<BTreeSet<_>>();
    let mut shared = Vec::new();
    for collection in collections {
        if let Some(columns) = load_columns(root, &collection)? {
            shared.push((collection, columns));
        }
    }
    if shared.is_empty() {
        return Ok(Vec::new());
    }
    let privacy = Privacy::new(root_path, &registry()?);
    let mut records = Vec::new();
    for (collection, mut columns) in shared {
        let mut before = claims_of(root, &collection)?;
        let mut after = before.clone();
        for (path, bytes) in writes {
            if claim_place(path).is_none_or(|(of, _)| of != collection) {
                continue;
            }
            if bytes.is_empty() {
                after.remove(path);
            } else {
                after.insert(path.clone(), parse(path, bytes)?);
            }
        }
        let unchanged = columns.clone();
        if import {
            let new = {
                let was = current(&before);
                let is = current(&after).into_iter();
                is.filter(|(fact, _)| !was.contains_key(fact))
                    .map(|(_, claim)| (PathBuf::from(&claim.locator), claim.clone()))
                    .collect::<Claims>()
            };
            if columns.is_lost() && !new.is_empty() {
                return Err(refused(Refusal::NoCopy));
            }
            join(&mut columns, &new, &privacy)?;
            before.extend(new);
        }
        tell(&mut columns, &before, &after, &privacy)?;
        columns.seal(Some(&unchanged), &|said| privacy.hides(said));
        if columns != unchanged {
            records.extend(state_writes(&collection, &columns)?);
        }
    }
    Ok(records)
}

fn parse(path: &Path, bytes: &[u8]) -> Result<CanonicalClaim, WikiError> {
    let locator = path.to_string_lossy().replace('\\', "/");
    let text = std::str::from_utf8(bytes)
        .map_err(|error| WikiError::Verification(format!("claim is not UTF-8: {error}")))?;
    parse_claim_markdown(&locator, text).map_err(super::rag_error)
}

type Claims = BTreeMap<PathBuf, CanonicalClaim>;

/// The current claim of every fact; of several the first.
fn current(claims: &Claims) -> BTreeMap<String, &CanonicalClaim> {
    let mut current = BTreeMap::new();
    for claim in claims.values().filter(|claim| !is_retired(claim)) {
        current.entry(fact_of(claim).id()).or_insert(claim);
    }
    current
}

/// Turn the difference between the claims before and after a command into rows. Claims the command
/// left alone say nothing, whatever they are.
fn tell(
    columns: &mut Columns,
    before: &Claims,
    after: &Claims,
    privacy: &Privacy,
) -> Result<(), WikiError> {
    if columns.is_lost() && before != after {
        return Err(refused(Refusal::NoCopy));
    }
    let (was, is) = (current(before), current(after));
    for (fact, claim) in &is {
        let old = was.get(fact).copied();
        if old != Some(*claim) {
            tell_changed(columns, fact, old, claim, privacy)?;
        }
    }
    for (fact, claim) in &was {
        // Nobody else ever heard of a fact without a row.
        if is.contains_key(fact) || !columns.is_known(fact) {
            continue;
        }
        let mut by = None;
        if let Some(claim) = replacement(claim, after) {
            let id = fact_of(claim).id();
            // Choosing a file that no command wrote is the first word about it.
            if !columns.is_known(&id) && !is_retired(claim) {
                tell_changed(columns, &id, None, claim, privacy)?;
            }
            by = (id != *fact && columns.is_known(&id)).then_some(id);
        }
        columns.end(fact, by.as_deref()).map_err(refused)?;
    }
    Ok(())
}

/// What one current claim says now that it did not say before the command.
fn tell_changed(
    columns: &mut Columns,
    fact: &str,
    old: Option<&CanonicalClaim>,
    claim: &CanonicalClaim,
    privacy: &Privacy,
) -> Result<(), WikiError> {
    let hold = privacy.hold(claim)?;
    if let Some(old) = old {
        let was_marked = privacy.hold(old)? == Hold::Marked;
        let private = columns.is_private(fact);
        if hold == Hold::Marked && !was_marked && !private && columns.is_shared(fact) {
            return Err(refused(Refusal::AlreadyShared));
        }
        // Only taking a mark away lets a fact go (rule 15), not a folder that moved. What stands
        // beside the words goes along, so one hidden value keeps all of it here.
        let hidden = || -> Result<bool, WikiError> { Ok(privacy.hides(&json(&labels_of(claim))?)) };
        let goes = was_marked && private && hold != Hold::Marked;
        if goes && !privacy.keeps(claim, columns)? && !hidden()? {
            columns.release(fact).map_err(refused)?;
        }
        if privacy.comparable(old) != privacy.comparable(claim) && columns.is_known(fact) {
            // The new kind or evidence counts for everybody, so the older statements end.
            columns.end(fact, None).map_err(refused)?;
            say(columns, claim, privacy)?;
        }
    }
    let known = old.is_some() && columns.is_known(fact);
    if !known {
        // New, or a file no command wrote: changing it is the first word about it.
        say(columns, claim, privacy)?;
    }
    let old = old.filter(|_| known).map(labels_of);
    for (name, value) in labels_of(claim) {
        let same = match &old {
            Some(old) => old[name] == value,
            None => is_default(&value),
        };
        if same {
            continue;
        }
        if !columns.is_private(fact) && privacy.hides(&json(&value)?) {
            return Err(refused(Refusal::AlreadyShared));
        }
        columns
            .label(fact, name, value, &mut random)
            .map_err(refused)?;
    }
    Ok(())
}

fn say(columns: &mut Columns, claim: &CanonicalClaim, privacy: &Privacy) -> Result<(), WikiError> {
    let private = privacy.keeps(claim, columns)?;
    columns
        .say(&fact_of(claim), private, &mut random)
        .map_err(refused)
}

/// The claim that carries on for `ended`, when it is one of the same project.
fn replacement<'a>(ended: &CanonicalClaim, after: &'a Claims) -> Option<&'a CanonicalClaim> {
    let now = after
        .values()
        .find(|claim| claim.claim_id == ended.claim_id)
        .unwrap_or(ended);
    let named = now.replacement.as_ref().or_else(|| {
        let deprecated = now.lifetime.as_ref()?.deprecated.as_ref()?;
        deprecated.replaced_by.as_ref()
    });
    after
        .values()
        .find(|claim| Some(&claim.claim_id) == named || claim.supersedes.contains(&ended.claim_id))
}

/// Say a current fact again although its file stays as it is (rule 4). Without this the words of
/// this computer would leave with the computer that said them first.
///
/// # Errors
///
/// Returns an error when the copy of the columns is gone, or for a damaged state.
pub fn say_again(user_root: &Path, request: &RememberRequest) -> Result<(), WikiError> {
    let collection = request.collection_id.as_str();
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    if load_columns(&root, collection)?.is_none() {
        return Ok(());
    }
    let _lock = crate::CapabilityKnowledgeLock::acquire(&root)?;
    let Some(mut columns) = load_columns(&root, collection)? else {
        return Ok(());
    };
    // The row carries what the claim says; the request only names it.
    let id = fact_id(&request.claim_key, request.normalized_fact.trim());
    let claims = claims_of(&root, collection)?;
    let active = current(&claims).get(&id).copied();
    let ended = || claims.values().find(|claim| fact_of(claim).id() == id);
    let Some(claim) = active.or_else(ended) else {
        return Ok(());
    };
    let registry = load_registry(&root_path, &root)?.registry;
    let privacy = Privacy::new(&root_path, &registry);
    let older = columns.clone();
    say(&mut columns, claim, &privacy)?;
    columns.seal(Some(&older), &|said| privacy.hides(said));
    let mut writes = Vec::new();
    if active.is_none() {
        // It was forgotten on another computer, and its file still says so.
        reject_dirty(&root)?;
        let path = Path::new(&claim.locator);
        writes = claim_writes(collection, &columns, None, &claims, &privacy, "")?;
        writes.retain(|(changed, _)| changed == path);
    }
    commit(&root_path, &root, collection, &columns, writes)
}

fn commit(
    root_path: &Path,
    root: &Dir,
    collection: &str,
    columns: &Columns,
    claims: Vec<(PathBuf, Vec<u8>)>,
) -> Result<(), WikiError> {
    let state_only = claims.is_empty();
    let rebuild_index = !state_only && wiki_indexing_enabled(root)?;
    let mut writes = Vec::new();
    for (relative, bytes) in claims.into_iter().chain(state_writes(collection, columns)?) {
        let write = planned(root, relative, bytes)?;
        if write.expected_bytes.as_deref().unwrap_or_default() != write.bytes {
            writes.push(write);
        }
    }
    if writes.is_empty() {
        return Ok(());
    }
    writes.sort_by(|left, right| left.relative.cmp(&right.relative));
    if state_only {
        // No knowledge changes, so there is nothing a journal could protect.
        let mut snapshots = writes
            .iter()
            .map(|write| crate::CapabilityFileSnapshot::capture(root, &write.relative))
            .collect::<Result<Vec<_>, _>>()?;
        return crate::transactional_capability(root, &mut snapshots, |snapshots| {
            for (snapshot, write) in snapshots.iter_mut().zip(&writes) {
                if write.bytes.is_empty() {
                    snapshot.remove(root)?;
                } else {
                    snapshot.install_staged(root, &write.bytes)?;
                }
            }
            Ok(())
        });
    }
    let dir = root
        .try_clone()
        .map_err(|error| WikiError::Io(format!("cannot clone pinned user root: {error}")))?;
    let mut plan = ImportPlan {
        roots: vec![TargetRoot {
            collection_id: USER_ROOT_COLLECTION_ID.to_owned(),
            dir,
        }],
        entry_count: writes.len(),
        writes,
        added_count: 0,
        unchanged_count: 0,
        lifetime_updated_paths: Vec::new(),
        conflict_paths: Vec::new(),
        target_state_digest: String::new(),
        detached_collection_ids: Vec::new(),
    };
    activate_import(root_path, &mut plan, rebuild_index).map(|_| ())
}

/// Start sharing a project (rule 16): what is current here now goes up with the next sync, and
/// what must stay private goes into the private column. A project that is shared already stays as
/// it is.
///
/// # Errors
///
/// Returns an error for an unknown project, an unsafe user root or a failed write.
pub fn link_project(
    user_root: &Path,
    collection: &str,
    name: &str,
    computer: &str,
    cloud: &Shared,
    now: &str,
) -> Result<(), WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let _lock = crate::CapabilityKnowledgeLock::acquire(&root)?;
    reject_dirty(&root)?;
    let registry = known_project(&root_path, &root, collection)?;
    if load_columns(&root, collection)?.is_some() {
        return Ok(());
    }
    let heading = Heading {
        schema_version: COLUMN_SCHEMA_VERSION,
        n: 1,
        name: name.to_owned(),
        id: String::new(),
        saw: BTreeSet::new(),
        computer: computer.to_owned(),
        repository: None,
    };
    let mut columns = Columns::new(heading, &mut random);
    columns.receive(&checked(cloud, &columns, collection)?.0, &[], &mut random);
    let claims = claims_of(&root, collection)?;
    let privacy = Privacy::new(&root_path, &registry);
    join(&mut columns, &claims, &privacy)?;
    columns.seal(None, &|said| privacy.hides(said));
    let writes = claim_writes(collection, &columns, None, &claims, &privacy, now)?;
    commit(&root_path, &root, collection, &columns, writes)
}

fn known_project(
    root_path: &Path,
    root: &Dir,
    collection: &str,
) -> Result<CollectionRegistry, WikiError> {
    let registry = load_registry(root_path, root)?.registry;
    let known = registry
        .collections
        .iter()
        .any(|known| known.collection_id == collection && collection != USER_ROOT_COLLECTION_ID);
    if known {
        Ok(registry)
    } else {
        Err(WikiError::InvalidInput(format!(
            "unknown project collection: {collection}"
        )))
    }
}

/// Take the current claims of the files into the columns without a command.
fn join(columns: &mut Columns, claims: &Claims, privacy: &Privacy) -> Result<(), WikiError> {
    for (fact, claim) in current(claims) {
        let said = fact_of(claim);
        if privacy.keeps(claim, columns)? {
            columns.keep_private(&said, &mut random);
        } else {
            let known = columns.is_shared(&fact);
            columns.join(std::slice::from_ref(&said), &mut random);
            if known {
                // What the other computers set beside the same words counts.
                continue;
            }
        }
        for (name, value) in labels_of(claim) {
            if !is_default(&value) {
                match columns.label(&fact, name, value, &mut random) {
                    Ok(()) | Err(Refusal::NotHere) => {}
                    Err(refusal) => return Err(refused(refusal)),
                }
            }
        }
    }
    Ok(())
}

/// What one comparison with the cloud did here.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectSync {
    /// What the cloud lacks. Send it, then call [`confirm_sent`].
    pub send: Shared,
    /// Claims written or deleted here.
    pub changed: usize,
    /// Current files that no command wrote. They stay here and are not sent (rule 12).
    pub unknown_files: usize,
    /// Received rows that say something no Hive command writes. They are not taken over.
    pub damaged_rows: usize,
    /// The copy was gone or older than what this computer sent, so it goes on in a new column.
    pub new_column: bool,
}

/// Take over what the cloud has and make the claim files show the screen of the project. `now` is
/// the RFC 3339 time that claims ended elsewhere carry.
///
/// # Errors
///
/// Returns an error for a project that is not shared, a damaged state, or a failed transaction,
/// which restores every file.
pub fn sync_project_local(
    user_root: &Path,
    collection: &str,
    cloud: &Shared,
    now: &str,
) -> Result<ProjectSync, WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let _lock = crate::CapabilityKnowledgeLock::acquire(&root)?;
    reject_dirty(&root)?;
    let registry = known_project(&root_path, &root, collection)?;
    let Some(mut columns) = load_columns(&root, collection)? else {
        return Err(WikiError::InvalidInput(format!(
            "this project is not shared: {collection}"
        )));
    };
    let privacy = Privacy::new(&root_path, &registry);
    let claims = claims_of(&root, collection)?;
    // Without a copy nobody can say which files were already on the screen.
    let before = columns.view();
    let mut here = Vec::new();
    for claim in current(&claims).values() {
        if !privacy.keeps(claim, &columns)? {
            here.push(fact_of(claim));
        }
    }
    let (sound, damaged_rows) = checked(cloud, &columns, collection)?;
    let older = columns.clone();
    let new_column = columns.receive(&sound, &here, &mut random);
    columns.seal(Some(&older), &|said| privacy.hides(said));
    let writes = claim_writes(collection, &columns, Some(&older), &claims, &privacy, now)?;
    let changed = writes.len();
    commit(&root_path, &root, collection, &columns, writes)?;
    let view = columns.view();
    let unknown_files = current(&claims)
        .keys()
        .filter(|fact| !view.contains_key(*fact) && !before.contains_key(*fact))
        .count();
    Ok(ProjectSync {
        send: columns.to_send(cloud),
        changed,
        unknown_files,
        damaged_rows,
        new_column,
    })
}

/// The headings and rows of the cloud that may come in, and how many may not. The cloud is not
/// trusted: a row must say what its number names, and make a claim this Hive would store.
fn checked(
    cloud: &Shared,
    columns: &Columns,
    collection: &str,
) -> Result<(Shared, usize), WikiError> {
    let mut sound = cloud.clone();
    let mut damaged = 0;
    sound.headings.retain(|_, heading| {
        let name = &heading.name;
        let good = heading.schema_version == COLUMN_SCHEMA_VERSION
            && !name.trim().is_empty()
            && !name.chars().any(char::is_control);
        damaged += usize::from(!good);
        good
    });
    for (column, rows) in &mut sound.columns {
        let known = columns.shared.columns.get(column);
        let mut bad = Vec::new();
        for (fact, row) in rows.iter() {
            let same = known.and_then(|rows| rows.get(fact)) == Some(row);
            if !same && !is_sound(fact, row, collection)? {
                bad.push(fact.clone());
            }
        }
        damaged += bad.len();
        rows.retain(|fact, _| !bad.contains(fact));
    }
    Ok((sound, damaged))
}

fn is_sound(fact: &str, row: &Row, collection: &str) -> Result<bool, WikiError> {
    if row.schema_version != COLUMN_SCHEMA_VERSION {
        return Ok(false);
    }
    for (tag, said) in &row.statements {
        let said = &said.fact;
        if tag.is_empty()
            || said.id() != fact
            || text_id(&said.text) != row.text
            || said.text.trim() != said.text
            || said.visibility == RagVisibility::Confidential
        {
            return Ok(false);
        }
    }
    // Any fact will do to check the values.
    let any = Fact {
        topic: "project.value".to_owned(),
        text: "value".to_owned(),
        kind: ClaimKind::Decision,
        status: AssertionStatus::Observed,
        visibility: RagVisibility::ProjectPrivate,
        scan: None,
    };
    let facts = row.statements.values().map(|said| &said.fact);
    for said in facts.chain([&any]) {
        let shown = Shown {
            fact: said.clone(),
            ended_by: None,
            labels: BTreeMap::new(),
            unknown_author: false,
        };
        if !makes_a_claim(collection, fact, &shown)? {
            return Ok(false);
        }
    }
    for (name, values) in &row.labels {
        for value in values.set.values() {
            let shown = Shown {
                fact: any.clone(),
                ended_by: None,
                labels: BTreeMap::from([(name.clone(), value.clone())]),
                unknown_author: false,
            };
            if !makes_a_claim(collection, fact, &shown)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether this Hive would store the claim and read the same back.
fn makes_a_claim(collection: &str, fact: &str, shown: &Shown) -> Result<bool, WikiError> {
    let claim = received(collection, fact, shown, None, false, &|_, _, _| false)?;
    let Ok(text) = render_claim_markdown(&claim) else {
        return Ok(false);
    };
    let file = format!("{}.md", claim.claim_id);
    Ok(text.len() <= super::MAX_CLAIM_BYTES
        && crate::left_out::claim(text.as_bytes(), collection, &file)
            .is_ok_and(|read| read == claim))
}

/// Note that the cloud took everything the last [`sync_project_local`] returned.
///
/// # Errors
///
/// Returns an error for a damaged state or a failed write.
pub fn confirm_sent(user_root: &Path, collection: &str, sent: &Shared) -> Result<(), WikiError> {
    let root_path = crate::shared::canonical_root(user_root)?;
    let root = pin_absolute_directory(&root_path, "user root")?;
    let _lock = crate::CapabilityKnowledgeLock::acquire(&root)?;
    reject_dirty(&root)?;
    let Some(mut columns) = load_columns(&root, collection)? else {
        return Ok(());
    };
    columns.confirm(sent);
    commit(&root_path, &root, collection, &columns, Vec::new())
}

/// The claim files that make the folder show the screen. `older` is the state of the last run: a
/// fact that left its screen is deleted here, while a file nobody knows stays.
fn claim_writes(
    collection: &str,
    columns: &Columns,
    older: Option<&Columns>,
    claims: &Claims,
    privacy: &Privacy,
    now: &str,
) -> Result<Vec<(PathBuf, Vec<u8>)>, WikiError> {
    let view = columns.view();
    let before = older.map_or_else(BTreeMap::new, Columns::view);
    let mut by_fact = BTreeMap::<String, Vec<(&PathBuf, &CanonicalClaim)>>::new();
    for (path, claim) in claims {
        let same = by_fact.entry(fact_of(claim).id()).or_default();
        same.push((path, claim));
    }
    let numbers = by_fact
        .iter()
        .map(|(fact, same)| {
            let active = same.iter().find(|(_, claim)| !is_retired(claim));
            let (_, claim) = active.unwrap_or(&same[0]);
            (fact.clone(), claim.claim_id.clone())
        })
        .collect::<BTreeMap<_, _>>();
    let mut writes = Vec::new();
    for (fact, shown) in &view {
        let copies = older.into_iter().chain([columns]);
        let rows = copies.flat_map(|copy| copy.shared.columns.values());
        let shared = rows
            .filter_map(|rows| rows.get(fact))
            .flat_map(|row| row.statements.values())
            .filter_map(|said| said.fact.scan.as_ref())
            .collect::<Vec<_>>();
        let was_current = before.get(fact).is_some_and(Shown::is_current);
        // The screen replaces a note that a shared column has. Another one never left, unless this
        // computer forgot what it had received: then only what may not leave is sure to be its own.
        let stays = |here: &str, shown: Option<&str>, of: Note| {
            !shared.iter().any(|scan| of(scan) == Some(here))
                && (was_current || shown.is_none() || privacy.hides(here.as_bytes()))
        };
        let same = by_fact.remove(fact).unwrap_or_default();
        let active = same.iter().filter(|(_, claim)| !is_retired(claim));
        let active = active.copied().collect::<Vec<_>>();
        let mut next = Vec::new();
        if shown.is_current() {
            if active.is_empty() {
                let old = same.first().map(|(_, claim)| *claim);
                next.push(received(
                    collection,
                    fact,
                    shown,
                    old,
                    columns.is_private(fact),
                    &stays,
                )?);
            } else {
                next.extend(
                    active
                        .iter()
                        .map(|(_, claim)| labelled(claim, shown, &stays)),
                );
            }
        } else {
            next.extend(
                active
                    .iter()
                    .map(|(_, claim)| ended(claim, shown, &numbers, now)),
            );
        }
        for claim in next {
            let path = PathBuf::from(&claim.locator);
            if claims.get(&path) != Some(&claim) {
                let text = render_claim_markdown(&claim).map_err(super::rag_error)?;
                writes.push((path, text.into_bytes()));
            }
        }
    }
    let erased = |claim: &CanonicalClaim| {
        let text = text_id(&claim.normalized_fact);
        columns.shared.marks.contains_key(&text)
    };
    for (fact, same) in by_fact {
        for (path, claim) in same {
            if before.contains_key(&fact) || erased(claim) {
                writes.push((path.clone(), Vec::new()));
            }
        }
    }
    Ok(writes)
}

/// One of the notes of a scan.
type Note = fn(&ScanClaimMetadata) -> Option<&str>;
/// Whether a note of this computer stays although the screen has another one, or none.
type Stays<'a> = &'a dyn Fn(&str, Option<&str>, Note) -> bool;

/// `claim` with the values the screen shows, but the notes that never left.
fn labelled(claim: &CanonicalClaim, shown: &Shown, stays: Stays<'_>) -> CanonicalClaim {
    let mut next = claim.clone();
    let mut lifetime = next.lifetime.take().unwrap_or_default();
    let text = |value: &Value| value.as_str().map(str::to_owned);
    if !lifetime.keep_here && next.visibility != RagVisibility::Confidential {
        next.kind = shown.fact.kind;
        next.status = shown.fact.status;
        let here = next.scan_metadata.take();
        next.scan_metadata.clone_from(&shown.fact.scan);
        if let (Some(scan), Some(here)) = (&mut next.scan_metadata, here) {
            // How far the promotion is differs between computers.
            scan.global_promotion_candidate = here.global_promotion_candidate;
            scan.promotion_status = here.promotion_status;
            let notes: [(_, _, Note); 3] = [
                (&mut scan.version, here.version, |scan| {
                    scan.version.as_deref()
                }),
                (&mut scan.source_revision, here.source_revision, |scan| {
                    scan.source_revision.as_deref()
                }),
                (&mut scan.applicability, here.applicability, |scan| {
                    scan.applicability.as_deref()
                }),
            ];
            for (note, here, of) in notes {
                if here
                    .as_deref()
                    .is_some_and(|here| stays(here, note.as_deref(), of))
                {
                    *note = here;
                }
            }
        }
    }
    for (name, value) in &shown.labels {
        match name.as_str() {
            "subject" => next.subject = text(value),
            "review_after" => lifetime.review_after = text(value),
            "expires_at" => lifetime.expires_at = text(value),
            "pinned" => lifetime.pinned = value.as_bool().unwrap_or(false),
            "aliases" => {
                let values = value.as_array().into_iter().flatten();
                lifetime.aliases = values.filter_map(text).collect();
            }
            "reconfirmed_at" => lifetime.reconfirmed_at = text(value),
            // A later Hive may know more values; the row keeps them.
            _ => {}
        }
    }
    next.lifetime = (lifetime != ClaimLifetime::default()).then_some(lifetime);
    next.digest = claim_digest(&next);
    next
}

/// `claim` marked as ended, the way tidying does it.
fn ended(
    claim: &CanonicalClaim,
    shown: &Shown,
    numbers: &BTreeMap<String, String>,
    now: &str,
) -> CanonicalClaim {
    let mut next = claim.clone();
    let mut lifetime = next.lifetime.take().unwrap_or_default();
    let by = shown.ended_by.as_deref().filter(|by| *by != FORGOTTEN);
    lifetime.deprecated = Some(ClaimDeprecation {
        at: now.to_owned(),
        reason: if by.is_some() {
            "replaced on another computer".to_owned()
        } else {
            "forgotten on another computer".to_owned()
        },
        replaced_by: by.map(|by| {
            let here = numbers.get(by).cloned();
            here.unwrap_or_else(|| claim_id(&claim.collection_id, by))
        }),
    });
    next.lifetime = Some(lifetime);
    next.digest = claim_digest(&next);
    next
}

/// The number a received fact gets here; it never leaves this computer.
fn claim_id(collection: &str, fact: &str) -> String {
    let digest = sha256_digest(format!("project-fact-v1\0{collection}\0{fact}").as_bytes());
    format!("claim-{}", digest.trim_start_matches("sha256:"))
}

/// A current claim for a fact without one here. An ended claim of the same words comes back.
fn received(
    collection: &str,
    fact: &str,
    shown: &Shown,
    old: Option<&CanonicalClaim>,
    private: bool,
    stays: Stays<'_>,
) -> Result<CanonicalClaim, WikiError> {
    let said = &shown.fact;
    let mut claim = if let Some(old) = old {
        let mut claim = old.clone();
        if let Some(lifetime) = &mut claim.lifetime {
            lifetime.deprecated = None;
            lifetime.keep_here &= private;
        }
        if !private {
            claim.visibility = said.visibility;
        }
        claim.status = said.status;
        claim.replacement = None;
        claim
    } else {
        let claim_id = claim_id(collection, fact);
        CanonicalClaim {
            locator: format!("{CLAIMS_RELATIVE}/{collection}/{claim_id}.md"),
            claim_id,
            claim_key: said.topic.clone(),
            collection_id: collection.to_owned(),
            document_id: None,
            kind: said.kind,
            status: said.status,
            visibility: said.visibility,
            normalized_fact: said.text.clone(),
            subject: None,
            provenance: ClaimProvenance {
                source_kind: RememberSourceKind::ReviewedArtifact,
                summary: "received from another computer".to_owned(),
                locator: RECEIVED.to_owned(),
                digest: sha256_digest(&json(said)?),
            },
            scan_metadata: said.scan.clone(),
            revision: 1,
            sources: Vec::new(),
            supersedes: Vec::new(),
            replacement: None,
            observed_at: None,
            verified_at: None,
            digest: String::new(),
            lifetime: None,
        }
    };
    claim = labelled(&claim, shown, stays);
    Ok(claim)
}

#[cfg(test)]
mod tests;
