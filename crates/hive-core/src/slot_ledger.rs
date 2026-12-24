//! Shared slot record (OV170-157, design "자리 기록" and "예약 표와 복구").
//!
//! One record per repository, kept in the main checkout's `.hive/runtime/orchestrator/` so every
//! worktree sees the same generations, reservations and finished tasks. This module holds the
//! record shapes and the pure decisions; the CLI (`hive session slot`) reads and writes them
//! under one lock.
//!
//! - A generation folder `generations/gen-NNNN/` names the orchestrator. The largest number is
//!   current; creating the next one is the takeover, and creating a folder that already exists
//!   fails, so of two takeovers at once exactly one wins.
//! - A reservation (`slots/slot-N/task.json`) is bound to its generation by a ticket the claim
//!   returns once. The record keeps only the ticket's digest. Every later command shows the
//!   ticket, and a ticket from an older generation or another reservation changes nothing.
//! - A finished task is written to `done/` before its slot is removed and is never deleted:
//!   past [`DONE_FULL_RECORDS`] the oldest records shrink to one line in `done/index.jsonl`.

use crate::sha256_digest;
use serde::{Deserialize, Serialize};

/// The record folder, relative to the main checkout.
pub const SLOT_LEDGER_DIRECTORY: &str = ".hive/runtime/orchestrator";
/// Writing workers at once in a Git repository, whatever the number of worktrees, when the user
/// setup chose no other limit (OV170-187): a setup without the answer keeps this.
pub const DEFAULT_WRITING_SLOTS: u8 = 3;
/// The record's own ceiling (slot numbers are `u8`): the capacity under "no limit" in the user
/// setup (OV170-187). Every claim still stops at the slots the usage monitor allows now.
pub const UNLIMITED_WRITING_SLOTS: u8 = u8::MAX;
/// A folder that is not a Git repository has no worktrees: one writing worker.
pub const NON_GIT_WRITING_SLOTS: u8 = 1;
/// Full finished records kept before the oldest shrink to one index line.
pub const DONE_FULL_RECORDS: usize = 100;
/// A generation or slot folder left without its record this long, by a session that ended,
/// is treated as abandoned (design recovery table rows 1 and 2).
pub const ABANDONED_AFTER_SECONDS: u64 = 600;
/// A reservation still `launching` this long without `confirm-launch` needs reconciliation.
pub const LAUNCH_CONFIRM_SECONDS: u64 = 600;
/// Bytes of a task ID, a worker ID, a branch, a worktree path, a model or a pull request.
pub const MAX_FIELD_BYTES: usize = 256;

const TICKET_PREFIX: &str = "hive-slot.v1";

/// Where a reserved task stands. A slot folder holds its slot whatever the state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlotState {
    /// Reserved; the host is starting the worker.
    Launching,
    /// `confirm-launch` recorded the worker.
    Running,
    /// The worker opened its pull request; the slot stays held while it waits.
    PrOpen,
    /// The pull request is being merged.
    Merging,
    /// Merged or checked; the worker session, worktree and branch are being removed.
    Cleanup,
    /// The result could not be confirmed; the slot stays held until reconciled.
    Uncertain,
}

impl SlotState {
    pub const ALL: [Self; 6] = [
        Self::Launching,
        Self::Running,
        Self::PrOpen,
        Self::Merging,
        Self::Cleanup,
        Self::Uncertain,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Launching => "launching",
            Self::Running => "running",
            Self::PrOpen => "pr-open",
            Self::Merging => "merging",
            Self::Cleanup => "cleanup",
            Self::Uncertain => "uncertain",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == value)
    }

    /// Whether `update` may move a reservation from `self` to `next`. Only `confirm-launch`
    /// leaves `launching` for `running`; nothing returns to `launching`. Any state may become
    /// `uncertain`, and reconciliation may move `uncertain` to any later state.
    #[must_use]
    pub const fn may_update_to(self, next: Self) -> bool {
        use SlotState::{Cleanup, Merging, PrOpen, Running, Uncertain};
        matches!(
            (self, next),
            (_, Uncertain)
                | (Running, PrOpen | Merging | Cleanup)
                | (PrOpen, Running | Merging | Cleanup)
                | (Merging, PrOpen | Cleanup)
                | (Uncertain, Running | PrOpen | Merging | Cleanup)
        )
    }
}

/// How a finished reservation ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// The work merged, or a task without a pull request was checked.
    Done,
    /// No worker, worktree, branch or pull request was ever found.
    NeverStarted,
    /// The worker failed; `claim --retry` may start it once more.
    Failed,
    /// The orchestrator cancelled it.
    Cancelled,
}

impl Outcome {
    pub const ALL: [Self; 4] = [
        Self::Done,
        Self::NeverStarted,
        Self::Failed,
        Self::Cancelled,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::NeverStarted => "never-started",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == value)
    }
}

/// `generations/gen-NNNN/owner.json`: who owns a generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerRecord {
    pub schema_version: u8,
    pub generation: u32,
    pub host: String,
    pub session_id: String,
    pub process_id: u32,
    pub started_at_unix_seconds: u64,
    /// `first-start`, `same-session`, `owner-process-ended` or `owner-ended-confirmed`.
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_generation: Option<u32>,
    /// Generation folders found without an owner record and skipped (recovery row 1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abandoned_generations: Vec<u32>,
    /// Slots carried over from the previous generation with a new ticket.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transferred_slots: Vec<u8>,
}

/// `slots/slot-N/task.json`: one reservation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotTask {
    pub schema_version: u8,
    pub task_id: String,
    pub generation: u32,
    pub slot: u8,
    /// The digest of the ticket; the ticket itself is never stored.
    pub ticket_digest: String,
    /// 1 for the first run; `claim --retry` adds one.
    pub attempt: u8,
    pub state: SlotState,
    pub claimed_at_unix_seconds: u64,
    pub updated_at_unix_seconds: u64,
    /// The automatic-dispatch permit spent for this reservation (OV170-172).
    pub permit_id: String,
    pub usage_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transferred_from_generation: Option<u32>,
    /// The orchestrator's size estimate (OV170-166); a claim without one counts as large.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<TaskSize>,
    /// The worker difficulty the model is chosen for: `standard`, `light` or `trivial`, after
    /// `auto` lowered it one step (OV170-166).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<String>,
}

/// A task's size as the orchestrator records it from the brief's expected scope (files touched,
/// check time). Design "소비자: orchestrator".
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskSize {
    Large,
    Small,
}

impl TaskSize {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Large => "large",
            Self::Small => "small",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Large, Self::Small]
            .into_iter()
            .find(|size| size.as_str() == value)
    }
}

/// Worker difficulties, heaviest first; the same keys as `hive roster models --difficulty`.
pub const TASK_DIFFICULTIES: [&str; 3] = ["standard", "light", "trivial"];

/// What `auto`'s task size and tier bias make of one claim (design "소비자: orchestrator",
/// tests 15 and 16).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AutoAdmission {
    /// Start it at `difficulty`; `lowered` when `auto` moved it one step lighter.
    Admit {
        difficulty: Option<String>,
        lowered: bool,
    },
    /// `auto` allows small tasks only: split it into small tasks that merge on their own, or
    /// defer it.
    TooLarge,
    /// `auto` lowers tiers and the task is hard (marked by the orchestrator or raised after a
    /// quality failure): it is deferred, never run a tier lower. Reason: a lower tier failing
    /// and retrying uses more than waiting.
    Deferred,
}

/// Decide one claim from the `auto` bundle's `task_size` and `tier_bias`. A claim without a
/// size counts as large; a lowered claim without a difficulty starts from `standard`. Reviewers
/// hold no slot, so only workers are lowered.
#[must_use]
pub fn auto_admission(
    task_size: &str,
    tier_bias: &str,
    size: Option<TaskSize>,
    difficulty: Option<&str>,
    hard: bool,
) -> AutoAdmission {
    if task_size == "small" && size != Some(TaskSize::Small) {
        return AutoAdmission::TooLarge;
    }
    if tier_bias != "lower" {
        return AutoAdmission::Admit {
            difficulty: difficulty.map(str::to_owned),
            lowered: false,
        };
    }
    if hard {
        return AutoAdmission::Deferred;
    }
    let from = difficulty.unwrap_or(TASK_DIFFICULTIES[0]);
    let index = TASK_DIFFICULTIES
        .iter()
        .position(|known| *known == from)
        .unwrap_or(0);
    let to = TASK_DIFFICULTIES[(index + 1).min(TASK_DIFFICULTIES.len() - 1)];
    AutoAdmission::Admit {
        difficulty: Some(to.to_owned()),
        lowered: to != from,
    }
}

/// `done/<digest>.json`: a finished task, kept without a time limit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoneRecord {
    pub schema_version: u8,
    pub task_id: String,
    pub generation: u32,
    pub slot: u8,
    pub attempt: u8,
    pub outcome: Outcome,
    pub finished_at_unix_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
}

/// One line of `done/index.jsonl`: a finished record shrunk to its task, generation and time.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrimmedRecord {
    pub task_id: String,
    pub generation: u32,
    pub outcome: Outcome,
    pub finished_at_unix_seconds: u64,
}

impl From<&DoneRecord> for TrimmedRecord {
    fn from(record: &DoneRecord) -> Self {
        Self {
            task_id: record.task_id.clone(),
            generation: record.generation,
            outcome: record.outcome,
            finished_at_unix_seconds: record.finished_at_unix_seconds,
        }
    }
}

/// The parts of a ticket: `hive-slot.v1.<generation>.<slot>.<nonce>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub generation: u32,
    pub slot: u8,
    pub nonce: String,
}

impl Ticket {
    #[must_use]
    pub fn render(&self) -> String {
        format!(
            "{TICKET_PREFIX}.{}.{}.{}",
            self.generation, self.slot, self.nonce
        )
    }

    /// Read a ticket. The nonce is 32 lowercase hex digits.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let rest = value.strip_prefix(TICKET_PREFIX)?.strip_prefix('.')?;
        let mut parts = rest.split('.');
        let generation = parts.next()?.parse::<u32>().ok().filter(|g| *g > 0)?;
        let slot = parts.next()?.parse::<u8>().ok().filter(|s| *s > 0)?;
        let nonce = parts.next()?;
        if parts.next().is_some()
            || nonce.len() != 32
            || !nonce
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return None;
        }
        Some(Self {
            generation,
            slot,
            nonce: nonce.to_owned(),
        })
    }
}

/// The digest stored in place of a ticket.
#[must_use]
pub fn ticket_digest(ticket: &str) -> String {
    sha256_digest(ticket.as_bytes())
}

/// `gen-0001` for generation 1.
#[must_use]
pub fn generation_folder(generation: u32) -> String {
    format!("gen-{generation:04}")
}

/// The generation a folder name names, or `None` for any other name.
#[must_use]
pub fn parse_generation_folder(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("gen-")?;
    if digits.len() < 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits
        .parse::<u32>()
        .ok()
        .filter(|generation| *generation > 0 && generation_folder(*generation) == name)
}

/// The writing slots of one repository (OV170-187). `limit` is the user's setting: `Some(n)` for
/// a number, `None` for "no limit". A folder without Git keeps its single slot. The usage
/// monitor's allowed slots are checked separately on every claim, so the slots that may be
/// taken now are the smaller of the two.
#[must_use]
pub fn writing_capacity(git: bool, limit: Option<u8>) -> u8 {
    if !git {
        return NON_GIT_WRITING_SLOTS;
    }
    limit.map_or(UNLIMITED_WRITING_SLOTS, |limit| limit.max(1))
}

/// `slot-2` for slot 2.
#[must_use]
pub fn slot_folder(slot: u8) -> String {
    format!("slot-{slot}")
}

#[must_use]
pub fn parse_slot_folder(name: &str) -> Option<u8> {
    let slot = name.strip_prefix("slot-")?.parse::<u8>().ok()?;
    (slot > 0 && slot_folder(slot) == name).then_some(slot)
}

/// The file name of a finished task: task IDs may hold any character, so the name is the
/// digest's hex.
#[must_use]
pub fn done_file_name(task_id: &str) -> String {
    let digest = sha256_digest(task_id.as_bytes());
    format!("{}.json", digest.trim_start_matches("sha256:"))
}

/// Check a free-text field: 1 to [`MAX_FIELD_BYTES`] bytes, no control characters.
///
/// # Errors
/// Names the field when the value is empty, too long or holds a control character.
pub fn check_field(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > MAX_FIELD_BYTES || value.chars().any(char::is_control) {
        return Err(format!(
            "{name} must be 1 to {MAX_FIELD_BYTES} bytes without control characters"
        ));
    }
    Ok(())
}

/// What a generation folder without its owner record means (recovery row 1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnownedGeneration {
    /// Younger than [`ABANDONED_AFTER_SECONDS`]: another session may still be writing it.
    Initializing,
    /// Old enough to be skipped by the next takeover and recorded as abandoned.
    Abandoned,
}

#[must_use]
pub const fn classify_unowned(age_seconds: u64) -> UnownedGeneration {
    if age_seconds >= ABANDONED_AFTER_SECONDS {
        UnownedGeneration::Abandoned
    } else {
        UnownedGeneration::Initializing
    }
}

/// What reconciliation a reservation needs (recovery rows 2 and 3), if any.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SlotRecovery {
    /// Nothing to reconcile.
    None,
    /// A slot folder without `task.json`, old enough: release it as `never-started`.
    OrphanFolder,
    /// A slot folder without `task.json`, still young: leave it.
    FolderInitializing,
    /// `launching` without `confirm-launch` for too long: compare host sessions, worktrees,
    /// branches and pull requests; no trace means `never-started`, a trace means `uncertain`.
    LaunchUnconfirmed,
    /// `uncertain`: compare before anything new starts for this task.
    Uncertain,
    /// The reservation belongs to an older generation and has not been carried over.
    OlderGeneration,
}

impl SlotRecovery {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::OrphanFolder => "orphan-folder",
            Self::FolderInitializing => "folder-initializing",
            Self::LaunchUnconfirmed => "launch-unconfirmed",
            Self::Uncertain => "uncertain",
            Self::OlderGeneration => "older-generation",
        }
    }
}

/// Classify one slot folder. `task` is `None` when the folder has no `task.json`.
#[must_use]
pub fn classify_slot(
    task: Option<&SlotTask>,
    folder_age_seconds: u64,
    current_generation: u32,
    now: u64,
) -> SlotRecovery {
    let Some(task) = task else {
        return if folder_age_seconds >= ABANDONED_AFTER_SECONDS {
            SlotRecovery::OrphanFolder
        } else {
            SlotRecovery::FolderInitializing
        };
    };
    if task.generation != current_generation {
        return SlotRecovery::OlderGeneration;
    }
    match task.state {
        SlotState::Launching
            if now.saturating_sub(task.claimed_at_unix_seconds) >= LAUNCH_CONFIRM_SECONDS =>
        {
            SlotRecovery::LaunchUnconfirmed
        }
        SlotState::Uncertain => SlotRecovery::Uncertain,
        _ => SlotRecovery::None,
    }
}

/// Which full records shrink to index lines so that at most [`DONE_FULL_RECORDS`] stay: the
/// oldest by finish time, then by task ID.
#[must_use]
pub fn records_to_trim(records: &[DoneRecord]) -> Vec<usize> {
    if records.len() <= DONE_FULL_RECORDS {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..records.len()).collect();
    order.sort_by(|left, right| {
        let (left, right) = (&records[*left], &records[*right]);
        left.finished_at_unix_seconds
            .cmp(&right.finished_at_unix_seconds)
            .then_with(|| left.task_id.cmp(&right.task_id))
    });
    order.truncate(records.len() - DONE_FULL_RECORDS);
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Design tests 15 and 16: a large task under `small` is never started as it is; under
    /// `lower` an easy task moves one step lighter and a hard one is deferred.
    #[test]
    fn auto_admission_follows_task_size_and_tier_bias() {
        use AutoAdmission::{Admit, Deferred, TooLarge};
        let small = Some(TaskSize::Small);
        let large = Some(TaskSize::Large);
        assert_eq!(
            auto_admission("small", "lower", large, None, false),
            TooLarge
        );
        assert_eq!(
            auto_admission("small", "lower", None, None, false),
            TooLarge
        );
        for (from, to, lowered) in [
            (None, "light", true),
            (Some("standard"), "light", true),
            (Some("light"), "trivial", true),
            (Some("trivial"), "trivial", false),
        ] {
            assert_eq!(
                auto_admission("small", "lower", small, from, false),
                Admit {
                    difficulty: Some(to.to_owned()),
                    lowered
                },
                "{from:?}"
            );
        }
        assert_eq!(
            auto_admission("small", "lower", small, None, true),
            Deferred
        );
        for task_size in ["large", "normal"] {
            assert_eq!(
                auto_admission(task_size, "as-table", large, Some("standard"), true),
                Admit {
                    difficulty: Some("standard".to_owned()),
                    lowered: false
                }
            );
        }
        assert_eq!(TaskSize::parse("small"), small);
        assert_eq!(TaskSize::parse("medium"), None);
    }

    #[test]
    fn tickets_round_trip_and_reject_other_shapes() {
        let ticket = Ticket {
            generation: 12,
            slot: 3,
            nonce: "0123456789abcdef0123456789abcdef".to_owned(),
        };
        assert_eq!(Ticket::parse(&ticket.render()), Some(ticket.clone()));
        for bad in [
            "hive-slot.v1.0.1.0123456789abcdef0123456789abcdef",
            "hive-slot.v1.1.0.0123456789abcdef0123456789abcdef",
            "hive-slot.v1.1.1.0123456789ABCDEF0123456789abcdef",
            "hive-slot.v1.1.1.0123",
            "hive-slot.v2.1.1.0123456789abcdef0123456789abcdef",
            "hive-slot.v1.1.1.0123456789abcdef0123456789abcdef.x",
        ] {
            assert_eq!(Ticket::parse(bad), None, "{bad}");
        }
    }

    /// OV170-187: the user's number, "no limit" up to the record's ceiling, one slot without Git.
    #[test]
    fn writing_capacity_follows_the_setting() {
        assert_eq!(writing_capacity(true, Some(DEFAULT_WRITING_SLOTS)), 3);
        assert_eq!(writing_capacity(true, Some(5)), 5);
        assert_eq!(writing_capacity(true, Some(1)), 1);
        assert_eq!(writing_capacity(true, Some(0)), 1);
        assert_eq!(writing_capacity(true, None), UNLIMITED_WRITING_SLOTS);
        assert_eq!(writing_capacity(false, Some(5)), NON_GIT_WRITING_SLOTS);
        assert_eq!(writing_capacity(false, None), NON_GIT_WRITING_SLOTS);
    }

    #[test]
    fn folder_names_are_canonical() {
        assert_eq!(generation_folder(1), "gen-0001");
        assert_eq!(parse_generation_folder("gen-0001"), Some(1));
        assert_eq!(parse_generation_folder("gen-12345"), Some(12_345));
        for bad in ["gen-1", "gen-00001", "gen-0000", "gen-000a", "slot-1"] {
            assert_eq!(parse_generation_folder(bad), None, "{bad}");
        }
        assert_eq!(parse_slot_folder("slot-3"), Some(3));
        for bad in ["slot-0", "slot-03", "slot-", "gen-0001"] {
            assert_eq!(parse_slot_folder(bad), None, "{bad}");
        }
    }

    #[test]
    fn launching_is_left_only_by_confirm_launch() {
        use SlotState::{Cleanup, Launching, Merging, PrOpen, Running, Uncertain};
        assert!(!Launching.may_update_to(Running));
        assert!(Launching.may_update_to(Uncertain));
        for state in SlotState::ALL {
            assert!(!state.may_update_to(Launching), "{state:?}");
            assert!(state.may_update_to(Uncertain), "{state:?}");
        }
        assert!(Running.may_update_to(PrOpen));
        assert!(PrOpen.may_update_to(Merging));
        assert!(Merging.may_update_to(Cleanup));
        assert!(Uncertain.may_update_to(Running));
        assert!(!Cleanup.may_update_to(Running));
    }

    #[test]
    fn recovery_follows_the_design_table() {
        assert_eq!(classify_unowned(599), UnownedGeneration::Initializing);
        assert_eq!(classify_unowned(600), UnownedGeneration::Abandoned);
        assert_eq!(
            classify_slot(None, 30, 1, 0),
            SlotRecovery::FolderInitializing
        );
        assert_eq!(classify_slot(None, 600, 1, 0), SlotRecovery::OrphanFolder);
        let mut task = SlotTask {
            schema_version: 1,
            task_id: "t".to_owned(),
            generation: 2,
            slot: 1,
            ticket_digest: ticket_digest("x"),
            attempt: 1,
            state: SlotState::Launching,
            claimed_at_unix_seconds: 1_000,
            updated_at_unix_seconds: 1_000,
            permit_id: "p".to_owned(),
            usage_code: "hive.usage-allowed".to_owned(),
            worker: None,
            branch: None,
            worktree: None,
            model: None,
            pull_request: None,
            transferred_from_generation: None,
            size: None,
            difficulty: None,
        };
        assert_eq!(classify_slot(Some(&task), 0, 2, 1_100), SlotRecovery::None);
        assert_eq!(
            classify_slot(Some(&task), 0, 2, 1_600),
            SlotRecovery::LaunchUnconfirmed
        );
        assert_eq!(
            classify_slot(Some(&task), 0, 3, 1_100),
            SlotRecovery::OlderGeneration
        );
        task.state = SlotState::Uncertain;
        assert_eq!(
            classify_slot(Some(&task), 0, 2, 1_100),
            SlotRecovery::Uncertain
        );
    }

    #[test]
    fn the_oldest_records_beyond_one_hundred_are_trimmed() {
        let records: Vec<DoneRecord> = (0..103u64)
            .map(|index| DoneRecord {
                schema_version: 1,
                task_id: format!("task-{index:03}"),
                generation: 1,
                slot: 1,
                attempt: 1,
                outcome: Outcome::Done,
                finished_at_unix_seconds: 10_000 - index,
                pull_request: None,
                worker: None,
            })
            .collect();
        let trimmed: Vec<&str> = records_to_trim(&records)
            .into_iter()
            .map(|index| records[index].task_id.as_str())
            .collect();
        assert_eq!(trimmed, ["task-102", "task-101", "task-100"]);
        assert_eq!(records_to_trim(&records[..100]), Vec::<usize>::new());
    }
}
