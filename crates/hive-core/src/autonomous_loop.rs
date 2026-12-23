//! Autonomous-loop contracts: inputs, iteration state, stop conditions and recovery (0.17.0).
//!
//! Hive owns only the goal, scorecard, budget and deterministic state. Every model call and
//! worker process belongs to the host: Claude continues inside the interactive host with its
//! official `/loop`, scheduled tasks, hooks or subagents; Codex runs as an official
//! non-interactive worker launched by a host-owned handler. Antigravity and the retired Gemini
//! CLI are never workers or critics (Google's Antigravity terms). This module performs no I/O,
//! launches no process and calls no provider. Worker authority comes from signed summons
//! (ADR-0027); the file inbox only carries plan envelopes and results.

use crate::sha256_digest;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod usage_wait;
pub use usage_wait::{
    binding_floor, floor_hits, resume_needed_percent, strictest_floor, AutoGate, BindingFloor,
    FloorKind, LoopFloor, PauseReason,
};

/// Current autonomous-loop document schema version.
pub const LOOP_SCHEMA_VERSION: u32 = 1;
/// Largest number of iterations one loop may run.
pub const MAX_ITERATIONS: u32 = 200;
/// Longest wall-clock budget: one day.
pub const MAX_WALL_SECONDS: u64 = 24 * 60 * 60;
/// Shortest wall-clock budget.
pub const MIN_WALL_SECONDS: u64 = 60;
/// Largest scorecard.
pub const MAX_SCORE_ITEMS: usize = 32;
/// Largest decision-point list.
pub const MAX_DECISION_POINTS: usize = 32;
/// Most tasks one parallel iteration runs at once (one slot batch, OV170-159).
pub const MAX_PARALLEL_TASKS: usize = 3;
/// Longest worker, conductor or critic identifier Hive records.
const MAX_IDENTITY_BYTES: usize = 200;
/// Weight tolerance when checking that scorecard weights sum to one.
const WEIGHT_TOLERANCE: f64 = 1e-6;

/// Goal document reference. Hive stores its digest, never a model-written rewrite.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopGoal {
    pub goal_id: String,
    pub title: String,
    pub document_digest: String,
    pub acceptance: Vec<String>,
}

/// What one scorecard item measures.
#[derive(Debug, Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScoreKind {
    Build,
    Test,
    Lint,
    Accessibility,
    VisualDiff,
    Critique,
    Custom,
}

impl ScoreKind {
    /// Deterministic checks run the same way every time; critique comes from an independent
    /// critic: another provider when usable, otherwise a fresh same-provider context.
    #[must_use]
    pub const fn deterministic(self) -> bool {
        !matches!(self, Self::Critique)
    }
}

/// One scored item: a deterministic check or a critique, scored 0.00–1.00.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScoreItem {
    pub id: String,
    pub kind: ScoreKind,
    pub weight: f64,
    pub pass_threshold: f64,
}

/// Weighted scorecard. Weights sum to 1.00.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scorecard {
    pub items: Vec<ScoreItem>,
}

/// Iteration, time and usage limits plus the plateau and repeated-failure rules.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopBudget {
    pub max_iterations: u32,
    pub max_wall_seconds: u64,
    /// Stop before the host's remaining usage falls below this percent.
    pub usage_floor_percent: u8,
    /// Stop after this many consecutive iterations without a higher total score.
    pub plateau_iterations: u32,
    /// Stop after the same failing check set repeats this many times.
    pub repeated_failure_limit: u32,
    /// Optional deadline (OV170-008): after it, a usage-floor pause is never resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_unix_seconds: Option<u64>,
}

/// A point where a person must decide; the loop never decides it alone.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionPoint {
    pub id: String,
    pub question: String,
    /// The step cannot be undone (deleting data, publishing, pushing, merging, paying).
    pub irreversible: bool,
    /// Answer labels, one reaction emoji each (OV170-005). Empty means approve/reject.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

/// Complete, validated input for one autonomous loop.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopInput {
    pub schema_version: u32,
    pub goal: LoopGoal,
    pub scorecard: Scorecard,
    pub budget: LoopBudget,
    pub decision_points: Vec<DecisionPoint>,
    /// Where decision requests go (OV170-005). Absent means no Discord decision requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_channel: Option<crate::loop_decision::DecisionChannel>,
    /// How iterations run (OV170-159). `single` is omitted, so older inputs keep their digest.
    #[serde(default, skip_serializing_if = "LoopMode::is_single")]
    pub mode: LoopMode,
}

/// How one loop runs its iterations, chosen when the loop starts (OV170-159).
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoopMode {
    /// One worker per iteration (the behavior before 0.17.0).
    #[default]
    Single,
    /// One slot batch per iteration: up to [`MAX_PARALLEL_TASKS`] tasks on the host provider.
    Parallel,
}

impl LoopMode {
    /// Parse the `hive loop start --mode` value.
    ///
    /// # Errors
    ///
    /// Returns an error for any other value.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "single" => Ok(Self::Single),
            "parallel" => Ok(Self::Parallel),
            _ => Err("--mode must be single or parallel".into()),
        }
    }

    /// Mode name as written in records and guidance.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Parallel => "parallel",
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    const fn is_single(&self) -> bool {
        matches!(self, Self::Single)
    }
}

/// How independent one critique was (decision 16, OV170-159).
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Independence {
    /// Another provider critiqued the result.
    CrossProvider,
    /// The worker's provider critiqued in a fresh session or subagent that is neither a worker
    /// nor the conductor of the iteration.
    SameProviderFreshContext,
}

impl Independence {
    /// Label as written in records and the loop report.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CrossProvider => "cross-provider",
            Self::SameProviderFreshContext => "same-provider-fresh-context",
        }
    }
}

/// State of one task inside a parallel iteration (OV170-159).
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskState {
    Running,
    Done,
    Cancelled,
    Blocked,
    /// The receipt is missing or the outcome cannot be confirmed; never rerun automatically.
    Uncertain,
}

impl TaskState {
    /// Whether the task no longer runs.
    #[must_use]
    pub const fn terminal(self) -> bool {
        !matches!(self, Self::Running)
    }

    /// State name as written in records.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Blocked => "blocked",
            Self::Uncertain => "uncertain",
        }
    }
}

/// One task of a parallel iteration, identified by `(iteration dedupe key, task id)`.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopTask {
    pub task_id: String,
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_digest: Option<String>,
}

fn valid_slug(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// A score is a finite number from 0.00 to 1.00 with at most two decimals.
#[must_use]
pub fn valid_score(value: f64) -> bool {
    value.is_finite()
        && (0.0..=1.0).contains(&value)
        && ((value * 100.0).round() - value * 100.0).abs() < 1e-9
}

fn text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn check_identity(value: Option<&str>, name: &str) -> Result<(), String> {
    match value {
        Some(value) if !text(value, MAX_IDENTITY_BYTES) => Err(format!(
            "{name} must be 1 to {MAX_IDENTITY_BYTES} bytes of printable text"
        )),
        _ => Ok(()),
    }
}

/// Decide how independent a critique is (decision 16, OV170-159). Another provider is
/// cross-provider. The worker's own provider is allowed in a fresh context. A critic whose id
/// equals a worker or the conductor of the iteration is refused (self-review is not an
/// independent review). A same-provider critique whose ids cannot be compared is uncertain and
/// refused until the host reports them.
fn critique_independence(
    iteration: &Iteration,
    critic: Provider,
    critic_id: Option<&str>,
) -> Result<Independence, String> {
    if let Some(id) = critic_id {
        if iteration.worker_ids.iter().any(|worker| worker == id)
            || iteration.conductor_id.as_deref() == Some(id)
        {
            return Err(
                "self-review is not an independent critique: the critic is a worker or the conductor of this iteration"
                    .into(),
            );
        }
    }
    if critic != iteration.worker {
        return Ok(Independence::CrossProvider);
    }
    let unknown_worker = iteration.worker_ids.is_empty()
        || iteration
            .tasks
            .iter()
            .any(|task| task.state == TaskState::Done && task.worker_id.is_none());
    if critic_id.is_none() || unknown_worker || iteration.conductor_id.is_none() {
        return Err(
            "a same-provider critique needs critic_id, the worker ids and the conductor_id; without them its independence is uncertain"
                .into(),
        );
    }
    Ok(Independence::SameProviderFreshContext)
}

/// Close the work step of a parallel iteration once every task ended. An uncertain task closes
/// the iteration as incomplete; otherwise the bundle digests bind every task's outcome.
fn settle_tasks(iteration: &mut Iteration) {
    if !iteration.tasks.iter().all(|task| task.state.terminal()) {
        return;
    }
    if iteration
        .tasks
        .iter()
        .any(|task| task.state == TaskState::Uncertain)
    {
        iteration.phase = Phase::Incomplete;
        return;
    }
    let outcome = |task: &LoopTask, digest: Option<&String>| {
        digest.map_or_else(|| task.state.as_str().to_owned(), Clone::clone)
    };
    let receipts: Vec<(String, String)> = iteration
        .tasks
        .iter()
        .map(|task| {
            (
                task.task_id.clone(),
                outcome(task, task.receipt_digest.as_ref()),
            )
        })
        .collect();
    let changes: Vec<(String, String)> = iteration
        .tasks
        .iter()
        .map(|task| {
            (
                task.task_id.clone(),
                outcome(task, task.changes_digest.as_ref()),
            )
        })
        .collect();
    let bundle = |pairs: &[(String, String)]| {
        let borrowed: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(task, digest)| (task.as_str(), digest.as_str()))
            .collect();
        crate::host_receipt::bundle_fingerprint(&borrowed)
    };
    iteration.receipt_digest = Some(bundle(&receipts));
    iteration.changes_digest = Some(bundle(&changes));
    iteration.phase = Phase::Worked;
}

impl LoopInput {
    /// Reject malformed goals, scorecards, budgets and decision points.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason for the first invalid field.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != LOOP_SCHEMA_VERSION {
            return Err(format!(
                "loop input schema_version must be {LOOP_SCHEMA_VERSION}"
            ));
        }
        let goal = &self.goal;
        if !valid_slug(&goal.goal_id)
            || !text(&goal.title, 200)
            || !valid_digest(&goal.document_digest)
        {
            return Err(
                "goal needs a slug id, a title and the sha256 digest of the goal document".into(),
            );
        }
        if goal.acceptance.is_empty()
            || goal.acceptance.len() > 32
            || !goal.acceptance.iter().all(|item| text(item, 400))
        {
            return Err("goal needs 1 to 32 acceptance statements".into());
        }
        let items = &self.scorecard.items;
        if items.is_empty() || items.len() > MAX_SCORE_ITEMS {
            return Err(format!("scorecard needs 1 to {MAX_SCORE_ITEMS} items"));
        }
        let mut ids = BTreeSet::new();
        for item in items {
            if !valid_slug(&item.id) || !ids.insert(item.id.as_str()) {
                return Err(format!(
                    "scorecard item id is invalid or duplicated: {}",
                    item.id
                ));
            }
            if !(item.weight.is_finite() && item.weight > 0.0 && item.weight <= 1.0) {
                return Err(format!(
                    "scorecard weight must be above 0 and at most 1: {}",
                    item.id
                ));
            }
            if !valid_score(item.pass_threshold) {
                return Err(format!(
                    "pass threshold must be 0.00–1.00 with two decimals: {}",
                    item.id
                ));
            }
        }
        let total: f64 = items.iter().map(|item| item.weight).sum();
        if (total - 1.0).abs() > WEIGHT_TOLERANCE {
            return Err(format!(
                "scorecard weights must sum to 1.00, got {total:.4}"
            ));
        }
        if !items.iter().any(|item| item.kind.deterministic()) {
            return Err("scorecard needs at least one deterministic check".into());
        }
        let budget = &self.budget;
        if !(1..=MAX_ITERATIONS).contains(&budget.max_iterations) {
            return Err(format!("max_iterations must be 1 to {MAX_ITERATIONS}"));
        }
        if !(MIN_WALL_SECONDS..=MAX_WALL_SECONDS).contains(&budget.max_wall_seconds) {
            return Err(format!(
                "max_wall_seconds must be {MIN_WALL_SECONDS} to {MAX_WALL_SECONDS}"
            ));
        }
        if budget.usage_floor_percent > 99 {
            return Err("usage_floor_percent must be 0 to 99".into());
        }
        if budget.deadline_unix_seconds == Some(0) {
            return Err("deadline_unix_seconds must be a real time, not 0".into());
        }
        if !(1..=20).contains(&budget.plateau_iterations)
            || !(1..=20).contains(&budget.repeated_failure_limit)
        {
            return Err("plateau_iterations and repeated_failure_limit must be 1 to 20".into());
        }
        if self.decision_points.len() > MAX_DECISION_POINTS {
            return Err(format!("at most {MAX_DECISION_POINTS} decision points"));
        }
        let mut decision_ids = BTreeSet::new();
        for point in &self.decision_points {
            if !valid_slug(&point.id)
                || !decision_ids.insert(point.id.as_str())
                || !text(&point.question, 400)
            {
                return Err(format!(
                    "decision point is invalid or duplicated: {}",
                    point.id
                ));
            }
            crate::loop_decision::validate_point_options(&point.options)
                .map_err(|error| format!("decision point {}: {error}", point.id))?;
        }
        if let Some(channel) = &self.decision_channel {
            channel.validate()?;
        }
        Ok(())
    }

    /// Stable digest of the validated input; every state record binds to it.
    ///
    /// # Errors
    ///
    /// Returns an error when the input cannot be serialized.
    pub fn digest(&self) -> Result<String, String> {
        serde_json::to_vec(self)
            .map(|bytes| sha256_digest(&bytes))
            .map_err(|error| error.to_string())
    }

    /// Weighted total of one iteration's scores; missing items count as zero.
    #[must_use]
    pub fn total(&self, scores: &BTreeMap<String, f64>) -> f64 {
        let total: f64 = self
            .scorecard
            .items
            .iter()
            .map(|item| item.weight * scores.get(&item.id).copied().unwrap_or(0.0))
            .sum();
        (total * 100.0).round() / 100.0
    }

    /// Items whose score is below their pass threshold, sorted by id.
    #[must_use]
    pub fn failing(&self, scores: &BTreeMap<String, f64>) -> Vec<String> {
        self.scorecard
            .items
            .iter()
            .filter(|item| scores.get(&item.id).copied().unwrap_or(0.0) < item.pass_threshold)
            .map(|item| item.id.clone())
            .collect()
    }
}

/// Which host runs the work in one iteration.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    Claude,
    Codex,
}

/// Step reached inside one iteration.
#[derive(Debug, Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// The host's official continuation started this iteration.
    Continued,
    /// Hive prepared the plan envelope.
    Planned,
    /// The worker returned a receipt.
    Worked,
    /// Deterministic checks were scored.
    Checked,
    /// An independent critique was recorded (another provider, or a fresh same-provider
    /// context; decision 16).
    Critiqued,
    /// Hive judged the iteration.
    Judged,
    /// The worker receipt is missing after its lease; never re-dispatched automatically.
    DispatchUncertain,
    /// A parallel iteration ended with an uncertain task: closed without a verdict, left out of
    /// progress, and the task is reconciled in the next iteration (OV170-159).
    Incomplete,
}

/// Why a loop stopped.
#[derive(Debug, Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "reason")]
pub enum StopReason {
    /// Every check passed and no critique was severe.
    Passed,
    /// The iteration budget is spent.
    IterationBudget,
    /// The wall-clock budget is spent.
    TimeBudget,
    /// The host's remaining usage reached the floor.
    UsageFloor { remaining_percent: u8 },
    /// `auto` answered `wait-reset` at an iteration start: the 5-hour limit is low and resets
    /// soon, so the loop waits for that reset (OV170-167).
    AutoWaitReset {
        window: String,
        until_unix_seconds: u64,
    },
    /// The total score did not rise for the plateau count.
    Plateau,
    /// The same failing checks repeated the limit.
    RepeatedFailure { failing: Vec<String> },
    /// The next step cannot be undone and needs a person.
    IrreversibleStep { decision: String },
    /// A person stopped the loop.
    Cancelled,
    /// A worker receipt went missing; a person must confirm a safe reclaim.
    DispatchUncertain { iteration: u32 },
    /// A decision request got no valid answer in time and its no-reply path pauses the loop.
    DecisionUnanswered { decision: String },
}

/// One iteration's durable record.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Iteration {
    pub number: u32,
    /// Duplicate-call guard: a second continuation or receipt with this key is refused.
    pub dedupe_key: String,
    pub phase: Phase,
    pub worker: Provider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_digest: Option<String>,
    #[serde(default)]
    pub scores: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic: Option<Provider>,
    #[serde(default)]
    pub severe_critiques: u32,
    pub started_at: u64,
    /// Session id of the conductor that started the iteration, when the host reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductor_id: Option<String>,
    /// Session or subagent ids of the iteration's workers, when the host reported them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worker_ids: Vec<String>,
    /// Tasks of a parallel iteration; empty in single mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<LoopTask>,
    /// Session or subagent id of the critic, when the host reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critic_id: Option<String>,
    /// Recorded only for a same-provider critique; absent means cross-provider, the meaning of
    /// every record written before 0.17.0 (OV170-159).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub independence: Option<Independence>,
}

impl Iteration {
    /// How independent the recorded critique was; `None` before a critique.
    #[must_use]
    pub fn critique_independence(&self) -> Option<Independence> {
        self.critic
            .map(|_| self.independence.unwrap_or(Independence::CrossProvider))
    }
}

/// Loop lifecycle.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "status")]
pub enum LoopStatus {
    Running,
    Stopped(StopReason),
}

/// Whole loop state, bound to one validated input.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LoopRun {
    pub schema_version: u32,
    pub loop_id: String,
    pub input_digest: String,
    pub branch: String,
    pub started_at: u64,
    pub status: LoopStatus,
    pub iterations: Vec<Iteration>,
    /// Seconds spent paused at the usage floor; the time budget counts worked time only.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub paused_seconds: u64,
    /// When the loop stopped at the usage floor, while that pause lasts (OV170-008).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_pause: Option<UsagePause>,
    /// Copy of the input's mode (OV170-159); `single` is omitted so older records keep bytes.
    #[serde(default, skip_serializing_if = "LoopMode::is_single")]
    pub mode: LoopMode,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// A usage stop that may resume after the blocked limits reset: a floor (OV170-008) or an
/// `auto` reset wait (OV170-167).
#[derive(Debug, Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UsagePause {
    /// Absent in records written before 0.17.0, which mean `usage-floor`.
    #[serde(default, skip_serializing_if = "PauseReason::is_usage_floor")]
    pub reason: PauseReason,
    pub paused_at: u64,
    /// Latest reset time among the limits at or under the floor, when the monitor knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_not_before: Option<u64>,
    /// Hosts whose limit stopped the loop. Each needs its own fresh readings, weekly included,
    /// before the pause resumes; [`UNMEASURED_HOST`] marks a host-reported floor with no host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_hosts: Vec<String>,
    /// Floors in force when the loop paused; empty in older records, which used the loop
    /// budget's floor only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floors: Vec<LoopFloor>,
    /// The strictest floor met, for a `usage-floor` pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_floor: Option<BindingFloor>,
    /// The short limit an `auto-wait-reset` pause waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
}

impl UsagePause {
    /// The floors to check on resume; an older record falls back to the loop budget's floor.
    #[must_use]
    pub fn floors_or_budget(&self, input: &LoopInput) -> Vec<LoopFloor> {
        if self.floors.is_empty() {
            vec![LoopFloor::loop_budget(input.budget.usage_floor_percent)]
        } else {
            self.floors.clone()
        }
    }
}

/// Blocked host name for a floor the host reported without naming itself. Hive has no reading
/// for it, so the pause only notifies and never resumes on other hosts' readings.
pub const UNMEASURED_HOST: &str = "unmeasured";

/// One usage reading from Hive's usage monitor (never a provider API).
#[derive(Debug, Clone, PartialEq)]
pub struct UsageReading {
    pub host: String,
    /// `session`, `weekly` or another named window.
    pub window: String,
    pub remaining_percent: f64,
    pub measured_at: u64,
    pub resets_at: Option<u64>,
    /// Official provider recovery signal (Codex, OV170-170); `None` when the provider sends none.
    pub recovery_signal: Option<crate::usage_guard::RecoverySignal>,
}

/// Margin above the floor every limit needs before a usage-floor pause resumes, capped at 100
/// by [`resume_needed_percent`].
pub const USAGE_RESUME_MARGIN: f64 = 5.0;

/// Whether a usage-floor pause may resume now (OV170-008).
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "state")]
pub enum UsageResume {
    /// The loop is not paused at the usage floor; nothing resumes automatically.
    NotPaused,
    /// Wait until the blocked limits reset, then check again.
    Waiting {
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        resume_not_before: Option<u64>,
    },
    /// Every fresh limit, the weekly one included, is at or above min(floor + 5, 100); for a
    /// reset wait, the waited limit's reset is confirmed and `auto` allows work again.
    Ready,
    /// The pause never resumes automatically (deadline passed).
    Never { reason: String },
}

/// Hosts with a limit at or under `floor`, sorted and unique.
#[must_use]
pub fn usage_blocked_hosts(readings: &[UsageReading], floor: u8) -> Vec<String> {
    usage_blocked_hosts_by(readings, &[LoopFloor::loop_budget(floor)])
}

/// Hosts with a limit at or under its strictest floor, sorted and unique.
#[must_use]
pub fn usage_blocked_hosts_by(readings: &[UsageReading], floors: &[LoopFloor]) -> Vec<String> {
    floor_hits(readings, floors)
        .into_iter()
        .map(|(reading, _)| reading.host.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The pause's target: the latest reset among limits at or under `floor`. `None` when one of
/// those limits has no reported reset time (OV170-177): no target is invented for it.
#[must_use]
pub fn usage_resume_not_before(readings: &[UsageReading], floor: u8) -> Option<u64> {
    usage_resume_not_before_by(readings, &[LoopFloor::loop_budget(floor)])
}

/// [`usage_resume_not_before`] over each limit's strictest floor.
#[must_use]
pub fn usage_resume_not_before_by(readings: &[UsageReading], floors: &[LoopFloor]) -> Option<u64> {
    floor_hits(readings, floors)
        .into_iter()
        .map(|(reading, _)| reading.resets_at)
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()
}

/// Decide whether a usage pause resumes. `readings` are fresh monitor readings. A reset wait
/// (`auto-wait-reset`) needs the `auto` answer too, so it never resumes here; see
/// [`usage_resume_with`].
#[must_use]
pub fn usage_resume(
    run: &LoopRun,
    input: &LoopInput,
    readings: &[UsageReading],
    now: u64,
) -> UsageResume {
    usage_resume_with(run, input, readings, &AutoGate::NotEvaluated, now)
}

/// Decide whether a usage pause resumes, with the fresh `auto` answer for a reset wait.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn usage_resume_with(
    run: &LoopRun,
    input: &LoopInput,
    readings: &[UsageReading],
    gate: &AutoGate,
    now: u64,
) -> UsageResume {
    let Some(pause) = &run.usage_pause else {
        return UsageResume::NotPaused;
    };
    let reset_wait = match &run.status {
        LoopStatus::Stopped(StopReason::UsageFloor { .. }) => false,
        LoopStatus::Stopped(StopReason::AutoWaitReset { .. }) => true,
        _ => return UsageResume::NotPaused,
    };
    if input
        .budget
        .deadline_unix_seconds
        .is_some_and(|deadline| now >= deadline)
    {
        return UsageResume::Never {
            reason: "the loop's deadline passed".into(),
        };
    }
    if let Some(target) = pause.resume_not_before {
        if now < target {
            return UsageResume::Waiting {
                reason: if reset_wait {
                    "the 5-hour limit has not reached its reset time yet"
                } else {
                    "the blocked usage limits have not reset yet"
                }
                .into(),
                resume_not_before: Some(target),
            };
        }
    }
    let after = pause.resume_not_before.unwrap_or(pause.paused_at);
    let fresh: Vec<&UsageReading> = readings
        .iter()
        .filter(|reading| reading.measured_at >= after)
        .collect();
    let waiting = |reason: &str| UsageResume::Waiting {
        reason: reason.into(),
        resume_not_before: pause.resume_not_before,
    };
    if pause
        .blocked_hosts
        .iter()
        .any(|host| host == UNMEASURED_HOST)
    {
        return waiting(
            "the limit that stopped the loop has no Hive reading; usage recovered must be checked and resumed by hand",
        );
    }
    if fresh.is_empty() {
        return waiting("no usage reading measured after the reset yet");
    }
    if reset_wait {
        // OV170-167: the reset must show in a fresh reading of the waited limit. The official
        // recovery signal decides first; otherwise a new reset time after the target proves a
        // new window. A wrong reset time is reported, never assumed away.
        let window = pause.window.as_deref().unwrap_or("session");
        for host in &pause.blocked_hosts {
            let Some(reading) = fresh
                .iter()
                .find(|reading| &reading.host == host && reading.window == window)
            else {
                return waiting("the waited 5-hour limit has no reading after its reset time");
            };
            let confirmed = match reading.recovery_signal {
                Some(crate::usage_guard::RecoverySignal::Allowed) => true,
                Some(_) => false,
                None => reading.resets_at.is_some_and(|at| at > after),
            };
            if !confirmed {
                return waiting(
                    "a reading after the reset time does not confirm the reset; the reported reset time may have been wrong",
                );
            }
        }
    } else {
        for host in &pause.blocked_hosts {
            if !fresh
                .iter()
                .any(|reading| &reading.host == host && reading.window == "weekly")
            {
                return waiting("a blocked host has no weekly reading after the reset");
            }
        }
        if !fresh.iter().any(|reading| reading.window == "weekly") {
            return waiting("the weekly limit has no reading after the reset");
        }
    }
    // OV170-170: where the provider sends an official recovery signal, it decides recovery
    // first. A percentage above the floor does not resume a limit the provider still blocks
    // or reports as unknown.
    if fresh
        .iter()
        .any(|reading| reading.recovery_signal == Some(crate::usage_guard::RecoverySignal::Blocked))
    {
        return waiting("the provider still blocks ordinary usage");
    }
    if fresh
        .iter()
        .any(|reading| reading.recovery_signal == Some(crate::usage_guard::RecoverySignal::Unknown))
    {
        return waiting("the provider's recovery signal is unknown");
    }
    let floors = pause.floors_or_budget(input);
    let fresh_owned: Vec<UsageReading> = fresh.iter().map(|reading| (*reading).clone()).collect();
    if reset_wait {
        // A reset wait did not stop at a floor, so a limit only has to be above its floor.
        if !floor_hits(&fresh_owned, &floors).is_empty() {
            return waiting("a usage limit is at or under a loop floor");
        }
        return match gate {
            AutoGate::Clear => UsageResume::Ready,
            AutoGate::NotEvaluated => waiting("the auto state was not checked after the reset"),
            AutoGate::Unknown(reason) | AutoGate::Holding(reason) => waiting(reason),
        };
    }
    // OV170-167: needed = min(floor + 5, 100), compared "at or above".
    if fresh_owned.iter().any(|reading| {
        strictest_floor(&floors, &reading.window)
            .is_some_and(|floor| reading.remaining_percent < resume_needed_percent(floor.percent))
    }) {
        return waiting("a usage limit is below its floor plus 5 (at most 100) yet");
    }
    UsageResume::Ready
}

/// One state-changing event the host or a person reports.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "event")]
pub enum LoopEvent {
    /// The host's official continuation started an iteration.
    Continued {
        dedupe_key: String,
        worker: Provider,
        now: u64,
        /// Session id of the conductor, used to refuse self-review (OV170-159).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conductor_id: Option<String>,
    },
    /// Hive prepared the plan envelope for the current iteration.
    Planned { plan_digest: String },
    /// A parallel iteration's plan: its envelope and the tasks it runs (OV170-159).
    PlannedTasks {
        plan_digest: String,
        tasks: Vec<String>,
    },
    /// The worker's host returned a receipt for exactly this iteration.
    Receipt {
        dedupe_key: String,
        receipt_digest: String,
        changes_digest: String,
        /// Session or subagent id of the worker, used to refuse self-review (OV170-159).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_id: Option<String>,
    },
    /// One task of a parallel iteration returned its receipt (OV170-159).
    TaskReceipt {
        dedupe_key: String,
        task_id: String,
        receipt_digest: String,
        changes_digest: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_id: Option<String>,
    },
    /// One task of a parallel iteration ended without a receipt: cancelled, blocked or
    /// uncertain (OV170-159).
    TaskClosed {
        dedupe_key: String,
        task_id: String,
        state: TaskState,
    },
    /// The receipt did not arrive within its lease.
    ReceiptMissing { dedupe_key: String },
    /// Deterministic checks produced scores.
    Checked { scores: BTreeMap<String, f64> },
    /// An independent critic scored the result (decision 16): another provider when usable,
    /// otherwise a fresh same-provider context that is neither a worker nor the conductor.
    Critiqued {
        critic: Provider,
        score: f64,
        severe: u32,
        /// Session or subagent id of the critic. Required for a same-provider critique.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        critic_id: Option<String>,
    },
    /// A person stopped the loop.
    Cancel,
}

/// Branch the loop may commit to. Push, merge and release stay with a person.
#[must_use]
pub fn loop_branch(loop_id: &str) -> String {
    format!("loop/{loop_id}")
}

/// Whether the loop may commit to `branch`: only its own loop branch.
#[must_use]
pub fn commit_allowed(run: &LoopRun, branch: &str) -> bool {
    branch == run.branch && branch.starts_with("loop/")
}

/// Duplicate-call guard for one iteration.
#[must_use]
pub fn dedupe_key(loop_id: &str, input_digest: &str, number: u32) -> String {
    sha256_digest(format!("{loop_id}\0{input_digest}\0{number}").as_bytes())
}

impl LoopRun {
    /// Start a loop for a validated input.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid input or loop id.
    pub fn start(loop_id: &str, input: &LoopInput, now: u64) -> Result<Self, String> {
        input.validate()?;
        if !valid_slug(loop_id) {
            return Err("loop id must be a lowercase slug".into());
        }
        Ok(Self {
            schema_version: LOOP_SCHEMA_VERSION,
            loop_id: loop_id.to_owned(),
            input_digest: input.digest()?,
            branch: loop_branch(loop_id),
            started_at: now,
            status: LoopStatus::Running,
            iterations: Vec::new(),
            paused_seconds: 0,
            usage_pause: None,
            mode: input.mode,
        })
    }

    /// The dedupe key the next continuation must present.
    #[must_use]
    pub fn next_dedupe_key(&self) -> String {
        dedupe_key(&self.loop_id, &self.input_digest, self.next_number())
    }

    fn next_number(&self) -> u32 {
        u32::try_from(self.iterations.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1)
    }

    fn current(&mut self) -> Result<&mut Iteration, String> {
        self.iterations
            .last_mut()
            .ok_or_else(|| "no iteration has started".to_owned())
    }

    /// The in-flight parallel iteration that may still receive a receipt or close for
    /// `(dedupe_key, task_id)`; a second receipt for the same pair is refused.
    fn open_task(&mut self, dedupe_key: &str, task_id: &str) -> Result<&mut Iteration, String> {
        let current = self.current()?;
        if current.dedupe_key != dedupe_key {
            return Err("receipt belongs to another iteration".into());
        }
        if current.phase != Phase::Planned || current.tasks.is_empty() {
            return Err("duplicate or out-of-order task receipt".into());
        }
        match current.tasks.iter().find(|task| task.task_id == task_id) {
            None => Err("task is not part of this iteration".into()),
            Some(task) if task.state.terminal() => {
                Err("duplicate receipt for a task that already ended".into())
            }
            Some(_) => Ok(current),
        }
    }

    /// Apply one event. Out-of-order, duplicate and foreign events are refused unchanged.
    ///
    /// # Errors
    ///
    /// Returns why the event was refused; the state is not modified.
    #[allow(clippy::too_many_lines)]
    pub fn apply(&mut self, input: &LoopInput, event: &LoopEvent) -> Result<(), String> {
        if input.digest()? != self.input_digest {
            return Err("loop input changed after start".into());
        }
        // OV170-008: a person's stop during a usage-floor pause ends the pause for good, so the
        // loop never resumes after the reset.
        if matches!(event, LoopEvent::Cancel) && self.usage_pause.is_some() {
            self.usage_pause = None;
            self.status = LoopStatus::Stopped(StopReason::Cancelled);
            return Ok(());
        }
        if let LoopStatus::Stopped(reason) = &self.status {
            return Err(format!(
                "loop already stopped: {}",
                serde_json::to_string(reason).unwrap_or_default()
            ));
        }
        let mut next = self.clone();
        match event {
            LoopEvent::Continued {
                dedupe_key,
                worker,
                now,
                conductor_id,
            } => {
                check_identity(conductor_id.as_deref(), "conductor_id")?;
                if next
                    .iterations
                    .iter()
                    .any(|iteration| &iteration.dedupe_key == dedupe_key)
                {
                    return Err("duplicate continuation for an iteration that already ran".into());
                }
                if next
                    .iterations
                    .last()
                    .is_some_and(|last| !matches!(last.phase, Phase::Judged | Phase::Incomplete))
                {
                    return Err("the previous iteration has not been judged".into());
                }
                if dedupe_key != &next.next_dedupe_key() {
                    return Err("continuation key does not belong to the next iteration".into());
                }
                // OV170-042: no new iteration after the wall-clock budget.
                // OV170-008: worked time only; a usage-floor pause does not spend the budget.
                let elapsed = next.worked_seconds(*now);
                if elapsed >= input.budget.max_wall_seconds {
                    return Err(format!(
                        "time budget spent ({elapsed} of {} seconds); stop the loop with hive loop stop",
                        input.budget.max_wall_seconds
                    ));
                }
                let number = next.next_number();
                next.iterations.push(Iteration {
                    number,
                    dedupe_key: dedupe_key.clone(),
                    phase: Phase::Continued,
                    worker: *worker,
                    plan_digest: None,
                    receipt_digest: None,
                    changes_digest: None,
                    scores: BTreeMap::new(),
                    total: None,
                    critic: None,
                    severe_critiques: 0,
                    started_at: *now,
                    conductor_id: conductor_id.clone(),
                    worker_ids: Vec::new(),
                    tasks: Vec::new(),
                    critic_id: None,
                    independence: None,
                });
            }
            LoopEvent::Planned { plan_digest } => {
                if input.mode == LoopMode::Parallel {
                    return Err("a parallel loop plans its tasks with planned-tasks".into());
                }
                let current = next.current()?;
                if current.phase != Phase::Continued || !valid_digest(plan_digest) {
                    return Err("a plan envelope follows a continuation and needs a digest".into());
                }
                current.plan_digest = Some(plan_digest.clone());
                current.phase = Phase::Planned;
            }
            LoopEvent::PlannedTasks { plan_digest, tasks } => {
                if input.mode != LoopMode::Parallel {
                    return Err(
                        "planned-tasks belongs to a loop started with --mode parallel".into(),
                    );
                }
                let mut unique = BTreeSet::new();
                if tasks.is_empty()
                    || tasks.len() > MAX_PARALLEL_TASKS
                    || !tasks
                        .iter()
                        .all(|task| valid_slug(task) && unique.insert(task.as_str()))
                {
                    return Err(format!(
                        "a parallel iteration runs 1 to {MAX_PARALLEL_TASKS} distinct task ids (lowercase slugs)"
                    ));
                }
                let current = next.current()?;
                if current.phase != Phase::Continued || !valid_digest(plan_digest) {
                    return Err("a plan envelope follows a continuation and needs a digest".into());
                }
                current.plan_digest = Some(plan_digest.clone());
                current.tasks = tasks
                    .iter()
                    .map(|task_id| LoopTask {
                        task_id: task_id.clone(),
                        state: TaskState::Running,
                        worker_id: None,
                        receipt_digest: None,
                        changes_digest: None,
                    })
                    .collect();
                current.phase = Phase::Planned;
            }
            LoopEvent::TaskReceipt {
                dedupe_key,
                task_id,
                receipt_digest,
                changes_digest,
                worker_id,
            } => {
                check_identity(worker_id.as_deref(), "worker_id")?;
                if !valid_digest(receipt_digest) || !valid_digest(changes_digest) {
                    return Err("receipt needs receipt and changes digests".into());
                }
                let current = next.open_task(dedupe_key, task_id)?;
                let task = current
                    .tasks
                    .iter_mut()
                    .find(|task| &task.task_id == task_id)
                    .ok_or("task is not part of this iteration")?;
                task.state = TaskState::Done;
                task.worker_id.clone_from(worker_id);
                task.receipt_digest = Some(receipt_digest.clone());
                task.changes_digest = Some(changes_digest.clone());
                if let Some(worker_id) = worker_id {
                    if !current.worker_ids.contains(worker_id) {
                        current.worker_ids.push(worker_id.clone());
                    }
                }
                settle_tasks(current);
            }
            LoopEvent::TaskClosed {
                dedupe_key,
                task_id,
                state,
            } => {
                if matches!(state, TaskState::Running | TaskState::Done) {
                    return Err(
                        "task-closed reports cancelled, blocked or uncertain; a done task sends its receipt".into(),
                    );
                }
                let current = next.open_task(dedupe_key, task_id)?;
                if let Some(task) = current
                    .tasks
                    .iter_mut()
                    .find(|task| &task.task_id == task_id)
                {
                    task.state = *state;
                }
                settle_tasks(current);
            }
            LoopEvent::Receipt {
                dedupe_key,
                receipt_digest,
                changes_digest,
                worker_id,
            } => {
                if input.mode == LoopMode::Parallel {
                    return Err("a parallel iteration takes one task-receipt per task".into());
                }
                check_identity(worker_id.as_deref(), "worker_id")?;
                let current = next.current()?;
                if &current.dedupe_key != dedupe_key {
                    return Err("receipt belongs to another iteration".into());
                }
                if current.phase != Phase::Planned {
                    return Err("duplicate or out-of-order worker receipt".into());
                }
                if !valid_digest(receipt_digest) || !valid_digest(changes_digest) {
                    return Err("receipt needs receipt and changes digests".into());
                }
                current.receipt_digest = Some(receipt_digest.clone());
                current.changes_digest = Some(changes_digest.clone());
                current.worker_ids.extend(worker_id.clone());
                current.phase = Phase::Worked;
            }
            LoopEvent::ReceiptMissing { dedupe_key } => {
                if input.mode == LoopMode::Parallel {
                    return Err(
                        "a parallel task without its receipt is closed with task-closed uncertain"
                            .into(),
                    );
                }
                let current = next.current()?;
                if &current.dedupe_key != dedupe_key || current.phase != Phase::Planned {
                    return Err("only a planned iteration can lose its receipt".into());
                }
                current.phase = Phase::DispatchUncertain;
                let number = current.number;
                next.status =
                    LoopStatus::Stopped(StopReason::DispatchUncertain { iteration: number });
            }
            LoopEvent::Checked { scores } => {
                let deterministic: BTreeSet<&str> = input
                    .scorecard
                    .items
                    .iter()
                    .filter(|item| item.kind.deterministic())
                    .map(|item| item.id.as_str())
                    .collect();
                if scores.keys().any(|id| !deterministic.contains(id.as_str()))
                    || !scores.values().all(|score| valid_score(*score))
                {
                    return Err("checks may score only deterministic items with 0.00–1.00".into());
                }
                let current = next.current()?;
                if current.phase != Phase::Worked {
                    return Err("checks follow a worker receipt".into());
                }
                current.scores.extend(scores.clone());
                current.phase = Phase::Checked;
            }
            LoopEvent::Critiqued {
                critic,
                score,
                severe,
                critic_id,
            } => {
                check_identity(critic_id.as_deref(), "critic_id")?;
                let critique_ids: Vec<&str> = input
                    .scorecard
                    .items
                    .iter()
                    .filter(|item| !item.kind.deterministic())
                    .map(|item| item.id.as_str())
                    .collect();
                let current = next.current()?;
                if current.phase != Phase::Checked {
                    return Err("critique follows the checks".into());
                }
                // Decision 16 (OV170-159): another provider is preferred when usable, and a
                // same-provider critic in a fresh context is allowed. No critique is refused
                // because no other provider is available; only self-review is refused.
                let independence = critique_independence(current, *critic, critic_id.as_deref())?;
                if !valid_score(*score) {
                    return Err("critique score must be 0.00–1.00".into());
                }
                for id in critique_ids {
                    current.scores.insert(id.to_owned(), *score);
                }
                current.critic = Some(*critic);
                current.critic_id.clone_from(critic_id);
                current.independence = (independence == Independence::SameProviderFreshContext)
                    .then_some(independence);
                current.severe_critiques = *severe;
                current.phase = Phase::Critiqued;
            }
            LoopEvent::Cancel => {
                next.status = LoopStatus::Stopped(StopReason::Cancelled);
            }
        }
        *self = next;
        Ok(())
    }

    /// Judge the current iteration and decide whether to stop. `remaining_percent` is the
    /// host's remaining usage; `irreversible_next` names a decision point the next step needs.
    ///
    /// # Errors
    ///
    /// Returns an error unless the current iteration has been critiqued.
    pub fn judge(
        &mut self,
        input: &LoopInput,
        now: u64,
        remaining_percent: Option<u8>,
        irreversible_next: Option<&str>,
    ) -> Result<Option<StopReason>, String> {
        self.judge_with_floor(input, now, remaining_percent, irreversible_next, None)
    }

    /// [`Self::judge`] with a floor other than the loop budget's already met (OV170-167):
    /// `other_floor` is that floor and the remaining percent of the limit it met. The pause
    /// names the strictest floor met.
    ///
    /// # Errors
    ///
    /// Returns an error unless the current iteration has been critiqued.
    pub fn judge_with_floor(
        &mut self,
        input: &LoopInput,
        now: u64,
        remaining_percent: Option<u8>,
        irreversible_next: Option<&str>,
        other_floor: Option<(LoopFloor, u8)>,
    ) -> Result<Option<StopReason>, String> {
        let total = {
            let current = self.current()?;
            if current.phase != Phase::Critiqued {
                return Err("judge follows the critique".into());
            }
            input.total(&current.scores)
        };
        if let Some(current) = self.iterations.last_mut() {
            current.total = Some(total);
            current.phase = Phase::Judged;
        }
        let reason = stop_condition_with(
            self,
            input,
            now,
            remaining_percent,
            irreversible_next,
            other_floor,
        );
        if let Some(reason) = &reason {
            self.status = LoopStatus::Stopped(reason.clone());
            if matches!(reason, StopReason::UsageFloor { .. }) {
                let budget = input.budget.usage_floor_percent;
                let mut met = Vec::new();
                if remaining_percent.is_some_and(|remaining| remaining <= budget) {
                    met.push(LoopFloor::loop_budget(budget));
                }
                met.extend(other_floor.map(|(floor, _)| floor));
                self.usage_pause = Some(UsagePause {
                    paused_at: now,
                    binding_floor: binding_floor(&met),
                    ..UsagePause::default()
                });
            }
        }
        Ok(reason)
    }
}

/// The first stop condition that holds after a judged iteration, in priority order.
#[must_use]
pub fn stop_condition(
    run: &LoopRun,
    input: &LoopInput,
    now: u64,
    remaining_percent: Option<u8>,
    irreversible_next: Option<&str>,
) -> Option<StopReason> {
    stop_condition_with(run, input, now, remaining_percent, irreversible_next, None)
}

/// [`stop_condition`] with another floor already met (weekly floor or project threshold,
/// OV170-167); it stops the loop like the loop budget's floor.
#[must_use]
pub fn stop_condition_with(
    run: &LoopRun,
    input: &LoopInput,
    now: u64,
    remaining_percent: Option<u8>,
    irreversible_next: Option<&str>,
    other_floor: Option<(LoopFloor, u8)>,
) -> Option<StopReason> {
    let judged: Vec<&Iteration> = run
        .iterations
        .iter()
        .filter(|iteration| iteration.phase == Phase::Judged)
        .collect();
    let last = judged.last()?;
    let budget = &input.budget;
    if input.failing(&last.scores).is_empty() && last.severe_critiques == 0 {
        return Some(StopReason::Passed);
    }
    if let Some(decision) = irreversible_next {
        if input
            .decision_points
            .iter()
            .any(|point| point.id == decision && point.irreversible)
        {
            return Some(StopReason::IrreversibleStep {
                decision: decision.to_owned(),
            });
        }
    }
    if let Some(remaining) = remaining_percent {
        if remaining <= budget.usage_floor_percent {
            return Some(StopReason::UsageFloor {
                remaining_percent: remaining,
            });
        }
    }
    if let Some((_, remaining)) = other_floor {
        return Some(StopReason::UsageFloor {
            remaining_percent: remaining,
        });
    }
    if run.worked_seconds(now) >= budget.max_wall_seconds {
        return Some(StopReason::TimeBudget);
    }
    if judged.len() >= budget.max_iterations as usize {
        return Some(StopReason::IterationBudget);
    }
    let failing = input.failing(&last.scores);
    let limit = budget.repeated_failure_limit as usize;
    if judged.len() >= limit
        && judged[judged.len() - limit..]
            .iter()
            .all(|iteration| input.failing(&iteration.scores) == failing)
    {
        return Some(StopReason::RepeatedFailure { failing });
    }
    let plateau = budget.plateau_iterations as usize;
    if judged.len() > plateau {
        let best_before = judged[..judged.len() - plateau]
            .iter()
            .filter_map(|iteration| iteration.total)
            .fold(f64::MIN, f64::max);
        if judged[judged.len() - plateau..]
            .iter()
            .all(|iteration| iteration.total.unwrap_or(0.0) <= best_before)
        {
            return Some(StopReason::Plateau);
        }
    }
    None
}

/// Receipt kind a worker host returns for one iteration.
pub const WORKER_RECEIPT: &str = "autonomous-loop-worker";
/// Receipt kind a host returns after cancelling in-flight work.
pub const CANCEL_RECEIPT: &str = "autonomous-loop-cancel";

impl Provider {
    /// Host name as written in receipts.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

impl LoopRun {
    /// The in-flight single-mode iteration's key and worker host, which alone may receive a
    /// receipt. A parallel iteration uses [`Self::open_receipts`].
    #[must_use]
    pub fn open_receipt(&self) -> Option<(&str, &'static str)> {
        if self.mode == LoopMode::Parallel {
            return None;
        }
        self.iterations
            .last()
            .filter(|iteration| matches!(iteration.phase, Phase::Continued | Phase::Planned))
            .map(|iteration| (iteration.dedupe_key.as_str(), iteration.worker.as_str()))
    }

    /// Every receipt Hive still waits for: the single-mode iteration, or each running task of a
    /// parallel iteration as `(dedupe key, task id)` (OV170-159).
    #[must_use]
    pub fn open_receipts(&self) -> Vec<crate::host_receipt::OpenReceipt<'_>> {
        if let Some((dedupe_key, host)) = self.open_receipt() {
            return vec![crate::host_receipt::OpenReceipt {
                dedupe_key,
                task_id: None,
                host,
            }];
        }
        self.iterations
            .last()
            .filter(|iteration| iteration.phase == Phase::Planned)
            .map_or_default(|iteration| {
                iteration
                    .tasks
                    .iter()
                    .filter(|task| task.state == TaskState::Running)
                    .map(|task| crate::host_receipt::OpenReceipt {
                        dedupe_key: iteration.dedupe_key.as_str(),
                        task_id: Some(task.task_id.as_str()),
                        host: iteration.worker.as_str(),
                    })
                    .collect()
            })
    }

    /// The fingerprint a host writes into a receipt of `kind` for the in-flight iteration.
    #[must_use]
    pub fn receipt_fingerprint(&self, kind: &str) -> Option<String> {
        self.open_receipt().map(|(key, host)| {
            crate::host_receipt::fingerprint(
                kind,
                &self.loop_id,
                &self.input_digest,
                key,
                host,
                None,
            )
        })
    }

    /// Fingerprint per running task of the in-flight parallel iteration, as
    /// `(task id, fingerprint)` (OV170-159).
    #[must_use]
    pub fn task_receipt_fingerprints(&self, kind: &str) -> Vec<(String, String)> {
        self.open_receipts()
            .into_iter()
            .filter_map(|open| {
                open.task_id.map(|task_id| {
                    (
                        task_id.to_owned(),
                        crate::host_receipt::fingerprint(
                            kind,
                            &self.loop_id,
                            &self.input_digest,
                            open.dedupe_key,
                            open.host,
                            Some(task_id),
                        ),
                    )
                })
            })
            .collect()
    }

    /// Check a host receipt of `kind` against this run's records (OV170-042).
    ///
    /// # Errors
    ///
    /// Returns why the receipt was refused.
    pub fn validate_receipt(
        &self,
        kind: &str,
        bytes: &[u8],
    ) -> Result<crate::host_receipt::HostReceipt, String> {
        let open = self.open_receipts();
        crate::host_receipt::validate(
            bytes,
            &crate::host_receipt::Expected {
                kind,
                scope_id: &self.loop_id,
                record_digest: &self.input_digest,
                open: &open,
            },
        )
    }

    /// Stop a parallel iteration's running tasks before a cancel (OV170-159): a task with a
    /// validated cancel receipt becomes `cancelled`, every other running task `uncertain`.
    /// Returns the honest proof label, or `None` when no parallel task was running.
    pub fn cancel_running_tasks(&mut self, cancelled: &BTreeSet<String>) -> Option<CancelProof> {
        let iteration = self
            .iterations
            .last_mut()
            .filter(|iteration| iteration.phase == Phase::Planned)?;
        let mut proven = true;
        let mut any = false;
        for task in &mut iteration.tasks {
            if task.state != TaskState::Running {
                continue;
            }
            any = true;
            if cancelled.contains(&task.task_id) {
                task.state = TaskState::Cancelled;
            } else {
                task.state = TaskState::Uncertain;
                proven = false;
            }
        }
        if !any {
            return None;
        }
        settle_tasks(iteration);
        Some(if proven {
            CancelProof::Receipt
        } else {
            CancelProof::Unproven
        })
    }

    /// Pause a running loop because a decision request got no answer in time (OV170-005).
    /// Returns whether the status changed; a stopped loop stays as it is.
    pub fn pause_for_decision(&mut self, decision: &str) -> bool {
        if !matches!(self.status, LoopStatus::Running) {
            return false;
        }
        self.status = LoopStatus::Stopped(StopReason::DecisionUnanswered {
            decision: decision.to_owned(),
        });
        true
    }

    /// Run a loop again that [`Self::pause_for_decision`] stopped for `decision`, after a person
    /// answered it in the AI agent session (OV170-075). Returns whether the status changed; a
    /// loop stopped for any other reason, or for another decision, stays as it is.
    pub fn resume_after_decision(&mut self, decision: &str) -> bool {
        if !matches!(
            &self.status,
            LoopStatus::Stopped(StopReason::DecisionUnanswered { decision: paused })
                if paused == decision
        ) {
            return false;
        }
        self.status = LoopStatus::Running;
        true
    }

    /// Worked seconds and whether the time budget is spent. Usage-floor pauses do not count.
    #[must_use]
    pub fn time_budget(&self, input: &LoopInput, now: u64) -> (u64, bool) {
        let elapsed = self.worked_seconds(now);
        (elapsed, elapsed >= input.budget.max_wall_seconds)
    }

    /// Seconds since start minus the time paused at the usage floor (OV170-008).
    #[must_use]
    pub fn worked_seconds(&self, now: u64) -> u64 {
        let paused_now = self
            .usage_pause
            .as_ref()
            .map_or(0, |pause| now.saturating_sub(pause.paused_at));
        now.saturating_sub(self.started_at)
            .saturating_sub(self.paused_seconds)
            .saturating_sub(paused_now)
    }

    /// Resume a usage-floor pause once [`usage_resume`] says ready (OV170-008). A loop stopped
    /// for any other reason, a person's stop included, never resumes here.
    ///
    /// # Errors
    ///
    /// Returns the reason when the pause is not ready.
    pub fn resume_after_usage_reset(
        &mut self,
        input: &LoopInput,
        readings: &[UsageReading],
        now: u64,
    ) -> Result<(), String> {
        self.resume_after_usage_reset_with(input, readings, &AutoGate::NotEvaluated, now)
    }

    /// [`Self::resume_after_usage_reset`] with the fresh `auto` answer a reset wait needs.
    ///
    /// # Errors
    ///
    /// Returns the reason when the pause is not ready.
    pub fn resume_after_usage_reset_with(
        &mut self,
        input: &LoopInput,
        readings: &[UsageReading],
        gate: &AutoGate,
        now: u64,
    ) -> Result<(), String> {
        match usage_resume_with(self, input, readings, gate, now) {
            UsageResume::Ready => {}
            UsageResume::NotPaused => {
                return Err("only a loop paused at the usage floor resumes this way".into())
            }
            UsageResume::Waiting { reason, .. } | UsageResume::Never { reason } => {
                return Err(reason)
            }
        }
        if let Some(pause) = self.usage_pause.take() {
            self.paused_seconds = self
                .paused_seconds
                .saturating_add(now.saturating_sub(pause.paused_at));
        }
        self.status = LoopStatus::Running;
        Ok(())
    }

    /// Pause at an iteration start because `auto` answered `wait-reset` (OV170-167). The loop
    /// waits for `window` of `host` to reset at `until`, then [`usage_resume_with`] decides.
    ///
    /// # Errors
    ///
    /// Returns why the loop does not wait, unchanged: it is not running, an iteration is still
    /// in flight (decide after it ends), the reset time has passed, or the deadline comes first.
    pub fn pause_for_reset(
        &mut self,
        input: &LoopInput,
        reset: ResetWait<'_>,
        now: u64,
    ) -> Result<(), String> {
        if input.digest()? != self.input_digest {
            return Err("loop input changed after start".into());
        }
        if !matches!(self.status, LoopStatus::Running) {
            return Err("only a running loop waits for a reset".into());
        }
        if self
            .iterations
            .last()
            .is_some_and(|iteration| !matches!(iteration.phase, Phase::Judged | Phase::Incomplete))
        {
            return Err("an iteration is still running; decide after it ends".into());
        }
        if reset.until <= now {
            return Err("the reset time has already passed".into());
        }
        if input
            .budget
            .deadline_unix_seconds
            .is_some_and(|deadline| deadline <= reset.until)
        {
            return Err(
                "the loop's deadline comes before the reset, so the loop does not wait".into(),
            );
        }
        self.status = LoopStatus::Stopped(StopReason::AutoWaitReset {
            window: reset.window.to_owned(),
            until_unix_seconds: reset.until,
        });
        self.usage_pause = Some(UsagePause {
            reason: PauseReason::AutoWaitReset,
            paused_at: now,
            resume_not_before: Some(reset.until),
            blocked_hosts: vec![reset.host.to_owned()],
            floors: reset.floors,
            binding_floor: None,
            window: Some(reset.window.to_owned()),
        });
        Ok(())
    }
}

/// What a reset wait waits for (OV170-167).
#[derive(Debug, Clone)]
pub struct ResetWait<'a> {
    /// The host whose short limit is low.
    pub host: &'a str,
    /// The short limit (`session`).
    pub window: &'a str,
    /// Its reset time.
    pub until: u64,
    /// The loop's floors, checked again on resume.
    pub floors: Vec<LoopFloor>,
}

/// What a restarted host may do with one interrupted loop.
#[derive(Debug, Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "action")]
pub enum RecoveryAction {
    /// Nothing is in flight; the next continuation may start with this key.
    ContinueWith { dedupe_key: String },
    /// A receipt found on disk completes the interrupted iteration; apply it, do not rerun.
    AdoptReceipt { iteration: u32 },
    /// The iteration is still waiting for its receipt within the lease.
    WaitForReceipt { iteration: u32 },
    /// The receipt is missing after the lease; a person must confirm a safe reclaim.
    NeedsReclaimConfirmation { iteration: u32 },
    /// The loop already stopped; only the loop report remains.
    Stopped,
    /// A parallel iteration has uncertain tasks (OV170-159): nothing reruns automatically.
    /// Reconcile only the uncertain tasks; adopt the receipts found for the others. After an
    /// incomplete iteration the next continuation may start with `next_dedupe_key`.
    ReconcileTasks {
        iteration: u32,
        uncertain: Vec<String>,
        adopt: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_dedupe_key: Option<String>,
    },
    /// Receipts found on disk complete these parallel tasks; apply them, do not rerun.
    AdoptTaskReceipts { iteration: u32, tasks: Vec<String> },
}

/// One receipt identity on disk: the iteration dedupe key and, in a parallel iteration, the
/// task id (OV170-159).
pub type ReceiptKey = (String, Option<String>);

/// Reconcile a loop after an interruption with the receipts present on disk. Finished
/// iterations are never rerun, and nothing reruns automatically without a reclaim proof.
#[must_use]
pub fn recover(
    run: &LoopRun,
    receipts_on_disk: &BTreeSet<ReceiptKey>,
    now: u64,
    lease_seconds: u64,
) -> RecoveryAction {
    if matches!(run.status, LoopStatus::Stopped(_)) {
        return RecoveryAction::Stopped;
    }
    let Some(last) = run.iterations.last() else {
        return RecoveryAction::ContinueWith {
            dedupe_key: run.next_dedupe_key(),
        };
    };
    if !last.tasks.is_empty() && matches!(last.phase, Phase::Planned | Phase::Incomplete) {
        return recover_tasks(run, last, receipts_on_disk, now, lease_seconds);
    }
    match last.phase {
        Phase::Judged | Phase::Incomplete => RecoveryAction::ContinueWith {
            dedupe_key: run.next_dedupe_key(),
        },
        Phase::Continued | Phase::Planned
            if receipts_on_disk.contains(&(last.dedupe_key.clone(), None)) =>
        {
            RecoveryAction::AdoptReceipt {
                iteration: last.number,
            }
        }
        Phase::Continued | Phase::Planned
            if now.saturating_sub(last.started_at) < lease_seconds =>
        {
            RecoveryAction::WaitForReceipt {
                iteration: last.number,
            }
        }
        Phase::Continued | Phase::Planned | Phase::DispatchUncertain => {
            RecoveryAction::NeedsReclaimConfirmation {
                iteration: last.number,
            }
        }
        // Checks and critique are recomputed by the host from the recorded receipt.
        Phase::Worked | Phase::Checked | Phase::Critiqued => RecoveryAction::AdoptReceipt {
            iteration: last.number,
        },
    }
}

/// Reconcile a parallel iteration pair by pair: each task is finished, missing or uncertain.
/// One uncertain task means no automatic rerun for any of them (OV170-159).
fn recover_tasks(
    run: &LoopRun,
    last: &Iteration,
    receipts_on_disk: &BTreeSet<ReceiptKey>,
    now: u64,
    lease_seconds: u64,
) -> RecoveryAction {
    let lease_over = now.saturating_sub(last.started_at) >= lease_seconds;
    let mut uncertain = Vec::new();
    let mut adopt = Vec::new();
    for task in &last.tasks {
        match task.state {
            TaskState::Running
                if receipts_on_disk
                    .contains(&(last.dedupe_key.clone(), Some(task.task_id.clone()))) =>
            {
                adopt.push(task.task_id.clone());
            }
            TaskState::Running if lease_over => uncertain.push(task.task_id.clone()),
            TaskState::Uncertain => uncertain.push(task.task_id.clone()),
            _ => {}
        }
    }
    if !uncertain.is_empty() {
        return RecoveryAction::ReconcileTasks {
            iteration: last.number,
            uncertain,
            adopt,
            next_dedupe_key: (last.phase == Phase::Incomplete).then(|| run.next_dedupe_key()),
        };
    }
    if !adopt.is_empty() {
        return RecoveryAction::AdoptTaskReceipts {
            iteration: last.number,
            tasks: adopt,
        };
    }
    RecoveryAction::WaitForReceipt {
        iteration: last.number,
    }
}

/// How the host cancelled in-flight work after a stop.
#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CancelProof {
    /// The host returned an official cancel receipt.
    Receipt,
    /// The host has no official cancel; the in-flight work is not proven stopped.
    Unproven,
    /// Nothing was in flight.
    NothingInFlight,
}

/// Cancellation outcome for a stopped loop: no new envelope, and an honest proof label.
#[must_use]
pub fn cancel_proof(run: &LoopRun, host_cancel_receipt: bool) -> CancelProof {
    let in_flight = run.iterations.last().is_some_and(|iteration| {
        matches!(iteration.phase, Phase::Continued | Phase::Planned)
            && (iteration.tasks.is_empty()
                || iteration
                    .tasks
                    .iter()
                    .any(|task| task.state == TaskState::Running))
    });
    match (in_flight, host_cancel_receipt) {
        (false, _) => CancelProof::NothingInFlight,
        (true, true) => CancelProof::Receipt,
        (true, false) => CancelProof::Unproven,
    }
}

/// Loop report in Markdown: outcome, score trend, waiting decisions, changes and usage.
#[must_use]
pub fn morning_report(
    run: &LoopRun,
    input: &LoopInput,
    korean: bool,
    remaining_percent: Option<u8>,
) -> String {
    let status = match &run.status {
        LoopStatus::Running => "running".to_owned(),
        LoopStatus::Stopped(reason) => serde_json::to_value(reason)
            .ok()
            .and_then(|value| {
                value
                    .get("reason")
                    .and_then(|reason| reason.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "stopped".to_owned()),
    };
    let mut lines = Vec::new();
    let heading = if korean {
        "루프 결과 보고서"
    } else {
        "Loop report"
    };
    lines.push(format!("# {heading}: {}", input.goal.title));
    lines.push(String::new());
    let labels = if korean {
        [
            "상태",
            "반복",
            "점수 추이",
            "대기 결정",
            "변경",
            "남은 사용량",
        ]
    } else {
        [
            "Status",
            "Iterations",
            "Score trend",
            "Waiting decisions",
            "Changes",
            "Remaining usage",
        ]
    };
    lines.push(format!("- {}: `{status}`", labels[0]));
    lines.push(format!(
        "- {}: {}/{}",
        labels[1],
        run.iterations.len(),
        input.budget.max_iterations
    ));
    let trend: Vec<String> = run
        .iterations
        .iter()
        .filter_map(|iteration| iteration.total.map(|total| format!("{total:.2}")))
        .collect();
    lines.push(format!(
        "- {}: {}",
        labels[2],
        if trend.is_empty() {
            "-".to_owned()
        } else {
            trend.join(" → ")
        }
    ));
    let waiting: Vec<&str> = match &run.status {
        LoopStatus::Stopped(
            StopReason::IrreversibleStep { decision } | StopReason::DecisionUnanswered { decision },
        ) => vec![decision.as_str()],
        LoopStatus::Stopped(StopReason::DispatchUncertain { .. }) => vec!["reclaim-confirmation"],
        _ => Vec::new(),
    };
    lines.push(format!(
        "- {}: {}",
        labels[3],
        if waiting.is_empty() {
            "-".to_owned()
        } else {
            waiting.join(", ")
        }
    ));
    let changes = run
        .iterations
        .iter()
        .filter(|iteration| iteration.changes_digest.is_some())
        .count();
    lines.push(format!(
        "- {}: {changes} ({} `{}`)",
        labels[4],
        if korean { "브랜치" } else { "branch" },
        run.branch
    ));
    lines.push(format!(
        "- {}: {}",
        labels[5],
        remaining_percent.map_or_else(|| "-".to_owned(), |value| format!("{value}%"))
    ));
    lines.extend(critique_and_mode_lines(run, korean));
    lines.join("\n") + "\n"
}

/// Report lines added by OV170-159: which kind of critic judged each iteration, and the parallel
/// mode. Shown only when present, so earlier single-mode reports keep their lines.
fn critique_and_mode_lines(run: &LoopRun, korean: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let independence: Vec<&str> = run
        .iterations
        .iter()
        .filter_map(Iteration::critique_independence)
        .map(Independence::as_str)
        .collect();
    if !independence.is_empty() {
        lines.push(format!(
            "- {}: {}",
            if korean {
                "비평 독립성"
            } else {
                "Critique independence"
            },
            independence.join(" → ")
        ));
    }
    if run.mode == LoopMode::Parallel {
        let incomplete = run
            .iterations
            .iter()
            .filter(|iteration| iteration.phase == Phase::Incomplete)
            .count();
        lines.push(format!(
            "- {}: parallel ({} {incomplete})",
            if korean { "방식" } else { "Mode" },
            if korean {
                "불완전 반복"
            } else {
                "incomplete iterations"
            }
        ));
    }
    lines
}

#[cfg(test)]
mod critic_parallel_tests;
#[cfg(test)]
#[path = "autonomous_loop/usage_wait_tests.rs"]
mod usage_wait_tests;

#[cfg(test)]
mod terms_tests {
    use super::Provider;

    #[test]
    fn loop_provider_refuses_gemini_and_antigravity() {
        for name in ["gemini", "antigravity"] {
            assert!(serde_json::from_str::<Provider>(&format!("\"{name}\"")).is_err());
        }
        assert_eq!(
            serde_json::from_str::<Provider>("\"codex\"").unwrap(),
            Provider::Codex
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(seed: &str) -> String {
        sha256_digest(seed.as_bytes())
    }

    fn input() -> LoopInput {
        LoopInput {
            schema_version: 1,
            goal: LoopGoal {
                goal_id: "static-site".into(),
                title: "One static website".into(),
                document_digest: digest("goal"),
                acceptance: vec!["builds".into(), "passes accessibility".into()],
            },
            scorecard: Scorecard {
                items: vec![
                    ScoreItem {
                        id: "build".into(),
                        kind: ScoreKind::Build,
                        weight: 0.4,
                        pass_threshold: 1.0,
                    },
                    ScoreItem {
                        id: "a11y".into(),
                        kind: ScoreKind::Accessibility,
                        weight: 0.3,
                        pass_threshold: 0.9,
                    },
                    ScoreItem {
                        id: "review".into(),
                        kind: ScoreKind::Critique,
                        weight: 0.3,
                        pass_threshold: 0.8,
                    },
                ],
            },
            budget: LoopBudget {
                max_iterations: 10,
                max_wall_seconds: 8 * 60 * 60,
                usage_floor_percent: 15,
                plateau_iterations: 3,
                repeated_failure_limit: 3,
                deadline_unix_seconds: None,
            },
            decision_points: vec![DecisionPoint {
                id: "publish".into(),
                question: "Publish the site?".into(),
                irreversible: true,
                options: Vec::new(),
            }],
            decision_channel: None,
            mode: LoopMode::Single,
        }
    }

    fn iterate(
        run: &mut LoopRun,
        input: &LoopInput,
        now: u64,
        scores: (f64, f64, f64),
        severe: u32,
    ) -> Option<StopReason> {
        iterate_judged_at(run, input, now, now, scores, severe)
    }

    fn iterate_judged_at(
        run: &mut LoopRun,
        input: &LoopInput,
        now: u64,
        judged_at: u64,
        scores: (f64, f64, f64),
        severe: u32,
    ) -> Option<StopReason> {
        let key = run.next_dedupe_key();
        run.apply(
            input,
            &LoopEvent::Continued {
                dedupe_key: key.clone(),
                worker: Provider::Codex,
                now,
                conductor_id: None,
            },
        )
        .unwrap();
        run.apply(
            input,
            &LoopEvent::Planned {
                plan_digest: digest(&format!("plan{now}")),
            },
        )
        .unwrap();
        run.apply(
            input,
            &LoopEvent::Receipt {
                dedupe_key: key,
                receipt_digest: digest(&format!("r{now}")),
                changes_digest: digest(&format!("c{now}")),
                worker_id: None,
            },
        )
        .unwrap();
        let checks = BTreeMap::from([
            ("build".to_owned(), scores.0),
            ("a11y".to_owned(), scores.1),
        ]);
        run.apply(input, &LoopEvent::Checked { scores: checks })
            .unwrap();
        run.apply(
            input,
            &LoopEvent::Critiqued {
                critic: Provider::Claude,
                score: scores.2,
                severe,
                critic_id: None,
            },
        )
        .unwrap();
        run.judge(input, judged_at, Some(80), None).unwrap()
    }

    #[test]
    fn invalid_scorecards_and_budgets_are_refused() {
        assert!(input().validate().is_ok());
        let mut bad = input();
        bad.scorecard.items[0].weight = 0.5;
        assert!(bad.validate().unwrap_err().contains("sum to 1.00"));
        let mut bad = input();
        bad.scorecard.items[1].pass_threshold = 0.955;
        assert!(bad.validate().unwrap_err().contains("two decimals"));
        let mut bad = input();
        bad.scorecard.items[1].id = "build".into();
        assert!(bad.validate().unwrap_err().contains("duplicated"));
        let mut bad = input();
        bad.scorecard.items = vec![ScoreItem {
            id: "review".into(),
            kind: ScoreKind::Critique,
            weight: 1.0,
            pass_threshold: 0.5,
        }];
        assert!(bad.validate().unwrap_err().contains("deterministic"));
        let mut bad = input();
        bad.budget.max_iterations = 0;
        assert!(bad.validate().is_err());
        let mut bad = input();
        bad.budget.max_wall_seconds = 10;
        assert!(bad.validate().is_err());
        let mut bad = input();
        bad.budget.usage_floor_percent = 100;
        assert!(bad.validate().is_err());
        let mut bad = input();
        bad.goal.document_digest = "not-a-digest".into();
        assert!(bad.validate().is_err());
        let mut bad = input();
        bad.scorecard.items[0].weight = f64::NAN;
        assert!(bad.validate().is_err());
        assert!(serde_json::from_str::<LoopBudget>(r#"{"max_iterations":1,"max_wall_seconds":60,"usage_floor_percent":0,"plateau_iterations":1,"repeated_failure_limit":1,"extra":1}"#).is_err());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn three_iterations_advance_and_duplicates_are_refused() {
        let input = input();
        let mut run = LoopRun::start("site-1", &input, 1000).unwrap();
        assert_eq!(run.branch, "loop/site-1");
        assert!(commit_allowed(&run, "loop/site-1"));
        assert!(!commit_allowed(&run, "develop"));
        assert_eq!(iterate(&mut run, &input, 1100, (1.0, 0.5, 0.5), 1), None);
        let first_key = run.iterations[0].dedupe_key.clone();
        let duplicate = run.apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: first_key.clone(),
                worker: Provider::Codex,
                now: 1150,
                conductor_id: None,
            },
        );
        assert!(duplicate.unwrap_err().contains("duplicate continuation"));
        assert_eq!(iterate(&mut run, &input, 1200, (1.0, 0.7, 0.6), 0), None);
        // A restart after judged iterations continues with a new key; finished ones never rerun.
        let finished: BTreeSet<ReceiptKey> = run
            .iterations
            .iter()
            .map(|iteration| (iteration.dedupe_key.clone(), None))
            .collect();
        match recover(&run, &finished, 99_999, 900) {
            RecoveryAction::ContinueWith { dedupe_key } => {
                assert!(!finished.contains(&(dedupe_key, None)));
            }
            other => panic!("unexpected recovery {other:?}"),
        }
        let key = run.next_dedupe_key();
        run.apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: key.clone(),
                worker: Provider::Codex,
                now: 1300,
                conductor_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Planned {
                plan_digest: digest("p3"),
            },
        )
        .unwrap();
        let receipt = LoopEvent::Receipt {
            dedupe_key: key.clone(),
            receipt_digest: digest("r3"),
            changes_digest: digest("c3"),
            worker_id: None,
        };
        run.apply(&input, &receipt).unwrap();
        assert!(run
            .apply(&input, &receipt)
            .unwrap_err()
            .contains("duplicate"));
        let foreign = LoopEvent::Receipt {
            dedupe_key: first_key,
            receipt_digest: digest("x"),
            changes_digest: digest("y"),
            worker_id: None,
        };
        assert!(run.apply(&input, &foreign).is_err());
        run.apply(
            &input,
            &LoopEvent::Checked {
                scores: BTreeMap::from([("build".into(), 1.0), ("a11y".into(), 0.95)]),
            },
        )
        .unwrap();
        assert!(run
            .apply(
                &input,
                &LoopEvent::Critiqued {
                    critic: Provider::Codex,
                    score: 0.9,
                    severe: 0,
                    critic_id: None,
                }
            )
            .unwrap_err()
            .contains("independence is uncertain"));
        run.apply(
            &input,
            &LoopEvent::Critiqued {
                critic: Provider::Claude,
                score: 0.9,
                severe: 0,
                critic_id: None,
            },
        )
        .unwrap();
        assert_eq!(
            run.judge(&input, 1400, Some(80), None).unwrap(),
            Some(StopReason::Passed)
        );
        assert_eq!(run.iterations.len(), 3);
        assert_eq!(run.iterations[2].total, Some(0.96));
        let report = morning_report(&run, &input, false, Some(80));
        assert!(report.contains("`passed`"));
        assert!(report.contains("0.70 → 0.79 → 0.96"));
        assert!(run
            .apply(&input, &LoopEvent::Cancel)
            .unwrap_err()
            .contains("already stopped"));
    }

    #[test]
    fn lost_receipt_is_dispatch_uncertain_and_never_redispatched() {
        let input = input();
        let mut run = LoopRun::start("site-2", &input, 1000).unwrap();
        let key = run.next_dedupe_key();
        run.apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: key.clone(),
                worker: Provider::Codex,
                now: 1000,
                conductor_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Planned {
                plan_digest: digest("p"),
            },
        )
        .unwrap();
        assert_eq!(
            recover(&run, &BTreeSet::new(), 1100, 900),
            RecoveryAction::WaitForReceipt { iteration: 1 }
        );
        assert_eq!(
            recover(&run, &BTreeSet::new(), 3000, 900),
            RecoveryAction::NeedsReclaimConfirmation { iteration: 1 }
        );
        assert_eq!(
            recover(&run, &BTreeSet::from([(key.clone(), None)]), 3000, 900),
            RecoveryAction::AdoptReceipt { iteration: 1 }
        );
        run.apply(
            &input,
            &LoopEvent::ReceiptMissing {
                dedupe_key: key.clone(),
            },
        )
        .unwrap();
        assert_eq!(
            run.status,
            LoopStatus::Stopped(StopReason::DispatchUncertain { iteration: 1 })
        );
        assert!(run
            .apply(
                &input,
                &LoopEvent::Continued {
                    dedupe_key: run.next_dedupe_key(),
                    worker: Provider::Codex,
                    now: 3100,
                    conductor_id: None,
                }
            )
            .is_err());
        assert_eq!(
            recover(&run, &BTreeSet::new(), 3100, 900),
            RecoveryAction::Stopped
        );
        assert!(morning_report(&run, &input, true, None).contains("reclaim-confirmation"));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn six_stop_conditions_each_stop_the_loop() {
        let input = input();
        // 1. Passed.
        let mut run = LoopRun::start("a", &input, 0).unwrap();
        assert_eq!(
            iterate(&mut run, &input, 10, (1.0, 1.0, 1.0), 0),
            Some(StopReason::Passed)
        );
        // 2. Iteration budget.
        let mut small = input.clone();
        small.budget.max_iterations = 2;
        small.budget.plateau_iterations = 5;
        small.budget.repeated_failure_limit = 5;
        let mut run = LoopRun::start("b", &small, 0).unwrap();
        assert_eq!(iterate(&mut run, &small, 10, (0.5, 0.5, 0.5), 0), None);
        assert_eq!(
            iterate(&mut run, &small, 20, (0.6, 0.6, 0.6), 0),
            Some(StopReason::IterationBudget)
        );
        // 3. Time budget.
        let mut run = LoopRun::start("c", &input, 0).unwrap();
        assert_eq!(
            iterate_judged_at(&mut run, &input, 60, 9 * 60 * 60, (0.5, 0.5, 0.5), 0),
            Some(StopReason::TimeBudget)
        );
        // OV170-042: a continuation after the wall-clock budget is refused unchanged.
        let mut late = LoopRun::start("c2", &input, 0).unwrap();
        let key = late.next_dedupe_key();
        let refused = late
            .apply(
                &input,
                &LoopEvent::Continued {
                    dedupe_key: key,
                    worker: Provider::Codex,
                    now: 9 * 60 * 60,
                    conductor_id: None,
                },
            )
            .unwrap_err();
        assert!(refused.contains("time budget spent"), "{refused}");
        assert_eq!(late.iterations.len(), 0);
        assert_eq!(late.time_budget(&input, 9 * 60 * 60), (9 * 60 * 60, true));
        // 4. Usage floor.
        let mut run = LoopRun::start("d", &input, 0).unwrap();
        let key = run.next_dedupe_key();
        run.apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: key.clone(),
                worker: Provider::Claude,
                now: 1,
                conductor_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Planned {
                plan_digest: digest("p"),
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Receipt {
                dedupe_key: key,
                receipt_digest: digest("r"),
                changes_digest: digest("c"),
                worker_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Checked {
                scores: BTreeMap::from([("build".into(), 0.0)]),
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Critiqued {
                critic: Provider::Codex,
                score: 0.1,
                severe: 2,
                critic_id: None,
            },
        )
        .unwrap();
        assert_eq!(
            run.judge(&input, 2, Some(10), None).unwrap(),
            Some(StopReason::UsageFloor {
                remaining_percent: 10
            })
        );
        // 5. Plateau and 6. repeated failure.
        let mut plateau = input.clone();
        plateau.budget.repeated_failure_limit = 10;
        let mut run = LoopRun::start("e", &plateau, 0).unwrap();
        assert_eq!(iterate(&mut run, &plateau, 10, (1.0, 0.8, 0.5), 0), None);
        assert_eq!(iterate(&mut run, &plateau, 20, (1.0, 0.7, 0.5), 0), None);
        assert_eq!(iterate(&mut run, &plateau, 30, (1.0, 0.6, 0.5), 0), None);
        assert_eq!(
            iterate(&mut run, &plateau, 40, (1.0, 0.8, 0.5), 0),
            Some(StopReason::Plateau)
        );
        let mut run = LoopRun::start("f", &input, 0).unwrap();
        assert_eq!(iterate(&mut run, &input, 10, (0.0, 0.5, 0.4), 0), None);
        assert_eq!(iterate(&mut run, &input, 20, (0.0, 0.6, 0.5), 0), None);
        assert_eq!(
            iterate(&mut run, &input, 30, (0.0, 0.7, 0.6), 0),
            Some(StopReason::RepeatedFailure {
                failing: vec!["build".into(), "a11y".into(), "review".into()]
            })
        );
        // Irreversible step.
        let mut run = LoopRun::start("g", &input, 0).unwrap();
        let key = run.next_dedupe_key();
        run.apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: key.clone(),
                worker: Provider::Codex,
                now: 1,
                conductor_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Planned {
                plan_digest: digest("p"),
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Receipt {
                dedupe_key: key,
                receipt_digest: digest("r"),
                changes_digest: digest("c"),
                worker_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Checked {
                scores: BTreeMap::from([("build".into(), 1.0), ("a11y".into(), 0.5)]),
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Critiqued {
                critic: Provider::Claude,
                score: 0.5,
                severe: 0,
                critic_id: None,
            },
        )
        .unwrap();
        assert_eq!(
            run.judge(&input, 2, Some(80), Some("publish")).unwrap(),
            Some(StopReason::IrreversibleStep {
                decision: "publish".into()
            })
        );
    }

    #[test]
    fn stop_creates_no_envelope_and_labels_cancel_proof_honestly() {
        let input = input();
        let mut run = LoopRun::start("h", &input, 0).unwrap();
        let key = run.next_dedupe_key();
        run.apply(
            &input,
            &LoopEvent::Continued {
                dedupe_key: key,
                worker: Provider::Codex,
                now: 1,
                conductor_id: None,
            },
        )
        .unwrap();
        run.apply(
            &input,
            &LoopEvent::Planned {
                plan_digest: digest("p"),
            },
        )
        .unwrap();
        assert_eq!(cancel_proof(&run, false), CancelProof::Unproven);
        assert_eq!(cancel_proof(&run, true), CancelProof::Receipt);
        run.apply(&input, &LoopEvent::Cancel).unwrap();
        assert_eq!(run.status, LoopStatus::Stopped(StopReason::Cancelled));
        assert!(
            run.apply(
                &input,
                &LoopEvent::Planned {
                    plan_digest: digest("q")
                }
            )
            .is_err(),
            "no new envelope after stop"
        );
        let fresh = LoopRun::start("i", &input, 0).unwrap();
        assert_eq!(cancel_proof(&fresh, false), CancelProof::NothingInFlight);
        let mut changed = input.clone();
        changed.budget.max_iterations = 3;
        let mut other = LoopRun::start("j", &input, 0).unwrap();
        assert!(other
            .apply(&changed, &LoopEvent::Cancel)
            .unwrap_err()
            .contains("input changed"));
    }

    #[test]
    fn only_the_paused_decision_resumes_a_loop() {
        let input = input();
        let mut run = LoopRun::start("k", &input, 0).unwrap();
        assert!(
            !run.resume_after_decision("publish"),
            "a running loop stays"
        );
        assert!(run.pause_for_decision("publish"));
        assert!(!run.resume_after_decision("palette"));
        assert!(run.resume_after_decision("publish"));
        assert_eq!(run.status, LoopStatus::Running);
        run.apply(&input, &LoopEvent::Cancel).unwrap();
        assert!(
            !run.resume_after_decision("publish"),
            "a cancelled loop stays"
        );
    }

    fn reading(window: &str, remaining: f64, measured_at: u64, resets_at: u64) -> UsageReading {
        UsageReading {
            host: "codex".into(),
            window: window.into(),
            remaining_percent: remaining,
            measured_at,
            resets_at: Some(resets_at),
            recovery_signal: None,
        }
    }

    fn paused_at_floor(input: &LoopInput, loop_id: &str, at: u64) -> LoopRun {
        let mut run = LoopRun::start(loop_id, input, 0).unwrap();
        let key = run.next_dedupe_key();
        for event in [
            LoopEvent::Continued {
                dedupe_key: key.clone(),
                worker: Provider::Claude,
                now: 1,
                conductor_id: None,
            },
            LoopEvent::Planned {
                plan_digest: digest("p"),
            },
            LoopEvent::Receipt {
                dedupe_key: key,
                receipt_digest: digest("r"),
                changes_digest: digest("c"),
                worker_id: None,
            },
            LoopEvent::Checked {
                scores: BTreeMap::from([("build".into(), 0.0)]),
            },
            LoopEvent::Critiqued {
                critic: Provider::Codex,
                score: 0.1,
                severe: 0,
                critic_id: None,
            },
        ] {
            run.apply(input, &event).unwrap();
        }
        assert!(matches!(
            run.judge(input, at, Some(10), None).unwrap(),
            Some(StopReason::UsageFloor { .. })
        ));
        run
    }

    #[test]
    fn usage_floor_pause_resumes_only_after_the_latest_reset_with_margin() {
        let input = input();
        let mut run = paused_at_floor(&input, "u", 100);
        let blocked = [
            reading("session", 10.0, 100, 1_000),
            reading("weekly", 40.0, 100, 9_000),
        ];
        // Only the limit at or under the floor sets the target.
        let target = usage_resume_not_before(&blocked, 15).unwrap();
        assert_eq!(target, 1_000);
        // A floored limit without a reset time leaves the target unknown (OV170-177).
        let mut untimed = blocked.clone();
        untimed[0].resets_at = None;
        assert_eq!(usage_resume_not_before(&untimed, 15), None);
        untimed[1].resets_at = None;
        untimed[0].resets_at = Some(1_000);
        assert_eq!(usage_resume_not_before(&untimed, 15), Some(1_000));
        run.usage_pause.as_mut().unwrap().resume_not_before = Some(target);
        assert!(matches!(
            usage_resume(&run, &input, &[], 500),
            UsageResume::Waiting { .. }
        ));
        // After the reset: a reading measured before it proves nothing.
        assert!(matches!(
            usage_resume(&run, &input, &blocked, 1_100),
            UsageResume::Waiting { .. }
        ));
        // Below the floor plus 5 is not enough (OV170-167: "at or above" floor + 5); the weekly
        // limit must be read too.
        let thin = [
            reading("session", 19.9, 1_050, 2_000),
            reading("weekly", 40.0, 1_050, 9_000),
        ];
        assert!(matches!(
            usage_resume(&run, &input, &thin, 1_100),
            UsageResume::Waiting { .. }
        ));
        let no_weekly = [reading("session", 90.0, 1_050, 2_000)];
        assert!(matches!(
            usage_resume(&run, &input, &no_weekly, 1_100),
            UsageResume::Waiting { .. }
        ));
        let healthy = [
            reading("session", 90.0, 1_050, 2_000),
            reading("weekly", 40.0, 1_050, 9_000),
        ];
        // The blocked host needs its own weekly reading; another host's reading proves nothing.
        run.usage_pause.as_mut().unwrap().blocked_hosts = usage_blocked_hosts(&blocked, 15);
        assert_eq!(run.usage_pause.as_ref().unwrap().blocked_hosts, ["codex"]);
        let mut other_host = healthy.clone();
        for item in &mut other_host {
            item.host = "claude".into();
        }
        assert!(matches!(
            usage_resume(&run, &input, &other_host, 1_100),
            UsageResume::Waiting { .. }
        ));
        assert_eq!(
            usage_resume(&run, &input, &healthy, 1_100),
            UsageResume::Ready
        );
        run.resume_after_usage_reset(&input, &healthy, 1_100)
            .unwrap();
        assert_eq!(run.status, LoopStatus::Running);
        // Worked time skips the 1000-second pause.
        assert_eq!(run.paused_seconds, 1_000);
        assert_eq!(run.worked_seconds(1_200), 200);
        assert_eq!(
            usage_resume(&run, &input, &healthy, 1_200),
            UsageResume::NotPaused
        );
        // The pause did not spend the time budget: a continuation after it is accepted.
        let mut short = input.clone();
        short.budget.max_wall_seconds = 600;
        let mut late = paused_at_floor(&short, "u2", 100);
        late.resume_after_usage_reset(&short, &healthy_after(5_000), 5_000)
            .unwrap();
        let key = late.next_dedupe_key();
        late.apply(
            &short,
            &LoopEvent::Continued {
                dedupe_key: key,
                worker: Provider::Codex,
                now: 5_050,
                conductor_id: None,
            },
        )
        .unwrap();
        // A floor the host reported without a Hive reading never resumes on its own.
        let mut unmeasured = paused_at_floor(&input, "u3", 100);
        unmeasured.usage_pause.as_mut().unwrap().blocked_hosts = vec![UNMEASURED_HOST.into()];
        assert!(matches!(
            usage_resume(&unmeasured, &input, &healthy_after(5_000), 5_000),
            UsageResume::Waiting { .. }
        ));
    }

    fn healthy_after(at: u64) -> Vec<UsageReading> {
        vec![
            reading("session", 90.0, at, at + 1_000),
            reading("weekly", 90.0, at, at + 9_000),
        ]
    }

    #[test]
    fn official_recovery_signal_decides_usage_resume_first() {
        use crate::usage_guard::RecoverySignal;
        let input = input();
        let mut run = paused_at_floor(&input, "s", 100);
        run.usage_pause.as_mut().unwrap().resume_not_before = Some(1_000);
        let healthy = |signal: Option<RecoverySignal>| {
            let mut readings = [
                reading("session", 90.0, 1_050, 2_000),
                reading("weekly", 40.0, 1_050, 9_000),
            ];
            for item in &mut readings {
                item.recovery_signal = signal;
            }
            readings
        };
        // Percentages above the floor do not resume what the provider still blocks or
        // reports as unknown (OV170-170).
        for signal in [RecoverySignal::Blocked, RecoverySignal::Unknown] {
            assert!(matches!(
                usage_resume(&run, &input, &healthy(Some(signal)), 1_100),
                UsageResume::Waiting { .. }
            ));
        }
        // Allowed, or no signal at all (older protocol), keeps the floor-plus-margin rule.
        for signal in [Some(RecoverySignal::Allowed), None] {
            assert_eq!(
                usage_resume(&run, &input, &healthy(signal), 1_100),
                UsageResume::Ready
            );
        }
    }

    #[test]
    fn a_stopped_cancelled_or_late_loop_never_resumes_after_usage_reset() {
        let mut input = input();
        let healthy = [
            reading("session", 90.0, 500, 2_000),
            reading("weekly", 90.0, 500, 9_000),
        ];
        // A person's stop during the pause ends it for good.
        let mut run = paused_at_floor(&input, "v", 100);
        run.apply(&input, &LoopEvent::Cancel).unwrap();
        assert_eq!(run.status, LoopStatus::Stopped(StopReason::Cancelled));
        assert!(run.resume_after_usage_reset(&input, &healthy, 600).is_err());
        // Another stop reason never resumes here.
        let mut passed = LoopRun::start("w", &input, 0).unwrap();
        iterate(&mut passed, &input, 10, (1.0, 1.0, 1.0), 0);
        assert!(passed
            .resume_after_usage_reset(&input, &healthy, 600)
            .is_err());
        // A passed deadline keeps the pause stopped.
        input.budget.deadline_unix_seconds = Some(400);
        let run = paused_at_floor(&input, "x", 100);
        assert!(matches!(
            usage_resume(&run, &input, &healthy, 600),
            UsageResume::Never { .. }
        ));
    }
}
