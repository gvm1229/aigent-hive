//! One list of every Hive state path and what Hive may do with it (OV170-088, upgrade
//! contract U4).
//!
//! User data is what a person cannot get back: knowledge, setup answers, project files and
//! records that let Hive undo its own edits. Hive never discards it automatically. Derived
//! state is what Hive can rebuild: progress records, journals, locks, indexes, caches,
//! previews and runtime state. When such a file is unreadable, has another schema, or its
//! fingerprint or binding no longer matches, Hive copies it to `~/hive-backups/`, moves it to
//! `~/.hive/quarantine/` and continues instead of stopping.
//!
//! Every path constant under `.hive/` in the product code must match an entry here, and every
//! entry declares when Hive removes it on its own ([`Cleanup`]); [`CLEANUP_TARGETS`] lists the
//! concrete items, including those Hive creates outside `.hive/`.
//! `scripts/check-state-registry.py` fails the conformance tests when one does not.

/// Whether Hive may set a file aside on its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateClass {
    /// Never discarded automatically. A mismatch stops only this item.
    UserData,
    /// Rebuildable. A mismatch is backed up, quarantined and rebuilt.
    Derived,
}

/// What Hive does after a derived file is quarantined.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rebuild {
    /// User data: nothing is rebuilt because nothing is discarded.
    Keep,
    /// Recomputed from user data or the installed product.
    Recompute,
    /// Starts empty, as on a fresh install.
    StartEmpty,
}

/// How a stored format is versioned (upgrade contract U3). Every user-data entry declares one,
/// so a reader can tell an old format from damage; `scripts/check-state-registry.py` fails when
/// a user-data entry has none.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Schema {
    /// The file carries a top-level `schema_version` that its reader checks.
    Field,
    /// A folder of records; each record carries its own `schema_version` or manifest.
    PerRecord,
    /// Free-form user files (such as Markdown knowledge) with no format version.
    Unversioned,
    /// Derived state: rebuilt instead of migrated, so no version is tracked.
    NotTracked,
}

/// When Hive removes something it created itself, with no separate cleanup command. The Hades
/// sub-function owns this cleanup: it runs on its own at the start of ordinary commands, and
/// `hive storage` / `hive prune` show and run the same rules on demand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cleanup {
    /// Never removed automatically: user data, live state, or user-facing backups.
    Keep,
    /// The operation that wrote it removes it when it succeeds. A leftover means that operation
    /// or its recovery has not finished, so the automatic cleanup lists it and leaves it.
    OnSuccess,
    /// Removed on a later run once older than [`STALE_AFTER_DAYS`], finished, and not locked.
    StaleUnlocked,
    /// Each item is removed once older than this many days.
    RetainDays(u16),
    /// Each item is removed once the record it was built from is gone: a project card whose
    /// collection is no longer in the project catalog (`.hive/config/collections.yml`).
    Orphaned,
}

/// Age after which a finished, unlocked temporary item counts as left over.
pub const STALE_AFTER_DAYS: u16 = 1;

/// One registered path. A `path` that ends with `/` covers everything below it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StateEntry {
    /// Path relative to the user root or project root, with `/` separators.
    pub path: &'static str,
    /// User data or derived state.
    pub class: StateClass,
    /// What happens after quarantine.
    pub rebuild: Rebuild,
    /// How the stored format is versioned.
    pub schema: Schema,
    /// When Hive removes it on its own.
    pub cleanup: Cleanup,
    /// The name reports use for this file.
    pub report_name: &'static str,
}

const fn user(
    path: &'static str,
    schema: Schema,
    cleanup: Cleanup,
    report_name: &'static str,
) -> StateEntry {
    StateEntry {
        path,
        class: StateClass::UserData,
        rebuild: Rebuild::Keep,
        schema,
        cleanup,
        report_name,
    }
}

const fn derived(
    path: &'static str,
    rebuild: Rebuild,
    cleanup: Cleanup,
    report_name: &'static str,
) -> StateEntry {
    StateEntry {
        path,
        class: StateClass::Derived,
        rebuild,
        schema: Schema::NotTracked,
        cleanup,
        report_name,
    }
}

use Cleanup::{Keep, OnSuccess, Orphaned, RetainDays, StaleUnlocked};
use Rebuild::{Recompute, StartEmpty};
use Schema::{Field, PerRecord, Unversioned};

/// Every Hive state path. The longest matching entry decides.
pub const STATE_REGISTRY: &[StateEntry] = &[
    // User data.
    user(".hive/knowledge/", Unversioned, Keep, "knowledge"),
    user(".hive/config/user-setup.yml", Field, Keep, "user settings"),
    user(
        ".hive/config/user-feature-answers.yml",
        Field,
        Keep,
        "feature answers",
    ),
    user(
        ".hive/config/user-preferences.json",
        Unversioned,
        Keep,
        "user preferences",
    ),
    user(".hive/config/projects.yml", Field, Keep, "project registry"),
    user(
        ".hive/config/collections.yml",
        Field,
        Keep,
        "knowledge collections",
    ),
    user(
        ".hive/config/folder-workspaces.toml",
        Field,
        Keep,
        "folder workspace choices",
    ),
    user(
        ".hive/config/custom-subagents/",
        PerRecord,
        Keep,
        "custom agents",
    ),
    user(
        ".hive/config/graphify-code-consent.json",
        Field,
        Keep,
        "code graph consent",
    ),
    user(
        ".hive/config/rag-trust.json",
        Field,
        Keep,
        "retrieval trust",
    ),
    user(
        ".hive/config/rule-coexistence.json",
        Field,
        Keep,
        "rule coexistence",
    ),
    user(
        ".hive/config/skill-providers.json",
        Field,
        Keep,
        "Skill providers",
    ),
    user(".hive/config/harness.toml", Field, Keep, "project harness"),
    // Project harness choices the project upgrade protects (`project_upgrade/protection.rs`)
    // and the projected active Skill list: the user's or the project's own files (#407 defect 21).
    user(
        ".hive/config/role-seeds.yml",
        Field,
        Keep,
        "project role seeds",
    ),
    user(
        ".hive/config/knowledge-scope.yml",
        Field,
        Keep,
        "project knowledge scope",
    ),
    user(
        ".hive/config/approved-skills.yml",
        Field,
        Keep,
        "approved Skills",
    ),
    user(
        ".hive/config/approved-hooks.yml",
        Field,
        Keep,
        "approved hooks",
    ),
    user(
        ".hive/config/active-skills.yml",
        Field,
        Keep,
        "project active Skills",
    ),
    // Knowledge graph files the user asked `hive knowledge` to export.
    user(
        ".hive/exports/knowledge-graph/",
        PerRecord,
        Keep,
        "knowledge graph exports",
    ),
    user(
        ".hive/config/capability-resolution.yml",
        Field,
        Keep,
        "capability choices",
    ),
    user(
        ".hive/config/project-overrides.json",
        Field,
        Keep,
        "project overrides",
    ),
    user(".hive/roster.toml", Field, Keep, "roster"),
    user(".hive/team/", PerRecord, Keep, "team roles"),
    user(".hive/runs/", PerRecord, Keep, "run records"),
    user(
        ".hive/setup-answers.yml",
        Field,
        Keep,
        "project setup answers",
    ),
    user(".hive/project.toml", Field, Keep, "project settings"),
    // Rendered project outputs. Project upgrade replaces them only when their bytes match the
    // authenticated base, so a user edit is kept; never set aside on their own (OV170-224).
    user(
        ".hive/.gitignore",
        Unversioned,
        Keep,
        "project ignore rules",
    ),
    user(
        ".hive/LICENSE-AIGENT-HIVE.txt",
        Unversioned,
        Keep,
        "license notice",
    ),
    user(".hive/directives/", Unversioned, Keep, "project directives"),
    user(".hive/backups/", PerRecord, Keep, "backups"),
    // Update transaction backups (`txn-*`) are pruned by `hive update` after 7 days.
    user(
        ".hive/backups/project-upgrade/",
        Unversioned,
        RetainDays(7),
        "project upgrade backups",
    ),
    user(
        ".hive/state/host-settings.json",
        Field,
        Keep,
        "host settings record",
    ),
    user(
        ".hive/state/host-memory.json",
        Field,
        Keep,
        "host memory record",
    ),
    user(
        ".hive/state/claude-browser-deny.json",
        Field,
        Keep,
        "Claude browser record",
    ),
    user(
        ".hive/state/claude-memory-off.json",
        Field,
        Keep,
        "Claude memory record",
    ),
    user(
        ".hive/state/claude-statusline.json",
        Field,
        Keep,
        "Claude status line record",
    ),
    user(
        ".hive/state/antigravity-statusline.json",
        Field,
        Keep,
        "Antigravity status line record",
    ),
    user(
        ".hive/state/knowledge-optimize/",
        PerRecord,
        Keep,
        "knowledge review drafts",
    ),
    // The Hades marker registry: agent worktrees and plan-item scratch folders Hive may remove
    // once their conditions hold. Only an entry here lets Hades remove such a folder.
    user(
        ".hive/state/hades-registry.json",
        Field,
        Keep,
        "Hades cleanup registry",
    ),
    // Derived and temporary state.
    derived(
        ".hive/config/setup-progress/",
        StartEmpty,
        Keep,
        "setup progress",
    ),
    // The finished setup record (`user.yml`, or a project's file under `projects/`) stays on
    // purpose: it is a resume receipt with its answers cleared. `hive setup --resume` and
    // `hive setup review` read it to answer "already applied and verified" instead of applying
    // again, and a setup worker that finished before its parent got the reply is confirmed from
    // it. The next setup replaces it.
    derived(
        ".hive/config/setup-progress/user.yml",
        StartEmpty,
        Keep,
        "setup resume receipt",
    ),
    derived(
        ".hive/config/setup-progress/abandoned/",
        StartEmpty,
        RetainDays(30),
        "retired setup drafts",
    ),
    derived(
        ".hive/config/setup-progress/cancelled-monitor/",
        StartEmpty,
        RetainDays(30),
        "cancelled monitor activation",
    ),
    derived(
        ".hive/config/setup-progress/recovery/",
        StartEmpty,
        OnSuccess,
        "setup recovery journals",
    ),
    derived(
        ".hive/config/setup-progress/writes/",
        StartEmpty,
        OnSuccess,
        "setup write journals",
    ),
    // First-run migration markers, lock and retry records; a lost marker reruns the idempotent
    // conversion on the next command.
    derived(
        ".hive/migrations/",
        StartEmpty,
        RetainDays(30),
        "first-run migration markers",
    ),
    derived(
        ".hive/config/user-setup-progress.yml",
        StartEmpty,
        Keep,
        "old setup progress",
    ),
    derived(
        ".hive/config/user-setup-review.yml",
        Recompute,
        Keep,
        "old setup review",
    ),
    derived(
        ".hive/config/update-state.json",
        StartEmpty,
        Keep,
        "update state",
    ),
    derived(
        ".hive/config/user-active-skills.yml",
        Recompute,
        Keep,
        "active Skill list",
    ),
    derived(
        ".hive/config/setup-apply.lock",
        StartEmpty,
        Keep,
        "setup apply lock",
    ),
    // OV170-336: who holds the lock above, and the lock of its apply worker.
    derived(
        ".hive/config/setup-apply-holder.lock",
        StartEmpty,
        Keep,
        "setup apply lock holder",
    ),
    derived(
        ".hive/config/setup-apply-worker.lock",
        StartEmpty,
        Keep,
        "setup apply worker lock",
    ),
    derived(
        ".hive/config/project-base.json",
        Recompute,
        Keep,
        "project base record",
    ),
    derived(".hive/project.lock", Recompute, Keep, "project lock"),
    derived(".hive/state/", StartEmpty, Keep, "Hive counters"),
    // Signed model table cache (OV170-156): every read verifies it again, and a damaged copy
    // is fetched again. The accepted (trust epoch, serial) lives in `.hive/state/`.
    derived(
        ".hive/cache/model-tiers/",
        StartEmpty,
        Keep,
        "model table cache",
    ),
    derived(".hive/runtime/", StartEmpty, Keep, "runtime state"),
    // Shared slot record (OV170-157): the main checkout's copy is the one every worktree
    // uses. Finished tasks stay without a time limit so a late notice never starts a rerun.
    derived(
        ".hive/runtime/orchestrator/",
        StartEmpty,
        Keep,
        "shared slot record",
    ),
    // Overclock (OV170-197): no file is "off", so a damaged switch starts empty and the worker
    // limit is back. One history file per overclock, kept 90 days.
    derived(
        ".hive/runtime/orchestrator/overclock.json",
        StartEmpty,
        Keep,
        "overclock switch",
    ),
    derived(
        ".hive/runtime/orchestrator/overclock-history/",
        StartEmpty,
        RetainDays(90),
        "overclock history",
    ),
    // Worker starts per session (OV170-247). A damaged count only costs a notice.
    derived(
        ".hive/runtime/orchestrator/starts/",
        StartEmpty,
        RetainDays(7),
        "worker start counts",
    ),
    // Tasks the user approved (OV170-461). A `done` release or the user removes one; a damaged file
    // is no approval, so the user is asked again.
    derived(
        ".hive/runtime/orchestrator/approvals/",
        StartEmpty,
        Keep,
        "task approvals",
    ),
    // Questions asked on Discord (OV170-417) and this computer's random mark. The longest wait is
    // one day. A lost mark only means that open questions are answered in the session.
    derived(
        ".hive/runtime/discord-questions/",
        StartEmpty,
        RetainDays(7),
        "Discord questions",
    ),
    // Discord slot dashboard (OV170-169): the message ID, owning generation, edit sequence and
    // last state. Display only; a damaged file starts empty and the next edit posts a new message.
    derived(
        ".hive/runtime/orchestrator/discord-dashboard.json",
        StartEmpty,
        Keep,
        "Discord slot dashboard",
    ),
    derived(
        ".hive/runtime/update-journal.json",
        StartEmpty,
        OnSuccess,
        "update journal",
    ),
    derived(
        ".hive/runtime/project-upgrade-journal.json",
        StartEmpty,
        OnSuccess,
        "project upgrade journal",
    ),
    derived(
        ".hive/runtime/usage-monitor/upgrade.json",
        StartEmpty,
        StaleUnlocked,
        "monitor upgrade record",
    ),
    derived(
        ".hive/runtime/usage-monitor/disable.json",
        StartEmpty,
        StaleUnlocked,
        "monitor stop record",
    ),
    derived(".hive/index/", Recompute, Keep, "knowledge index"),
    // Control records of the vector index under `.hive/index/vector` (`hive-wiki` vector.rs).
    derived(
        ".hive/config/vector-state/",
        Recompute,
        Keep,
        "vector index control",
    ),
    // One card per catalog project. Hades removes the card of a project that left the catalog;
    // the catalog refresh drops it as well.
    derived(
        ".hive/index/project-cards/",
        Recompute,
        Orphaned,
        "project cards",
    ),
    derived(".hive/install/", Recompute, Keep, "install record"),
    // OV170-103: a failure an older updater could not show; removed after a verified update.
    derived(
        ".hive/install/update-unfinished.json",
        StartEmpty,
        OnSuccess,
        "unfinished update notice",
    ),
    derived(
        ".hive/install-transactions/",
        StartEmpty,
        Keep,
        "install transaction",
    ),
    derived(".hive/marketplaces/", Recompute, Keep, "plugin copy"),
    derived(".hive/plugins/", Recompute, Keep, "plugin copy"),
    derived(".hive/mediation/", StartEmpty, Keep, "coordination state"),
    derived(
        ".hive/mediation/quarantine/",
        StartEmpty,
        RetainDays(7),
        "quarantined coordination results",
    ),
    derived(
        ".hive/mediation/archive/",
        StartEmpty,
        RetainDays(30),
        "coordination archive",
    ),
    derived(".hive/loops/", StartEmpty, Keep, "loop state"),
    derived(".hive/history/", StartEmpty, Keep, "lifecycle history"),
    derived(".hive/portable/", Recompute, Keep, "portable export"),
    derived(".hive/language-packs/", Recompute, Keep, "language pack"),
    derived(".hive/hooks/", Recompute, Keep, "hook copy"),
    derived(".hive/guides/", Recompute, Keep, "guide copy"),
    derived(".hive/maintenance/", StartEmpty, Keep, "maintenance state"),
    derived(
        ".hive/quarantine/",
        StartEmpty,
        RetainDays(30),
        "quarantined state",
    ),
];

/// Where a cleanup target's folder lives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Base {
    /// The user root or a project root (the folder that holds `.hive/`).
    HiveRoot,
    /// The Windows direct-install prefix (the folder that holds `bin/hive.exe`).
    InstallPrefix,
    /// The system temporary folder.
    TempDir,
    /// A Hive root that is a Git repository. Its items are mediation lane worktrees, which
    /// Git owns: they are removed with `git worktree remove` by the lane worktree step, never by
    /// folder age alone.
    GitRepository,
}

/// Folder, relative to a Git repository root, that holds mediation lane worktrees
/// (`<repo>/.hive-lanes/<lane>`); kept out of Git through `.git/info/exclude`.
pub const LANE_WORKTREES: &str = ".hive-lanes";
/// Every lane worktree's branch starts with this (`hive/lane-<lane>`).
pub const LANE_BRANCH_PREFIX: &str = "hive/lane-";

/// One kind of item Hive creates and later removes (or deliberately keeps).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CleanupTarget {
    pub base: Base,
    /// Folder holding the items, relative to the base, with `/` separators.
    pub folder: &'static str,
    /// Only children whose name starts with this; empty means every child.
    pub prefix: &'static str,
    pub cleanup: Cleanup,
    /// A lock file, relative to the base; while another process holds it the items are in use.
    pub lock: Option<&'static str>,
    /// While any of these paths (relative to the base) exists and is not an empty folder, the
    /// items stay because a recovery may still need them.
    pub kept_while: &'static [&'static str],
    /// A JSON record is finished only when this top-level field has this value.
    pub finished: Option<(&'static str, &'static str)>,
    /// The name reports use for these items.
    pub report_name: &'static str,
}

const fn target(
    base: Base,
    folder: &'static str,
    prefix: &'static str,
    cleanup: Cleanup,
    report_name: &'static str,
) -> CleanupTarget {
    CleanupTarget {
        base,
        folder,
        prefix,
        cleanup,
        lock: None,
        kept_while: &[],
        finished: None,
        report_name,
    }
}

impl CleanupTarget {
    const fn locked_by(mut self, lock: &'static str) -> Self {
        self.lock = Some(lock);
        self
    }

    const fn kept_while(mut self, paths: &'static [&'static str]) -> Self {
        self.kept_while = paths;
        self
    }

    const fn finished_when(mut self, field: &'static str, value: &'static str) -> Self {
        self.finished = Some((field, value));
        self
    }
}

const MONITOR_LOCK: &str = ".hive/runtime/usage-monitor/control.lock";
/// Held for as long as a `hive update` of this install runs (`update_activation::turn`).
const UPDATE_TURN: &str = "share/aigent-hive/.aigent-hive-update.lock";
/// The record of a direct-install replacement. A command after a published replacement removes the
/// old program and then this record; an unpublished one is left to `hive update` (OV170-421).
pub const REPLACEMENT_PENDING: &str = "share/aigent-hive/replacement-pending.json";
/// Records of retired direct-install images. The images are removed as soon as no program runs
/// from them, whatever their age, and before their records; the cleanup also finds the images
/// 0.17.0-test.15 to test.37 left in `bin/.hive-user-claim-*` (`update_activation::retired_images`).
pub const REPLACEMENT_RETIRED: &str = "share/aigent-hive/replacement-retired";

/// Every kind of item Hive creates and removes on its own, plus the user-facing backups it
/// deliberately keeps. Entries under `.hive/` repeat the cleanup of their [`STATE_REGISTRY`]
/// entry; the rest live outside `.hive/`. `scripts/check-state-registry.py` fails when an
/// installer staging name has no entry here.
pub const CLEANUP_TARGETS: &[CleanupTarget] = &[
    target(
        Base::HiveRoot,
        ".hive/backups/project-upgrade",
        "",
        RetainDays(7),
        "project upgrade backup",
    ),
    target(
        Base::HiveRoot,
        ".hive/runtime/orchestrator/overclock-history",
        "",
        RetainDays(90),
        "overclock history",
    ),
    target(
        Base::HiveRoot,
        ".hive/runtime/orchestrator/starts",
        "",
        RetainDays(7),
        "worker start counts",
    ),
    // Only the question records (`q-…`); the computer's mark stays.
    target(
        Base::HiveRoot,
        ".hive/runtime/discord-questions",
        "q-",
        RetainDays(7),
        "Discord question",
    ),
    target(
        Base::HiveRoot,
        ".hive/quarantine",
        "",
        RetainDays(30),
        "quarantined state",
    ),
    target(
        Base::HiveRoot,
        ".hive/mediation/quarantine",
        "",
        RetainDays(7),
        "quarantined coordination result",
    ),
    target(
        Base::HiveRoot,
        ".hive/mediation/archive",
        "",
        RetainDays(30),
        "coordination archive",
    ),
    target(
        Base::HiveRoot,
        ".hive/config/setup-progress/abandoned",
        "",
        RetainDays(30),
        "retired setup draft",
    ),
    target(
        Base::HiveRoot,
        ".hive/config/setup-progress/cancelled-monitor",
        "",
        RetainDays(30),
        "cancelled monitor activation",
    )
    .locked_by(MONITOR_LOCK)
    .kept_while(&[
        ".hive/config/setup-progress/monitor-activation.json",
        ".hive/config/setup-progress/monitor-activation-write.json",
    ]),
    target(
        Base::HiveRoot,
        ".hive/config/setup-progress/recovery",
        "",
        OnSuccess,
        "setup recovery journal",
    ),
    target(
        Base::HiveRoot,
        ".hive/config/setup-progress/writes",
        "",
        OnSuccess,
        "setup write journal",
    ),
    target(
        Base::HiveRoot,
        ".hive/runtime",
        "update-journal.json",
        OnSuccess,
        "update journal",
    ),
    target(
        Base::HiveRoot,
        ".hive/runtime",
        "project-upgrade-journal.json",
        OnSuccess,
        "project upgrade journal",
    ),
    target(
        Base::HiveRoot,
        ".hive/install",
        "update-unfinished.json",
        OnSuccess,
        "unfinished update notice",
    ),
    target(
        Base::HiveRoot,
        ".hive/runtime/usage-monitor",
        "upgrade.json",
        StaleUnlocked,
        "monitor upgrade record",
    )
    .locked_by(MONITOR_LOCK)
    .finished_when("phase", "complete"),
    target(
        Base::HiveRoot,
        ".hive/runtime/usage-monitor",
        "disable.json",
        StaleUnlocked,
        "monitor stop record",
    )
    .locked_by(MONITOR_LOCK)
    .finished_when("phase", "complete"),
    target(
        Base::HiveRoot,
        ".hive/language-packs",
        ".tmp",
        StaleUnlocked,
        "language pack temporary",
    )
    .locked_by(".hive/language-packs/.lock"),
    // The current product's own markers always stay (the `done` marker means "finished").
    target(
        Base::HiveRoot,
        ".hive/migrations",
        "",
        RetainDays(30),
        "older first-run marker",
    ),
    // A project card (`<collection_id>.json`) whose collection left the catalog.
    target(
        Base::HiveRoot,
        ".hive/index/project-cards",
        "",
        Orphaned,
        "orphaned project card",
    ),
    // Team-execution lane worktrees: a clean one is removed once its branch is merged into the
    // base branch, once its folder is gone, or once its last commit is older than this many
    // days with its upstream branch gone. A worktree with changes, or one outside the path and
    // branch rule, always stays.
    target(
        Base::GitRepository,
        LANE_WORKTREES,
        "",
        RetainDays(7),
        "team lane worktree",
    ),
    // User-facing backup copies outside `.hive/`: never pruned automatically. A backup folder
    // the user chose in setup (OV170-109) is kept the same way; it can sit outside the user
    // root, so it has no fixed entry here and no cleanup target ever names it.
    target(Base::HiveRoot, "hive-backups", "", Keep, "Hive backup copy"),
    // Before the retired images: once this record is gone, nothing holds the other copies back.
    target(
        Base::InstallPrefix,
        REPLACEMENT_PENDING,
        "",
        StaleUnlocked,
        "retired program image",
    )
    .locked_by(UPDATE_TURN),
    target(
        Base::InstallPrefix,
        REPLACEMENT_RETIRED,
        "",
        StaleUnlocked,
        "retired program image",
    )
    .locked_by("share/aigent-hive/replacement-operation.lock"),
    target(
        Base::InstallPrefix,
        "bin",
        ".hive-install-",
        StaleUnlocked,
        "staged program",
    )
    .locked_by(UPDATE_TURN),
    target(
        Base::InstallPrefix,
        "share/aigent-hive",
        ".install-receipt-",
        StaleUnlocked,
        "staged install receipt",
    )
    .locked_by(UPDATE_TURN),
    target(
        Base::InstallPrefix,
        "share/aigent-hive",
        ".replacement-record-",
        StaleUnlocked,
        "staged replacement record",
    )
    .locked_by(UPDATE_TURN),
    target(
        Base::InstallPrefix,
        "bin",
        ".hive-replace-backup-",
        StaleUnlocked,
        "replaced program copy",
    )
    .locked_by(UPDATE_TURN)
    .kept_while(&[REPLACEMENT_PENDING, REPLACEMENT_RETIRED]),
    target(
        Base::TempDir,
        "",
        "aigent-hive-install-",
        StaleUnlocked,
        "installer download folder",
    ),
    // `scripts/install.sh` (macOS/Linux) names its `mktemp` staging with a `.` before the random
    // part, unlike the Windows installers' `-` (#407 defect 22).
    target(
        Base::InstallPrefix,
        "bin",
        ".hive-install.",
        StaleUnlocked,
        "staged program (shell installer)",
    )
    .locked_by(UPDATE_TURN),
    target(
        Base::InstallPrefix,
        "share/aigent-hive",
        ".install-receipt.",
        StaleUnlocked,
        "staged install receipt (shell installer)",
    )
    .locked_by(UPDATE_TURN),
    target(
        Base::TempDir,
        "",
        "aigent-hive-install.",
        StaleUnlocked,
        "installer download folder (shell installer)",
    ),
];

/// The entry that decides `relative` (with `/` or `\` separators), if any.
#[must_use]
pub fn classify(relative: &str) -> Option<&'static StateEntry> {
    let relative = relative.replace('\\', "/");
    STATE_REGISTRY
        .iter()
        .filter(|entry| {
            relative == entry.path
                || (entry.path.ends_with('/') && relative.starts_with(entry.path))
                || relative.as_str() == entry.path.trim_end_matches('/')
        })
        .max_by_key(|entry| entry.path.len())
}

/// True only for registered derived state, which Hive may quarantine.
#[must_use]
pub fn may_quarantine(relative: &str) -> bool {
    classify(relative).is_some_and(|entry| entry.class == StateClass::Derived)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_user_data_entry_declares_its_schema_and_derived_state_tracks_none() {
        for entry in STATE_REGISTRY {
            match entry.class {
                StateClass::UserData => {
                    assert_ne!(entry.schema, Schema::NotTracked, "{}", entry.path);
                }
                StateClass::Derived => {
                    assert_eq!(entry.schema, Schema::NotTracked, "{}", entry.path);
                }
            }
        }
        // Opaque bytes with no format of their own: no schema sample is owed for them.
        for (path, cleanup) in [
            (".hive/config/user-preferences.json", Cleanup::Keep),
            (".hive/backups/project-upgrade/", Cleanup::RetainDays(7)),
        ] {
            let entry = classify(path).expect(path);
            assert_eq!(entry.path, path);
            assert_eq!(entry.schema, Schema::Unversioned, "{path}");
            assert_eq!(entry.cleanup, cleanup, "{path}");
        }
    }

    #[test]
    fn longest_entry_decides_and_user_data_is_never_quarantined() {
        assert!(may_quarantine(".hive/config/setup-progress/user.yml"));
        // The finished setup record is a resume receipt the next setup reads; it is kept.
        let receipt = classify(".hive/config/setup-progress/user.yml").expect("registered");
        assert_eq!(
            (receipt.cleanup, receipt.report_name),
            (Cleanup::Keep, "setup resume receipt")
        );
        assert!(may_quarantine(".hive\\config\\setup-progress\\user.yml"));
        assert!(!may_quarantine(".hive/config/user-setup.yml"));
        assert!(!may_quarantine(".hive/knowledge/Claims/a.md"));
        assert!(!may_quarantine(".hive/state/host-settings.json"));
        assert!(may_quarantine(".hive/state/rule-reminder-counts.json"));
        assert!(classify(".hive/unregistered.json").is_none());
        assert_eq!(
            classify(".hive/runtime").map(|entry| entry.class),
            Some(StateClass::Derived)
        );
    }

    #[test]
    fn every_removal_rule_has_a_cleanup_target_and_user_data_is_kept() {
        for entry in STATE_REGISTRY {
            if entry.class == StateClass::UserData && entry.path != ".hive/backups/project-upgrade/"
            {
                assert_eq!(entry.cleanup, Cleanup::Keep, "{}", entry.path);
            }
            if entry.cleanup == Cleanup::Keep {
                continue;
            }
            let folder = entry.path.trim_end_matches('/');
            let covered = CLEANUP_TARGETS.iter().any(|target| {
                target.base == Base::HiveRoot
                    && target.cleanup == entry.cleanup
                    && (target.folder == folder
                        || (!entry.path.ends_with('/')
                            && format!("{}/{}", target.folder, target.prefix) == entry.path))
            });
            assert!(
                covered,
                "{} declares {:?} but no cleanup target",
                entry.path, entry.cleanup
            );
        }
        let mut seen = std::collections::BTreeSet::new();
        for target in CLEANUP_TARGETS {
            assert!(!target.folder.contains(".."), "{}", target.folder);
            assert!(
                seen.insert((target.folder, target.prefix)),
                "duplicate {}",
                target.folder
            );
            if target.base != Base::HiveRoot || !target.folder.starts_with(".hive/") {
                continue;
            }
            // Every target under `.hive/` agrees with the registry entry that decides it.
            let item = format!("{}/{}", target.folder, target.prefix);
            let probe = if target.prefix.is_empty() {
                format!("{item}item")
            } else {
                item
            };
            let entry = classify(&probe).expect("registered");
            if target.prefix.starts_with('.') {
                // A temporary name inside a kept folder (language-pack staging).
                assert_eq!(entry.cleanup, Cleanup::Keep, "{probe}");
            } else {
                assert_eq!(entry.cleanup, target.cleanup, "{probe}");
            }
        }
    }

    #[test]
    fn every_entry_is_unique_and_relative() {
        let mut seen = std::collections::BTreeSet::new();
        for entry in STATE_REGISTRY {
            assert!(entry.path.starts_with(".hive/"), "{}", entry.path);
            assert!(!entry.path.contains(".."), "{}", entry.path);
            assert!(seen.insert(entry.path), "duplicate {}", entry.path);
            assert_eq!(
                entry.class == StateClass::UserData,
                entry.rebuild == Rebuild::Keep,
                "{}",
                entry.path
            );
        }
    }

    // #407 결함 21 재현: Antigravity 상태 줄 원장은 Claude 원장과 같은 사용자 데이터인데
    // `.hive/state/` 파생 접두사에 떨어지고, 제품이 쓰는 몇몇 `.hive/` 경로는 등록되지 않았다.
    #[test]
    fn issue_407_defect_21_every_written_state_path_is_registered_correctly() {
        let mut problems = Vec::new();
        if may_quarantine(".hive/state/antigravity-statusline.json") {
            problems.push(".hive/state/antigravity-statusline.json is quarantinable".to_owned());
        }
        for path in [
            ".hive/config/vector-state",
            ".hive/exports/knowledge-graph",
            ".hive/config/role-seeds.yml",
            ".hive/config/knowledge-scope.yml",
            ".hive/config/approved-skills.yml",
            ".hive/config/approved-hooks.yml",
            ".hive/config/active-skills.yml",
        ] {
            if classify(path).is_none() {
                problems.push(format!("{path} is not registered"));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
