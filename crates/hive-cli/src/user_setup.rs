use super::user_install::pending_host::held_by_app;
use super::{emit_action_result, ActionResult, Evidence};
use crate::bilingual::either;
use cap_std::fs::Dir;
use hive_core::native_workflow::{JudgeInvocationPolicy, JudgeRoute};
use hive_core::sha256_digest;
use hive_projection::{
    canonical_builtin_skill_name, compile_user_projection_localized, embedded_catalog,
    historical_builtin_skills, retired_builtin_skill_names, DescriptorLanguage,
    Host as ProjectionHost,
};
use hive_render::GlobalProjectPreferences;
use hive_update::{three_way_merge, MergeDisposition, MergeOutcome};
use hive_wiki::collection::{CollectionState, CollectionVisibility, USER_ROOT_COLLECTION_ID};
use hive_wiki::store::RagStore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) mod antigravity_statusline;
mod backup_dir;
pub(crate) mod browser_report;
pub(crate) mod claude_browser_deny;
pub(crate) mod claude_memory;
pub(crate) mod claude_statusline;
mod cloud_join;
mod directive_text;
pub(crate) mod host_settings_ledger;
mod migration;
mod progress_store;
pub(crate) use progress_store::take_unread;
pub(crate) use progress_store::USER_PROGRESS;
mod projection_journal;
pub(crate) mod projection_recovery;
mod setup_engine;

/// Complete default answers, for tests outside this module.
#[cfg(test)]
pub(crate) fn default_answers() -> serde_json::Value {
    setup_engine::default_answers(Some(InterfaceLanguage::En))
}
mod usage_preferences;
pub(crate) use usage_preferences::{UsageMonitorPreferences, WrapUpReminder};

pub(crate) fn run_apply_worker() -> ExitCode {
    setup_engine::run_apply_worker()
}

pub(crate) fn run_update_completion(arguments: &[String]) -> ExitCode {
    setup_engine::run_update_completion(arguments)
}

/// The last step of `hive update` in a terminal, after every conversion: at most one new
/// question, the work style (OV170-437) before the cloud copy (OV170-284).
pub(crate) fn ask_after_update(arguments: &[String]) {
    setup_engine::ask_after_update(arguments);
}

/// OV170-437: what a new session says while the work style question is open.
pub(crate) fn work_style_question_line(user_root: &Path) -> Option<String> {
    setup_engine::work_style_question::session_line(user_root)
}

/// The question as it appears at the end of an update, with the screen it leaves.
#[cfg(test)]
pub(crate) fn cloud_copy_in_a_terminal(
    root: &Path,
    language: InterfaceLanguage,
    input: &str,
    start: &mut dyn FnMut(bool, &str) -> (bool, String),
) -> String {
    setup_engine::cloud_question::in_a_terminal(root, language, input, start)
}

/// OV170-284: what a new session says while the question about a cloud copy is open.
pub(crate) fn cloud_copy_line(user_root: &Path) -> Option<String> {
    setup_engine::cloud_question::session_line(user_root)
}

/// OV170-284: whoever ends a connection knows the feature, so the next upgrade does not ask.
pub(crate) fn cloud_copy_ended(user_root: &Path) {
    setup_engine::cloud_question::ended(user_root);
}

/// OV170-089 U2: finish an older user installation on the first command of this Hive.
pub(crate) fn first_run_update(root: &Path) -> ActionResult {
    setup_engine::first_run_update(root)
}

/// U3: whether a `user-feature-answers.yml` sample reads in this Hive.
#[cfg(test)]
pub(crate) fn reads_feature_answers(bytes: &[u8]) -> Result<u32, String> {
    serde_yaml::from_slice::<UserFeatureAnswers>(bytes)
        .map(|answers| answers.schema_version)
        .map_err(|error| error.to_string())
}

/// U3: a v1 `user-feature-answers.yml` sample in the v2 form.
#[cfg(test)]
pub(crate) fn feature_answers_as_v2(text: &str) -> Result<Option<String>, String> {
    let mut answers: UserFeatureAnswers =
        serde_yaml::from_str(text).map_err(|error| error.to_string())?;
    if !feature_answers_to_v2(&mut answers) {
        return Ok(None);
    }
    render_feature_answers(&answers)
        .map(Some)
        .map_err(|error| error.message().to_owned())
}

/// U3: saved project answers after the v1 -> v2 conversion that project setup applies to them.
#[cfg(test)]
pub(crate) fn migrated_saved_answers(bytes: &[u8]) -> Result<serde_json::Value, String> {
    setup_engine::migrated_saved_answers(bytes).map_err(|error| error.message().to_owned())
}

/// U7: whether a historical `__complete-user-update` handoff still parses.
#[cfg(test)]
pub(crate) fn accepts_completion_handoff(arguments: &[String]) -> Result<(), String> {
    setup_engine::accepts_completion_handoff(arguments)
}

pub(crate) fn run_project_setup(arguments: &[String]) -> ExitCode {
    setup_engine::run_project(arguments)
}

pub(crate) fn execute_project_file(
    arguments: &crate::SetupArguments,
) -> Result<hive_render::SetupOutcome, hive_render::RenderError> {
    setup_engine::execute_project_file(arguments)
}

pub(crate) fn command_timeout(requested: std::time::Duration) -> std::time::Duration {
    setup_engine::command_timeout(requested)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) fn update_without_terminal(
    root: &Path,
    hosts: &[String],
    budget: &crate::update_bridge::LegacyBudget,
) -> ActionResult {
    setup_engine::update_without_terminal(root, hosts, budget)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) fn update_with_terminal<R: std::io::BufRead, W: std::io::Write>(
    root: &Path,
    reader: R,
    writer: W,
    budget: crate::update_bridge::LegacyBudget,
    hosts: &[String],
) -> ActionResult {
    setup_engine::update_with_terminal(root, reader, writer, budget, hosts)
}

/// The user setup `schema_version` this Hive writes; v1 is read but kept as written.
#[allow(clippy::cast_possible_truncation)]
pub(crate) const USER_SETUP_VERSION: u32 =
    hive_core::usage_name_migration::USER_SETUP_VERSION as u32;
pub(crate) const USER_SETUP_RELATIVE: &str = ".hive/config/user-setup.yml";
const USER_FEATURE_ANSWERS_RELATIVE: &str = ".hive/config/user-feature-answers.yml";
const USER_PROJECTION_MANIFEST_RELATIVE: &str = ".hive/install/user-projection.json";
const ACTIVE_SKILLS: &str = ".hive/config/user-active-skills.yml";
/// Report reason for a derived file that was damaged and is written again.
const DAMAGED_DERIVED: &str = "damaged-derived-state";
const LEGACY_USER_SETUP_REVIEW_RELATIVE: &str = ".hive/config/user-setup-review.yml";
const LEGACY_USER_SETUP_REVIEW: &[u8] = b"schema_version: 1\nsource_version: 0.7.0\nsetup_required: true\nwiki_markdown_preserved: true\nlegacy_skill_projection: all-built-ins\n";
const USER_SETUP_SCHEMA: &str = include_str!("../../../schemas/user-setup.schema.json");
const USER_SETUP_CATALOG_SCHEMA: &str =
    include_str!("../../../schemas/user-setup-catalog.schema.json");
const USER_SETUP_CATALOG: &str = include_str!("../../../harness/user-setup/catalog.yml");
const MAX_ANSWERS_BYTES: u64 = 1024 * 1024;
pub(crate) const MAX_USER_SETUP_BYTES: u64 = 1024 * 1024;
const FEATURE_QUESTION_CLAIM_SECONDS: u64 = 15 * 60;
const EXPEDITED_DEFAULT_USAGE_THRESHOLD: u8 = 20;
/// Historical 0.8.x preferences omitted this setting. This compatibility value is never offered
/// as a new-setup default: every new setup answer selects its own threshold.
const LEGACY_080_USAGE_THRESHOLD: u8 = 20;
const HISTORICAL_SKILL_RELEASES: [&str; 15] = [
    "0.1.0", "0.2.0", "0.3.0", "0.4.0", "0.5.0", "0.6.0", "0.7.0", "0.8.0", "0.9.0", "0.9.1",
    "0.9.2", "0.9.3", "0.9.4", "0.9.5", "0.10.0",
];

pub(crate) const USER_SETUP_USAGE: &str = "\
Configure or validate Aigent Hive user preferences.

USAGE:
    hive setup --scope user --describe [--output json]
    hive setup --scope user --user-root <dir> --show --summary [--output json]
    hive setup --scope user --user-root <dir> --describe --question <question-id> [--output json]
    hive setup --scope user (--answers|--quick-answers) <yml> (--dry-run|--apply|--validate) [--user-root <dir>] [--input-channel answers-file|agent] [--output json]
    hive setup feature status|claim|prompt --id vector-search [--user-root <dir>] [--output json]
    hive setup feature answer --id vector-search --answer yes|no [--user-root <dir>] [--output json]
    hive setup feature status|claim --id cloud-copy [--user-root <dir>] [--output json]
    hive setup feature answer --id cloud-copy --answer local|new|other-computer|later [--user-root <dir>] [--output json]
    hive setup feature status|claim --id work-style [--user-root <dir>] [--output json]
    hive setup feature answer --id work-style --answer entrust|together|short [--user-root <dir>] [--output json]
    hive setup --progress save --scope user --step <step> (--answers|--quick-answers) <yml> [--user-root <dir>] [--output json]
    hive setup --progress status|clear --scope user [--user-root <dir>] [--output json]
    hive setup --progress save|status|clear --scope project --target <dir> [--step <step> --answers <yml>] [--user-root <dir>] [--output json]
    hive setup --scope user --backup-dir <absolute-folder>|default [--user-root <dir>] [--output json]
    hive setup --scope user --host-update-ask <codex|claude|antigravity|all> [--user-root <dir>] [--output json]
    hive setup --join [neon|mongodb|supabase|unsure|separate|first] [--user-root <dir>] [--project <id>] [--plan free|pro-spend-cap|team|unknown] [--address always|this-place|seven-days] [--key-file yes] [--merge cloud|one-by-one] [--confirm <code>] [--output json]   (uses the cloud knowledge of another computer here; run it again after each step)

MODES:
    --summary    Bound JSON status/completion output; not an approval preview
    --dry-run    Validate answers and preview the owned user configuration change
    --apply      Validate and atomically apply the owned user configuration
    --validate   Validate the installed operational user configuration
    --index-rebuild-scope <digest>  Approve only the source scope shown by --dry-run; requires --apply
";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SetupMode {
    DryRun,
    Apply,
    Validate,
}

#[derive(Debug)]
struct Arguments {
    answers: PathBuf,
    mode: SetupMode,
    user_root: PathBuf,
    root_cap: Dir,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum UserSetupState {
    Bootstrap,
    SetupRequired,
    Operational,
}

impl UserSetupState {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::SetupRequired => "setup-required",
            Self::Operational => "operational",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum InterfaceLanguage {
    En,
    Ko,
}

impl InterfaceLanguage {
    const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ko => "ko",
        }
    }

    const fn descriptor_language(self) -> DescriptorLanguage {
        match self {
            Self::En => DescriptorLanguage::En,
            Self::Ko => DescriptorLanguage::Ko,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WikiLanguage {
    En,
    Ko,
    Both,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WikiBackend {
    #[default]
    Markdown,
    Notion,
}

impl WikiBackend {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Notion => "notion",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotionWikiPreferences {
    pub(crate) workspace_id: String,
    pub(crate) scope_id: String,
    pub(crate) local_index_consent: bool,
}

impl WikiLanguage {
    const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ko => "ko",
            Self::Both => "both",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WikiPreferences {
    #[serde(default = "default_true")]
    pub(crate) enabled: bool,
    pub(crate) language: WikiLanguage,
    #[serde(default)]
    pub(crate) backend: WikiBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) notion: Option<NotionWikiPreferences>,
    /// The cloud copy this computer uses (OV170-274). Only `hive knowledge cloud` writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cloud: Option<CloudWikiPreferences>,
}

/// One connected cloud database. `target` names its project and is no secret; the key stays in
/// the credential store of the operating system.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CloudWikiPreferences {
    pub(crate) provider: crate::knowledge::CloudProvider,
    pub(crate) target: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogSelection {
    pub(crate) id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) custom_description: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserProfile {
    pub(crate) contexts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) description: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SelectedHost {
    Codex,
    Claude,
    Antigravity,
}

impl SelectedHost {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SkillSelectionMode {
    All,
    Individual,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillPreferences {
    pub(crate) mode: SkillSelectionMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) selected: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscordNoticePreferences {
    #[serde(default)]
    pub(crate) enabled: bool,
    /// One channel for every Hive Discord message, or a channel chosen for each category.
    #[serde(default)]
    pub(crate) layout: DiscordLayout,
    /// Channel for every category without its own channel. A plain ID, not a secret; the one
    /// bot's token is always read from `HIVE_DISCORD_BOT_TOKEN`. The pre-0.17.0 single
    /// `channel_id` key moves here on read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default_channel_id: Option<String>,
    /// Own channel ID per category, only with the `split` layout. A category without an entry
    /// uses the default channel, so which categories are split out is exactly this map's keys.
    /// Always written (possibly empty) so setup can store one category's answer at
    /// `/usage_monitor/discord/category_channels/<category>`.
    #[serde(default)]
    pub(crate) category_channels: BTreeMap<DiscordCategory, String>,
    #[serde(default)]
    pub(crate) request_privacy: DiscordRequestPrivacy,
    #[serde(default = "default_discord_message_fields")]
    pub(crate) message_fields: Vec<DiscordMessageField>,
    /// Discord user IDs whose reactions answer decision questions (OV170-074). Plain IDs, not secrets; usually learned by
    /// `hive discord register`. Absent while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) allowed_user_ids: Vec<String>,
    /// What a decision question with no answer in time does (OV170-075): `auto` lets the AI
    /// agent choose per question, `manual` always pauses and holds all work, `independent` always
    /// keeps working. Absent means `auto`; written once setup asks it, removed with Discord off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) no_reply_mode: Option<hive_core::discord_decision::NoReplyMode>,
    /// The longest time a decision question waits, in seconds (60 to 86400, OV170-075). Absent
    /// means 30 minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) decision_wait_seconds: Option<u64>,
    /// The orchestrator slot dashboard switch (OV170-169). Absent means `off`: the dashboard is
    /// sent only when the user chooses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dashboard: Option<DiscordDashboardSwitch>,
    /// The shortest time between two dashboard edits, in seconds (10 to 3600). Absent means 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dashboard_min_interval_seconds: Option<u64>,
}

/// `discord.dashboard`: whether the orchestrator keeps one Discord dashboard message.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DiscordDashboardSwitch {
    On,
    #[default]
    Off,
}

impl DiscordNoticePreferences {
    /// The saved channel for one category. With the `split` layout: its own channel, else the first
    /// own channel of the kinds it [follows](DiscordCategory::follows). Then the default channel. `None` means `channel-not-configured`. Ignores the enabled switch.
    pub(crate) fn channel_for(&self, category: DiscordCategory) -> Option<&str> {
        (self.layout == DiscordLayout::Split)
            .then(|| {
                std::iter::once(&category)
                    .chain(category.follows())
                    .find_map(|kind| self.category_channels.get(kind))
                    .map(String::as_str)
            })
            .flatten()
            .or(self.default_channel_id.as_deref())
    }
}

impl Default for DiscordNoticePreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: DiscordLayout::Single,
            default_channel_id: None,
            category_channels: BTreeMap::new(),
            request_privacy: DiscordRequestPrivacy::Summary,
            message_fields: default_discord_message_fields(),
            allowed_user_ids: Vec::new(),
            no_reply_mode: None,
            decision_wait_seconds: None,
            dashboard: None,
            dashboard_min_interval_seconds: None,
        }
    }
}

/// How Hive Discord messages spread over channels. The user chooses; Hive imposes nothing.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DiscordLayout {
    /// Every category goes to the default channel.
    #[default]
    Single,
    /// Each category's chosen channel; a category without one uses the default channel.
    Split,
}

/// The kinds of Hive Discord messages, each routable to its own channel. A new category is one
/// variant here plus its entry in [`DiscordCategory::ALL`] (and its setup question).
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DiscordCategory {
    /// Reached thresholds, usage resets and runs held back at a threshold.
    UsageMonitor,
    /// The channel of the removed `hive loop` (OV170-432). Setup no longer asks for it, but a
    /// saved one stays and the slot dashboard still follows it.
    Loop,
    /// Decision questions answered by tapping an emoji reaction.
    Decision,
    /// `hive msg` team mediation notices.
    Mediation,
    /// The orchestrator's slot dashboard and its worsening notices (OV170-169).
    Orchestrator,
}

impl DiscordCategory {
    pub(crate) const ALL: [Self; 5] = [
        Self::UsageMonitor,
        Self::Loop,
        Self::Decision,
        Self::Mediation,
        Self::Orchestrator,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::UsageMonitor => "usage-monitor",
            Self::Loop => "loop",
            Self::Decision => "decision",
            Self::Mediation => "mediation",
            Self::Orchestrator => "orchestrator",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == value)
    }

    /// The kinds whose own channel this one uses, in order, when it has none itself. The slot
    /// dashboard belongs with the other messages about running work, not in the server's default
    /// channel (OV170-373). The default channel always stays the last fallback.
    pub(crate) const fn follows(self) -> &'static [Self] {
        match self {
            Self::Orchestrator => &[Self::Loop, Self::Decision, Self::Mediation],
            _ => &[],
        }
    }

    /// Plain name shown in setup questions and the channel summary.
    pub(crate) const fn label(self, korean: bool) -> &'static str {
        match (self, korean) {
            (Self::UsageMonitor, true) => "사용량 모니터 알림",
            (Self::UsageMonitor, false) => "usage monitor notices",
            (Self::Loop, true) => "반복 작업 알림",
            (Self::Loop, false) => "loop notifications",
            (Self::Decision, true) => "반응으로 답하는 결정 질문",
            (Self::Decision, false) => "decision questions answered by reaction",
            (Self::Mediation, true) => "팀 중재 알림",
            (Self::Mediation, false) => "mediation notices",
            (Self::Orchestrator, true) => "작업자 자리 현황판",
            (Self::Orchestrator, false) => "worker slot dashboard",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DiscordRequestPrivacy {
    #[default]
    Summary,
    RawPrompt,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DiscordMessageField {
    RemainingUsage,
    Project,
    Request,
    Progress,
    Host,
    Resume,
    MeasuredAt,
    Evidence,
}

impl DiscordMessageField {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RemainingUsage => "remaining-usage",
            Self::Project => "project",
            Self::Request => "request",
            Self::Progress => "progress",
            Self::Host => "host",
            Self::Resume => "resume",
            Self::MeasuredAt => "measured-at",
            Self::Evidence => "evidence",
        }
    }
}

fn default_discord_message_fields() -> Vec<DiscordMessageField> {
    vec![
        DiscordMessageField::RemainingUsage,
        DiscordMessageField::Project,
        DiscordMessageField::Request,
        DiscordMessageField::Progress,
        DiscordMessageField::Host,
        DiscordMessageField::Resume,
    ]
}

/// Where recovery backups go (OV170-109).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BackupMode {
    /// `<home>/hive-backups`.
    #[default]
    Default,
    /// The folder in `location`.
    Custom,
}

/// The backup folder answer (OV170-109, OV170-189). A setup that never answered the question,
/// such as one made before 0.17.0, saves no `backup` group and keeps its exact bytes; an answer,
/// even the default folder, saves `mode`, so later setup and updates know it was asked once.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupPreferences {
    /// `None` when the question was never answered; the default folder is used then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<BackupMode>,
    /// The chosen absolute folder; only with the custom mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) location: Option<String>,
}

impl BackupPreferences {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The saved answer that keeps the default folder.
    pub(crate) fn default_answer() -> Self {
        Self {
            mode: Some(BackupMode::Default),
            location: None,
        }
    }
}

/// How many writing workers an orchestrator may run at once (OV170-187).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WorkerLimitMode {
    /// [`hive_core::slot_ledger::DEFAULT_WRITING_SLOTS`] (3).
    #[default]
    Default,
    /// The number in `count`.
    Custom,
    /// No number of its own: the usage monitor's allowed slots alone bound it.
    Unlimited,
}

/// The worker limit answer (OV170-187). A setup that never answered it saves no `worker_limit`
/// group, keeps its exact bytes and runs 3 workers at most.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkerLimitPreferences {
    /// `None` when the question was never answered; the default 3 is used then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<WorkerLimitMode>,
    /// The chosen number, 1 to 99; only with the custom mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) count: Option<u8>,
}

/// "Do not ask for this host" (OV170-248). A yes to one update is never stored.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HostUpdatePreferences {
    #[serde(default)]
    pub(crate) never_ask: Vec<SelectedHost>,
}

impl HostUpdatePreferences {
    fn is_default(&self) -> bool {
        self.never_ask.is_empty()
    }
}

/// The largest number the worker limit question accepts.
pub(crate) const MAX_WORKER_LIMIT: u8 = 99;

impl WorkerLimitPreferences {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The limit in force: `Some(n)` for a number, `None` for no limit.
    pub(crate) fn limit(&self) -> Option<u8> {
        match self.mode.unwrap_or_default() {
            WorkerLimitMode::Default => Some(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS),
            WorkerLimitMode::Custom => Some(
                self.count
                    .unwrap_or(hive_core::slot_ledger::DEFAULT_WRITING_SLOTS),
            ),
            WorkerLimitMode::Unlimited => None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateCheckPreferences {
    #[serde(default)]
    pub(crate) enabled: bool,
}

/// AI co-author and "generated with" attribution in commits and pull requests. Off by default;
/// an install without the key keeps the default.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AiCoauthor {
    #[default]
    Forbid,
    Allow,
}

/// Where agents open web and localhost previews.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BrowserTarget {
    #[default]
    DefaultBrowser,
    InApp,
}

/// Preview browser choice; an install without the key keeps the defaults.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BrowserPreferences {
    #[serde(default)]
    pub(crate) target: BrowserTarget,
    /// Reuse a tab the agent's own session already opened; a new tab only when it has none. The
    /// key keeps its 0.17.0-test name; a host browser tool cannot see the user's tab (OV170-022).
    #[serde(default = "default_true")]
    pub(crate) reuse_active_tab: bool,
    /// Raw default-browser answer the setup Skill read from the operating system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) detected_default: Option<String>,
}

impl Default for BrowserPreferences {
    fn default() -> Self {
        Self {
            target: BrowserTarget::default(),
            reuse_active_tab: true,
            detected_default: None,
        }
    }
}

/// Whether design-curate uses Hive's bundled design sources.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DesignBundle {
    #[default]
    Recommended,
    Blank,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignPreferences {
    #[serde(default)]
    pub(crate) bundle: DesignBundle,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum JudgeInvocation {
    #[default]
    Explicit,
    Implicit,
}

impl JudgeInvocation {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Implicit => "implicit",
        }
    }

    const fn policy(self) -> JudgeInvocationPolicy {
        match self {
            Self::Explicit => JudgeInvocationPolicy::Explicit,
            Self::Implicit => JudgeInvocationPolicy::Implicit,
        }
    }
}

/// The work style the user chose (OV170-436).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WorkStyle {
    /// Finish everything it can alone, then ask the questions that matter once.
    Entrust,
    /// One session that stops at each question.
    Together,
    /// A short new session for each task, with a handoff note.
    Short,
}

impl WorkStyle {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Entrust => "entrust",
            Self::Together => "together",
            Self::Short => "short",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserSetupConfig {
    pub(crate) schema_version: u32,
    pub(crate) interface_language: InterfaceLanguage,
    pub(crate) wiki: WikiPreferences,
    pub(crate) profile: UserProfile,
    pub(crate) persona: CatalogSelection,
    /// How the agent works on a task (OV170-436). Absent means not answered yet, which changes
    /// nothing, so older setup files keep their bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) work_style: Option<WorkStyle>,
    pub(crate) selected_hosts: Vec<SelectedHost>,
    /// Other providers this person can use for review or delegation (OV170-163): `claude`,
    /// `codex`, or only `none`. Absent until asked, so older setup files keep their bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) available_providers: Option<Vec<String>>,
    pub(crate) skills: SkillPreferences,
    #[serde(default)]
    pub(crate) update_check: UpdateCheckPreferences,
    #[serde(default)]
    pub(crate) judge_invocation: JudgeInvocation,
    #[serde(default)]
    pub(crate) ai_coauthor: AiCoauthor,
    #[serde(default)]
    pub(crate) browser: BrowserPreferences,
    #[serde(default)]
    pub(crate) design: DesignPreferences,
    #[serde(default, skip_serializing_if = "BackupPreferences::is_default")]
    pub(crate) backup: BackupPreferences,
    /// Writing workers at once (OV170-187); absent until asked, which means 3.
    #[serde(default, skip_serializing_if = "WorkerLimitPreferences::is_default")]
    pub(crate) worker_limit: WorkerLimitPreferences,
    /// Hosts whose program update Hive no longer asks about (OV170-248); absent for none.
    #[serde(default, skip_serializing_if = "HostUpdatePreferences::is_default")]
    pub(crate) host_updates: HostUpdatePreferences,
    pub(crate) usage_monitor: UsageMonitorPreferences,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) preference_decisions: hive_core::preferences::PreferenceDecisions,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum VectorFeatureAnswer {
    Yes,
    No,
}

/// Read the saved vector-search preference without changing setup or feature-answer state.
pub(crate) fn vector_search_enabled(user_root: &Path) -> Result<bool, String> {
    let root = super::user_install::open_user_root_for_setup(user_root)?;
    let (_, answers) = load_feature_answers(&root).map_err(|_| {
        "saved vector preference is invalid; inspect user feature answers".to_owned()
    })?;
    Ok(answers.vector_search == Some(VectorFeatureAnswer::Yes))
}

/// A release-introduced user question blocks ordinary Hive work until it has an explicit answer.
/// The answer ledger remains separate from optional feature activation, so `no` completes setup
/// without enabling a local vector index.
pub(crate) fn feature_question_pending(root: &Dir) -> Result<bool, SetupError> {
    let (_, answers) = load_feature_answers(root)?;
    Ok(answers.vector_search.is_none())
}

/// The answer to the one question about a cloud copy (OV170-284).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum CloudCopyAnswer {
    /// Only on this computer; also what no answer means.
    Local,
    /// A new copy in a service the user picks.
    New,
    /// Another computer has a copy already.
    OtherComputer,
    /// Asked once more after the next upgrade.
    Later,
}

/// How often the question was put to the user, and what came back.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct CloudCopyQuestion {
    times_asked: u32,
    /// Package version that asked last.
    asked_in: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer: Option<CloudCopyAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answered_at_unix: Option<u64>,
}

/// When the question about the work style was asked (OV170-437). The answer itself is
/// `work_style` in the user setup and nowhere else.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct WorkStyleQuestion {
    asked_at_unix: u64,
    /// Set while one session or terminal is asking; it hides the question from the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claimed_at_unix: Option<u64>,
}

/// Version of a file that holds the answer about a cloud copy. A file without it stays v1, so
/// an older Hive goes on reading it.
const CLOUD_COPY_VERSION: u32 = 2;

/// Version of a file that holds the record of the work style question, and the newest one.
const FEATURE_ANSWERS_VERSION: u32 = 3;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct UserFeatureAnswers {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vector_search: Option<VectorFeatureAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    introduced_in: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answered_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    question_claimed_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decision: Option<hive_core::preferences::PreferenceDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    setup_operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cloud_copy: Option<CloudCopyQuestion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    work_style: Option<WorkStyleQuestion>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserSetupProgress {
    schema_version: u32,
    step: String,
    answers: JsonValue,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalizedText {
    en: String,
    ko: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogChoice {
    id: String,
    display_name: LocalizedText,
    description: LocalizedText,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillDependency {
    skill: String,
    requires: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserSetupCatalog {
    schema_version: u32,
    profiles: Vec<CatalogChoice>,
    personas: Vec<CatalogChoice>,
    mandatory_skills: Vec<String>,
    skill_dependencies: Vec<SkillDependency>,
    optional_third_party_skills: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserProjectionManifest {
    schema_version: u32,
    product_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    package_version: Option<String>,
    setup_digest: String,
    entries: Vec<UserProjectionEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    base_entries: Vec<UserProjectionBaseEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserProjectionEntry {
    path: String,
    digest: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserProjectionBaseEntry {
    path: String,
    digest: String,
    content: String,
}

#[derive(Default, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppliedProjection {
    pub(crate) changes: Vec<ProjectionChange>,
    pub(crate) changed_paths: Vec<String>,
    pub(crate) reports: Vec<UserProjectionPathReport>,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectionChange {
    pub(crate) path: PathBuf,
    pub(crate) before: Option<Vec<u8>>,
    pub(crate) after: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserProjectionPathReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    path: String,
    base_digest: Option<String>,
    local_digest: Option<String>,
    incoming_digest: Option<String>,
    final_digest: Option<String>,
    disposition: MergeDisposition,
    omitted_incoming_hunks: usize,
    local_priority: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug)]
pub(crate) enum SetupError {
    Input(String),
    Conflict(String),
    Verification(String),
    Internal(String),
}

impl SetupError {
    const fn status(&self) -> &'static str {
        match self {
            Self::Input(_) | Self::Internal(_) => "error",
            Self::Conflict(_) => "conflict",
            Self::Verification(_) => "verification-failed",
        }
    }

    const fn exit_code(&self) -> u8 {
        match self {
            Self::Input(_) => 2,
            Self::Conflict(_) => 3,
            Self::Verification(_) => 5,
            Self::Internal(_) => 10,
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Input(message)
            | Self::Conflict(message)
            | Self::Verification(message)
            | Self::Internal(message) => message,
        }
    }
}

pub(crate) fn print_help() {
    out!("{USER_SETUP_USAGE}");
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    let (filtered, summary) = match setup_engine::summary_arguments(arguments) {
        Ok(value) => value,
        Err(error) => {
            return emit_action_result(&setup_engine::messages::failure(
                &error,
                setup_engine::messages::language(arguments),
            ))
        }
    };
    let arguments = filtered.as_slice();
    if arguments.iter().any(|argument| argument == "--describe") {
        return run_describe(arguments);
    }
    if arguments.first().map(String::as_str) == Some("--progress") {
        return run_progress(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("feature") {
        return run_feature(&arguments[1..]);
    }
    if cloud_join::handles(arguments) {
        return cloud_join::run(arguments);
    }
    if backup_dir::handles(arguments) {
        return backup_dir::run(arguments);
    }
    if crate::host_update::handles_setup(arguments) {
        return crate::host_update::run_setup(arguments);
    }
    if claude_memory::handles(arguments) {
        return claude_memory::run(arguments);
    }
    if claude_browser_deny::handles(arguments) {
        return claude_browser_deny::run(arguments);
    }
    if claude_statusline::handles(arguments) {
        return claude_statusline::run(arguments);
    }
    if antigravity_statusline::handles(arguments) {
        return antigravity_statusline::run(arguments);
    }
    if setup_engine::handles(arguments) {
        return setup_engine::run(arguments, summary);
    }
    let result = setup_engine::file_options(arguments)
        .and_then(|(arguments, options)| {
            parse(&arguments).and_then(|arguments| {
                let mut result = setup_engine::execute_file(&arguments, &options)?;
                if arguments.mode == SetupMode::Apply {
                    crate::usage_control::unmeasured_after_setup(&arguments.user_root, &mut result);
                    crate::host_update::after_setup(&arguments.user_root, &mut result);
                    crate::discord::missing::after_setup(&arguments.user_root, &mut result);
                    super::user_install::user_edits::attach_saved(
                        &arguments.user_root,
                        output_language(&[]),
                        &mut result,
                    );
                }
                Ok(result)
            })
        })
        .unwrap_or_else(|error| {
            setup_engine::messages::failure(&error, setup_engine::messages::language(arguments))
        });
    emit_action_result(&setup_engine::compact_result(result, summary))
}

pub(crate) use claude_statusline::measurement_settings as claude_measurement_settings;
pub(crate) use setup_engine::shared_settings;

/// The next step of a refusal caused by a user file Hive cannot read (OV170-425). A broken
/// installed setup also replaces a resume command, which would fail the same way.
pub(crate) fn unreadable_user_file_step(result: &ActionResult) -> Option<String> {
    if result.exit_code == 0 {
        return None;
    }
    let cause = result
        .data
        .as_ref()
        .and_then(|data| data["diagnostic"]["original_message"].as_str())
        .unwrap_or(&result.message);
    if let Some(next) = crate::refusal_next::user_file(cause) {
        return (result.next_action.is_none() || next == crate::refusal_next::SETUP)
            .then(|| next.to_owned());
    }
    // The setup commands hide their cause behind a general sentence.
    let setup = result.action.contains("Setup")
        && matches!(
            result.code,
            "hive.invalid-input" | "hive.user-setup-conflict"
        );
    (setup && installed_setup_is_broken()).then(|| crate::refusal_next::SETUP.to_owned())
}

fn installed_setup_is_broken() -> bool {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().collect();
    arguments
        .windows(2)
        .find(|pair| pair[0] == "--user-root")
        .map(|pair| PathBuf::from(&pair[1]))
        .or_else(|| resolve_user_root().ok())
        .and_then(|root| std::fs::read(root.join(USER_SETUP_RELATIVE)).ok())
        .is_some_and(|bytes| parse_and_validate_installed_config(&bytes).is_err())
}

/// The result of a failed `hive setup --target … --answers …`, in the interface language.
pub(crate) fn project_file_failure(
    result: ActionResult,
    error: hive_render::RenderError,
) -> ActionResult {
    setup_engine::messages::project_file_failure(
        result,
        &setup_engine::project_error(error),
        crate::human_output::language(),
    )
}
pub(crate) use setup_engine::{
    compact_result as setup_summary, summary_arguments as setup_output_arguments,
};

#[derive(Clone, Copy, Debug)]
enum FeatureAction {
    Status,
    Claim,
    Answer(VectorFeatureAnswer),
    Prompt,
}

#[derive(Debug)]
struct FeatureArguments {
    action: FeatureAction,
    user_root: PathBuf,
    root_cap: Dir,
}

fn run_feature(arguments: &[String]) -> ExitCode {
    if setup_engine::work_style_question::handles(arguments) {
        return emit_action_result(&setup_engine::work_style_question::feature(arguments));
    }
    if setup_engine::cloud_question::handles(arguments) {
        return emit_action_result(&setup_engine::cloud_question::feature(arguments));
    }
    let result = parse_feature(arguments)
        .and_then(|arguments| execute_feature(&arguments))
        .unwrap_or_else(|error| failure(&error));
    emit_action_result(&result)
}

fn parse_feature(arguments: &[String]) -> Result<FeatureArguments, SetupError> {
    let action = arguments.first().ok_or_else(|| {
        SetupError::Input("setup feature requires status, claim, answer, or prompt".to_owned())
    })?;
    let mut id = None;
    let mut answer = None;
    let mut output = None;
    let mut user_root = None;
    let mut index = 1;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let value = arguments
            .get(index + 1)
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| SetupError::Input(format!("missing value for {option}")))?;
        let slot = match option {
            "--id" => &mut id,
            "--answer" => &mut answer,
            "--output" => &mut output,
            "--user-root" => &mut user_root,
            _ => {
                return Err(SetupError::Input(format!(
                    "unknown setup feature option: {option}"
                )))
            }
        };
        if slot.replace(value.clone()).is_some() {
            return Err(SetupError::Input(format!("duplicate option: {option}")));
        }
        index += 2;
    }
    if id.as_deref() != Some("vector-search")
        || output.as_deref().is_some_and(|value| value != "json")
    {
        return Err(SetupError::Input(
            "setup feature requires --id vector-search, work-style or cloud-copy and --output json"
                .to_owned(),
        ));
    }
    let action = match action.as_str() {
        "status" if answer.is_none() => FeatureAction::Status,
        "claim" if answer.is_none() => FeatureAction::Claim,
        "prompt" if answer.is_none() => FeatureAction::Prompt,
        "answer" => match answer.as_deref() {
            Some("yes") => FeatureAction::Answer(VectorFeatureAnswer::Yes),
            Some("no") => FeatureAction::Answer(VectorFeatureAnswer::No),
            _ => {
                return Err(SetupError::Input(
                    "vector-search answer requires yes or no".to_owned(),
                ))
            }
        },
        _ => {
            return Err(SetupError::Input(
                "invalid setup feature action or answer".to_owned(),
            ))
        }
    };
    let user_root = user_root.map_or_else(resolve_user_root, |value| Ok(PathBuf::from(value)))?;
    let root_cap =
        super::user_install::open_user_root_for_setup(&user_root).map_err(SetupError::Conflict)?;
    Ok(FeatureArguments {
        action,
        user_root,
        root_cap,
    })
}

fn load_feature_answers(root: &Dir) -> Result<(Option<Vec<u8>>, UserFeatureAnswers), SetupError> {
    let existing = super::user_install::read_user_setup_file(
        root,
        Path::new(USER_FEATURE_ANSWERS_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?;
    let answers = match existing.as_deref() {
        Some(bytes) => serde_yaml::from_slice(bytes).map_err(|error| {
            SetupError::Verification(format!("invalid user feature answers: {error}"))
        })?,
        None => UserFeatureAnswers {
            schema_version: 1,
            vector_search: None,
            introduced_in: None,
            answered_at_unix: None,
            question_claimed_at_unix: None,
            decision: None,
            setup_operation: None,
            cloud_copy: None,
            work_style: None,
        },
    };
    if !(1..=FEATURE_ANSWERS_VERSION).contains(&answers.schema_version) {
        return Err(SetupError::Verification(
            "unsupported user feature answers schema".to_owned(),
        ));
    }
    Ok((existing, answers))
}

fn feature_now_unix() -> Result<u64, SetupError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| SetupError::Internal("system time is before the Unix epoch".to_owned()))
}

fn feature_claim_is_active(claimed_at: Option<u64>, now: u64) -> bool {
    claimed_at.is_some_and(|claimed_at| {
        claimed_at <= now && now.saturating_sub(claimed_at) < FEATURE_QUESTION_CLAIM_SECONDS
    })
}

fn save_feature_answers(
    root: &Dir,
    existing: Option<&[u8]>,
    answers: &UserFeatureAnswers,
) -> Result<(), SetupError> {
    let desired = render_feature_answers(answers)?;
    super::user_install::replace_user_setup_file(
        root,
        Path::new(USER_FEATURE_ANSWERS_RELATIVE),
        existing,
        Some(desired.as_bytes()),
    )
    .map_err(SetupError::Conflict)
}

/// U3 link v1 -> v2: the form that can hold the answer about a cloud copy. `false` when the
/// answers have it already.
fn feature_answers_to_v2(answers: &mut UserFeatureAnswers) -> bool {
    let old = answers.schema_version < CLOUD_COPY_VERSION;
    answers.schema_version = answers.schema_version.max(CLOUD_COPY_VERSION);
    old
}

/// U3 link v2 -> v3: the form that can hold the record of the work style question.
fn feature_answers_to_v3(answers: &mut UserFeatureAnswers) -> bool {
    let old = answers.schema_version < FEATURE_ANSWERS_VERSION;
    answers.schema_version = answers.schema_version.max(FEATURE_ANSWERS_VERSION);
    old
}

fn render_feature_answers(answers: &UserFeatureAnswers) -> Result<String, SetupError> {
    let mut desired = "schema_version: ".to_owned();
    desired.push_str(&answers.schema_version.to_string());
    desired.push('\n');
    if let Some(answer) = answers.vector_search {
        let answer = match answer {
            VectorFeatureAnswer::Yes => "yes",
            VectorFeatureAnswer::No => "no",
        };
        desired.push_str("vector_search: \"");
        desired.push_str(answer);
        desired.push_str("\"\n");
    }
    if let Some(introduced_in) = &answers.introduced_in {
        desired.push_str("introduced_in: \"");
        desired.push_str(introduced_in);
        desired.push_str("\"\n");
    }
    if let Some(answered_at_unix) = answers.answered_at_unix {
        desired.push_str("answered_at_unix: ");
        desired.push_str(&answered_at_unix.to_string());
        desired.push('\n');
    }
    if let Some(question_claimed_at_unix) = answers.question_claimed_at_unix {
        desired.push_str("question_claimed_at_unix: ");
        desired.push_str(&question_claimed_at_unix.to_string());
        desired.push('\n');
    }
    if let Some(decision) = &answers.decision {
        desired.push_str(
            &serde_yaml::to_string(&serde_json::json!({"decision":decision}))
                .map_err(|error| SetupError::Internal(error.to_string()))?,
        );
    }
    if let Some(operation) = &answers.setup_operation {
        desired.push_str(
            &serde_yaml::to_string(&serde_json::json!({"setup_operation":operation}))
                .map_err(|error| SetupError::Internal(error.to_string()))?,
        );
    }
    if let Some(cloud) = &answers.cloud_copy {
        desired.push_str(
            &serde_yaml::to_string(&serde_json::json!({"cloud_copy":cloud}))
                .map_err(|error| SetupError::Internal(error.to_string()))?,
        );
    }
    if let Some(question) = &answers.work_style {
        desired.push_str(
            &serde_yaml::to_string(&serde_json::json!({"work_style":question}))
                .map_err(|error| SetupError::Internal(error.to_string()))?,
        );
    }
    Ok(desired)
}

fn approved_vector_scope(user_root: &Path) -> Vec<String> {
    let mut collection_ids = vec![USER_ROOT_COLLECTION_ID.to_owned()];
    let Ok(store) = RagStore::open(user_root) else {
        return collection_ids;
    };
    let Ok(registry) = store.load_registry() else {
        return collection_ids;
    };
    collection_ids.extend(
        registry
            .collections
            .into_iter()
            .filter(|collection| {
                collection.state == CollectionState::Attached
                    && collection.default_visibility == CollectionVisibility::Shared
                    && collection.collection_id != USER_ROOT_COLLECTION_ID
            })
            .map(|collection| collection.collection_id),
    );
    collection_ids.sort();
    collection_ids.dedup();
    collection_ids
}

fn vector_setup_request_digest(collection_ids: &[String]) -> Result<String, SetupError> {
    let bytes = serde_json::to_vec(&json!({
        "schema_version": 1,
        "feature": "vector-search",
        "collections": collection_ids,
        "excluded": ["project-private", "confidential", "newly-discovered"],
    }))
    .map_err(|error| {
        SetupError::Internal(format!("cannot serialize vector setup request: {error}"))
    })?;
    Ok(sha256_digest(&bytes))
}

fn execute_feature(arguments: &FeatureArguments) -> Result<ActionResult, SetupError> {
    let (existing, mut answers) = load_feature_answers(&arguments.root_cap)?;
    let language = load_operational_config(&arguments.root_cap)?
        .map_or(InterfaceLanguage::En, |config| config.interface_language);
    let now = feature_now_unix()?;
    let mut changed_paths = Vec::new();
    let mut prompt = None;
    let mut scope_collection_ids = Vec::new();
    let mut setup_request_digest = None;
    let mut question_required = false;
    let (code, message) = match arguments.action {
        FeatureAction::Status => (
            "hive.user-feature-status",
            "vector-search feature status inspected".to_owned(),
        ),
        FeatureAction::Claim if answers.vector_search.is_some() => (
            "hive.user-feature-already-answered",
            "vector-search onboarding question was already answered".to_owned(),
        ),
        FeatureAction::Claim if feature_claim_is_active(answers.question_claimed_at_unix, now) => (
            "hive.user-feature-question-already-claimed",
            "another session currently owns the vector-search onboarding question".to_owned(),
        ),
        FeatureAction::Claim => {
            answers.question_claimed_at_unix = Some(now);
            save_feature_answers(&arguments.root_cap, existing.as_deref(), &answers)?;
            changed_paths.push(USER_FEATURE_ANSWERS_RELATIVE.to_owned());
            question_required = true;
            (
                "hive.user-feature-question-claimed",
                "vector-search onboarding question claimed for this session".to_owned(),
            )
        }
        FeatureAction::Answer(answer) => {
            // This legacy command does not identify its input channel.
            answers.decision = None;
            answers.setup_operation = None;
            answers.vector_search = Some(answer);
            answers
                .introduced_in
                .get_or_insert_with(|| env!("CARGO_PKG_VERSION").to_owned());
            answers.answered_at_unix = Some(now);
            answers.question_claimed_at_unix = None;
            save_feature_answers(&arguments.root_cap, existing.as_deref(), &answers)?;
            changed_paths.push(USER_FEATURE_ANSWERS_RELATIVE.to_owned());
            resume_user_projection_after_feature_answer(&arguments.user_root, &arguments.root_cap)?;
            (
                "hive.user-feature-answer-saved",
                "vector-search feature answer saved".to_owned(),
            )
        }
        FeatureAction::Prompt => {
            if answers.vector_search != Some(VectorFeatureAnswer::Yes) {
                return Err(SetupError::Conflict(
                    "vector-search setup prompt requires a saved yes answer".to_owned(),
                ));
            }
            scope_collection_ids = approved_vector_scope(&arguments.user_root);
            let digest = vector_setup_request_digest(&scope_collection_ids)?;
            prompt = Some(vector_setup_prompt(
                language,
                &scope_collection_ids,
                &digest,
            ));
            setup_request_digest = Some(digest);
            (
                "hive.user-feature-prompt-ready",
                "vector-search setup prompt prepared".to_owned(),
            )
        }
    };
    let answer = answers.vector_search.map(|value| match value {
        VectorFeatureAnswer::Yes => "yes",
        VectorFeatureAnswer::No => "no",
    });
    Ok(ActionResult {
        schema_version: 1,
        action: "ManageHiveUserFeature",
        status: "success",
        exit_code: 0,
        code,
        message,
        changed_paths,
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "id":"vector-search",
            "answer":answer,
            "answered_at_unix":answers.answered_at_unix,
            "question_required":question_required,
            "question_pending":answer.is_none(),
            "question_claim_active":feature_claim_is_active(answers.question_claimed_at_unix, now),
            "prompt":prompt,
            "scope_collection_ids":scope_collection_ids,
            "setup_request_digest":setup_request_digest,
            "actual_runtime_or_index_state":"separate; inspect with hive knowledge vector status",
        })),
    })
}

fn resume_user_projection_after_feature_answer(
    user_root: &Path,
    root: &Dir,
) -> Result<(), SetupError> {
    let Some((config, resolved_skills)) = resolved_operational_skills(root)? else {
        return Ok(());
    };
    for host in &config.selected_hosts {
        // Saved preferences alone are not evidence that this host has a Hive installation.
        // Do not let answering a feature question activate an unrelated live host.
        let manifest = format!(".hive/install/{}.json", host.as_str());
        if super::user_install::read_user_setup_file(
            root,
            Path::new(&manifest),
            MAX_USER_SETUP_BYTES,
        )
        .map_err(SetupError::Conflict)?
        .is_none()
        {
            continue;
        }
        super::user_install::apply_configured_host(user_root, *host, &config, &resolved_skills)
            .map_err(host_setup_error)?;
    }
    Ok(())
}

/// A host the installer refused as a conflict stays one, so its help link explains conflicts.
fn host_setup_error(failure: super::user_install::HostFailure) -> SetupError {
    if failure.conflict {
        SetupError::Conflict(failure.into())
    } else {
        SetupError::Verification(failure.into())
    }
}

fn vector_setup_prompt(
    language: InterfaceLanguage,
    collection_ids: &[String],
    setup_request_digest: &str,
) -> String {
    let scope = collection_ids.join(", ");
    match language {
        InterfaceLanguage::En => format!("Set up Aigent Hive semantic search only for this fixed approved collection list: [{scope}]. Setup request digest: {setup_request_digest}. Do not inspect or include project-private, confidential, or newly discovered collections. First run the Hive vector preview, show its exact downloads, storage paths, Python requirement, and consent digest. If a supported existing Python is unavailable, explain the manual prerequisite and stop without changing my answer. If the preview is valid and still matches this request digest, use its exact consent digest to enable vector search, refresh existing knowledge, rebuild only the approved collections with resumable time limits, then verify semantic search, canonical citations, and FTS fallback. Do not install Python, use provider APIs or credentials, create a background service, or change canonical Markdown."),
        InterfaceLanguage::Ko => format!("다음 고정 승인 모음에만 Aigent Hive 의미 검색을 설정해줘: [{scope}]. 설정 요청 지문: {setup_request_digest}. 프로젝트 비공개·기밀·새로 발견한 모음은 읽거나 포함하지 마. 먼저 Hive 벡터 미리보기를 실행해 정확한 다운로드, 저장 경로, Python 조건, 동의 지문을 보여줘. 지원되는 기존 Python이 없으면 수동 준비 방법을 설명하고 내 답변은 바꾸지 말고 멈춰줘. 미리보기가 유효하고 이 설정 요청 지문과 일치하면 정확한 동의 지문으로 벡터 검색을 활성화하고, 기존 지식을 갱신한 뒤 승인된 모음만 시간 제한을 두고 재개 가능하게 생성해줘. 마지막으로 의미 검색, 정본 인용, FTS 대체 경로를 확인해줘. Python 자동 설치, 제공자 API·자격 증명 사용, 상시 서비스 생성, 정본 Markdown 변경은 하지 마."),
    }
}

fn run_describe(arguments: &[String]) -> ExitCode {
    if arguments
        .iter()
        .any(|value| matches!(value.as_str(), "--section" | "--question"))
    {
        return emit_action_result(
            &setup_engine::describe_section(arguments).unwrap_or_else(|error| failure(&error)),
        );
    }
    let valid = arguments.len() == 5
        && arguments.iter().any(|value| value == "--scope")
        && arguments.iter().any(|value| value == "user")
        && arguments.iter().any(|value| value == "--describe")
        && arguments.iter().any(|value| value == "--output")
        && arguments.iter().any(|value| value == "json");
    let result = if valid {
        describe_result().unwrap_or_else(|error| failure(&error))
    } else {
        failure(&SetupError::Input(
            "setup describe requires --scope user --describe --output json".to_owned(),
        ))
    };
    emit_action_result(&result)
}

fn describe_result() -> Result<ActionResult, SetupError> {
    let schema: JsonValue = serde_json::from_str(USER_SETUP_SCHEMA).map_err(|error| {
        SetupError::Internal(format!("invalid embedded user setup schema: {error}"))
    })?;
    let catalog: JsonValue = serde_yaml::from_str(USER_SETUP_CATALOG).map_err(|error| {
        SetupError::Internal(format!("invalid embedded user setup catalog: {error}"))
    })?;
    let questions = setup_engine::catalog()?.questions;
    let user_questions: Vec<_> = questions
        .iter()
        .filter(|question| question.scope == hive_core::preferences::PreferenceScope::User)
        .collect();
    let question_order: Vec<_> = user_questions.iter().map(|question| &question.id).collect();
    let sections: BTreeSet<_> = user_questions
        .iter()
        .map(|question| &question.section)
        .collect();
    let expedited_defaults = setup_engine::default_answers(Some(InterfaceLanguage::En));
    let mut example = expedited_defaults.clone();
    example["usage_monitor"]["threshold_remaining_percent"] =
        json!("<user-chosen-integer-0-to-99>");
    Ok(ActionResult {
        schema_version: 1,
        action: "DescribeHiveUserSetup",
        status: "success",
        exit_code: 0,
        code: "hive.user-setup-described",
        message: "user setup contract described".to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "user-setup-catalog",
            locator: "harness/user-setup/catalog.yml".to_owned(),
            digest: sha256_digest(USER_SETUP_CATALOG.as_bytes()),
        }],
        next_action: None,
        data: Some(json!({
            "contract_digest": sha256_digest(format!("{USER_SETUP_SCHEMA}\n{USER_SETUP_CATALOG}\n{}", setup_engine::QUESTIONS).as_bytes()),
            "schema": schema,
            "catalog": catalog,
            "answer_template": example,
            "answer_template_notice": "Usage blocking and interruption are off by default. In Custom setup, replace <user-chosen-integer-0-to-99> with the user's value before validation. Quick setup keeps 20% as an inactive threshold; new optional controls require an explicit choice.",
            "expedited_defaults": expedited_defaults,
            "question_order": question_order,
            "sections": sections,
        })),
    })
}

fn run_progress(arguments: &[String]) -> ExitCode {
    let result = parse_progress(arguments)
        .and_then(execute_progress)
        .unwrap_or_else(|error| failure(&error));
    emit_action_result(&result)
}

#[derive(Debug)]
enum ProgressAction {
    Save { step: String, answers: PathBuf },
    Status,
    Clear,
}

#[derive(Debug)]
struct ProgressArguments {
    action: ProgressAction,
    store: progress_store::ProgressStore,
}

fn parse_progress(arguments: &[String]) -> Result<ProgressArguments, SetupError> {
    let action = arguments.first().ok_or_else(|| {
        SetupError::Input("setup progress requires save, status, or clear".to_owned())
    })?;
    let mut scope = None;
    let mut target = None;
    let mut answers = None;
    let mut step = None;
    let mut output = None;
    let mut user_root = None;
    let mut index = 1;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        let value = arguments
            .get(index + 1)
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| SetupError::Input(format!("missing value for {option}")))?;
        let slot = match option {
            "--scope" => &mut scope,
            "--target" => &mut target,
            "--answers" | "--quick-answers" => &mut answers,
            "--step" => &mut step,
            "--output" => &mut output,
            "--user-root" => &mut user_root,
            _ => {
                return Err(SetupError::Input(format!(
                    "unknown setup progress option: {option}"
                )))
            }
        };
        if slot.replace(value.clone()).is_some() {
            return Err(SetupError::Input(format!("duplicate option: {option}")));
        }
        index += 2;
    }
    if !matches!(scope.as_deref(), Some("user" | "project"))
        || output.as_deref().is_some_and(|value| value != "json")
        || (scope.as_deref() == Some("project")) != target.is_some()
    {
        return Err(SetupError::Input(
            "setup progress requires --scope user or --scope project --target <dir>, and --output json".to_owned(),
        ));
    }
    let action = match action.as_str() {
        "save" => {
            let step = step.ok_or_else(|| {
                SetupError::Input("setup progress save requires --step".to_owned())
            })?;
            validate_progress_step(&step)?;
            ProgressAction::Save {
                step,
                answers: PathBuf::from(answers.ok_or_else(|| {
                    SetupError::Input(
                        "setup progress save requires --answers or --quick-answers".to_owned(),
                    )
                })?),
            }
        }
        "status" => {
            if answers.is_some() || step.is_some() {
                return Err(SetupError::Input(
                    "setup progress status accepts no --answers or --step".to_owned(),
                ));
            }
            ProgressAction::Status
        }
        "clear" => {
            if answers.is_some() || step.is_some() {
                return Err(SetupError::Input(
                    "setup progress clear accepts no --answers or --step".to_owned(),
                ));
            }
            ProgressAction::Clear
        }
        _ => {
            return Err(SetupError::Input(
                "setup progress requires save, status, or clear".to_owned(),
            ))
        }
    };
    let user_root = user_root.map_or_else(resolve_user_root, |value| Ok(PathBuf::from(value)))?;
    let store = progress_store::ProgressStore::open(&user_root, target.as_deref().map(Path::new))?;
    Ok(ProgressArguments { action, store })
}

fn execute_progress(arguments: ProgressArguments) -> Result<ActionResult, SetupError> {
    let store = arguments.store;
    if matches!(arguments.action, ProgressAction::Clear) {
        return clear_progress(&store);
    }
    let snapshot = store.load()?;
    let result = match arguments.action {
        ProgressAction::Save { step, answers } => {
            let answer_bytes = read_bounded_regular(&answers, MAX_ANSWERS_BYTES)?;
            let mut answers: JsonValue =
                serde_yaml::from_slice(&answer_bytes).map_err(|error| {
                    SetupError::Input(format!("invalid setup progress YAML: {error}"))
                })?;
            if store.binding.scope == hive_core::preferences::PreferenceScope::User {
                hive_core::usage_name_migration::user_setup(&mut answers);
            }
            let mut progress = if let Some(progress) = &snapshot.progress {
                progress.clone()
            } else {
                store.new_progress(step.clone(), answers.clone())?
            };
            progress.step = step;
            progress.answers = answers;
            store.save(&snapshot, &progress)?;
            progress_result(
                "SaveUserSetupProgress",
                "success",
                0,
                "hive.user-setup-progress-saved",
                "setup progress saved",
                vec![store.relative.to_string_lossy().into_owned()],
                Some(&progress),
            )
        }
        ProgressAction::Status => progress_result(
            "InspectUserSetupProgress",
            "success",
            0,
            "hive.user-setup-progress-status",
            "setup progress inspected",
            Vec::new(),
            snapshot.progress.as_ref(),
        ),
        ProgressAction::Clear => unreachable!("clear never loads progress"),
    };
    let mut result = result;
    if store.binding.scope == hive_core::preferences::PreferenceScope::Project {
        (result.action, result.code) = match result.code {
            "hive.user-setup-progress-saved" => (
                "SaveProjectSetupProgress",
                "hive.project-setup-progress-saved",
            ),
            "hive.user-setup-progress-cleared" => (
                "ClearProjectSetupProgress",
                "hive.project-setup-progress-cleared",
            ),
            _ => (
                "InspectProjectSetupProgress",
                "hive.project-setup-progress-status",
            ),
        };
    }
    if let Some(data) = result.data.as_mut() {
        data["binding"] = json!(store.binding);
        data["resume_ready"] = json!(snapshot
            .progress
            .as_ref()
            .is_none_or(|p| store.resume_ready(p)));
        data["quarantined"] = json!(snapshot.quarantined);
    }
    if !snapshot.quarantined.is_empty() {
        let fields: Vec<_> = snapshot
            .quarantined
            .iter()
            .map(|item| format!("{} `{}`", item.path, item.field))
            .collect();
        result.message = format!(
            "{}; damaged setup progress was set aside ({}) with a copy in {}",
            result.message,
            fields.join(", "),
            snapshot.quarantined[0].backup
        );
    }
    Ok(result)
}

/// Clear works on damaged progress: it backs up and removes the files without reading them
/// as progress (upgrade contract U8).
fn clear_progress(store: &progress_store::ProgressStore) -> Result<ActionResult, SetupError> {
    let (backup, changed) = store.clear_unchecked()?;
    let project = store.binding.scope == hive_core::preferences::PreferenceScope::Project;
    let mut result = progress_result(
        if project {
            "ClearProjectSetupProgress"
        } else {
            "ClearUserSetupProgress"
        },
        "success",
        0,
        if project {
            "hive.project-setup-progress-cleared"
        } else {
            "hive.user-setup-progress-cleared"
        },
        "setup progress cleared",
        changed,
        None,
    );
    if let Some(data) = result.data.as_mut() {
        data["binding"] = json!(store.binding);
        data["resume_ready"] = json!(true);
        data["backup"] = json!(backup);
    }
    Ok(result)
}

fn parse_progress_file(bytes: &[u8]) -> Result<UserSetupProgress, SetupError> {
    let mut progress: UserSetupProgress = serde_yaml::from_slice(bytes).map_err(|error| {
        SetupError::Verification(format!("invalid user setup progress: {error}"))
    })?;
    hive_core::usage_name_migration::user_setup(&mut progress.answers);
    progress.step = hive_core::usage_name_migration::question_id(&progress.step).to_owned();
    if progress.schema_version != 1 {
        return Err(SetupError::Verification(
            "unsupported user setup progress schema".to_owned(),
        ));
    }
    validate_progress_step(&progress.step)?;
    validate_progress_answers(&progress.answers)?;
    Ok(progress)
}

fn progress_result(
    action: &'static str,
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    message: &'static str,
    changed_paths: Vec<String>,
    progress: Option<&progress_store::SetupProgress>,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status,
        exit_code,
        code,
        message: message.to_owned(),
        changed_paths,
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({
            "pending": progress.is_some_and(|value| value.phase != progress_store::ProgressPhase::Complete),
            "step": progress.map(|value| value.step.as_str()),
            "answers": progress.map(|value| &value.answers),
            "operation_id": progress.map(|value| &value.operation_id),
            "phase": progress.map(|value| value.phase),
            "question_revision": progress.map(|value| value.question_revision),
        })),
    }
}

fn validate_progress_step(step: &str) -> Result<(), SetupError> {
    if step.is_empty()
        || step.len() > 80
        || !step
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(SetupError::Verification(
            "setup progress step must use lowercase letters, digits, or hyphens".to_owned(),
        ));
    }
    Ok(())
}

fn validate_progress_answers(answers: &JsonValue) -> Result<(), SetupError> {
    validate_progress_answers_for_scope(answers, hive_core::preferences::PreferenceScope::User)
}

fn validate_progress_answers_for_scope(
    answers: &JsonValue,
    scope: hive_core::preferences::PreferenceScope,
) -> Result<(), SetupError> {
    let object = answers.as_object().ok_or_else(|| {
        SetupError::Verification("setup progress answers must be a YAML object".to_owned())
    })?;
    let schema = match scope {
        hive_core::preferences::PreferenceScope::User => USER_SETUP_SCHEMA,
        hive_core::preferences::PreferenceScope::Project => {
            include_str!("../../../schemas/setup-answers.schema.json")
        }
    };
    let schema: JsonValue = serde_json::from_str(schema).map_err(|error| {
        SetupError::Internal(format!("invalid embedded answer schema: {error}"))
    })?;
    let properties = schema["properties"]
        .as_object()
        .ok_or_else(|| SetupError::Internal("answer schema has no properties".to_owned()))?;
    if object.keys().any(|key| !properties.contains_key(key)) {
        return Err(SetupError::Verification(
            "setup progress contains an unknown setting".to_owned(),
        ));
    }
    let mut inspected = answers.clone();
    if scope == hive_core::preferences::PreferenceScope::Project {
        if let Some(skills) = inspected["approved_optional_skills"].as_array_mut() {
            for skill in skills {
                if skill["source"].as_str().is_some_and(public_skill_source) {
                    // The original URL remains in the approval. Only this secret scan omits it.
                    skill["source"] = JsonValue::Null;
                }
            }
        }
    }
    if progress_contains_secret(&inspected) {
        return Err(SetupError::Verification(
            "user setup progress cannot contain a webhook URL, token, or secret".to_owned(),
        ));
    }
    Ok(())
}

fn public_skill_source(value: &str) -> bool {
    let Ok(uri) = value.parse::<ureq::http::Uri>() else {
        return false;
    };
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri
            .authority()
            .is_some_and(|authority| !authority.as_str().contains('@'))
        && uri.query().is_none()
        && !value.contains('#')
        && !value.to_ascii_lowercase().contains("webhook")
}

fn progress_contains_secret(value: &JsonValue) -> bool {
    match value {
        JsonValue::Object(object) => object.iter().any(|(key, value)| {
            let normalized = key.to_ascii_lowercase();
            normalized.contains("token")
                || normalized.contains("secret")
                || (normalized == "webhook_url"
                    || (normalized == "url" && key != "webhook_url_env"))
                || progress_contains_secret(value)
        }),
        JsonValue::Array(values) => values.iter().any(progress_contains_secret),
        JsonValue::String(value) => {
            value.starts_with("https://")
                || value.starts_with("http://")
                || hive_core::discord_decision::plausible_bot_token(value.trim())
        }
        _ => false,
    }
}

fn parse(arguments: &[String]) -> Result<Arguments, SetupError> {
    let mut scope = None;
    let mut answers = None;
    let mut mode = None;
    let mut output = None;
    let mut user_root = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--dry-run" if mode.is_none() => {
                mode = Some(SetupMode::DryRun);
                index += 1;
            }
            "--apply" if mode.is_none() => {
                mode = Some(SetupMode::Apply);
                index += 1;
            }
            "--validate" if mode.is_none() => {
                mode = Some(SetupMode::Validate);
                index += 1;
            }
            "--dry-run" | "--apply" | "--validate" => {
                return Err(SetupError::Input(
                    "choose exactly one of --dry-run, --apply, or --validate".to_owned(),
                ));
            }
            option @ ("--scope" | "--answers" | "--quick-answers" | "--output" | "--user-root") => {
                let value = arguments
                    .get(index + 1)
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| SetupError::Input(format!("missing value for {option}")))?;
                let slot = match option {
                    "--scope" => &mut scope,
                    "--answers" | "--quick-answers" => &mut answers,
                    "--output" => &mut output,
                    "--user-root" => &mut user_root,
                    _ => unreachable!(),
                };
                if slot.replace(value.clone()).is_some() {
                    return Err(SetupError::Input(format!("duplicate option: {option}")));
                }
                index += 2;
            }
            option => return Err(SetupError::Input(format!("unknown setup option: {option}"))),
        }
    }
    if scope.as_deref() != Some("user") {
        return Err(SetupError::Input(
            "user setup requires --scope user".to_owned(),
        ));
    }
    if output.as_deref().is_some_and(|value| value != "json") {
        return Err(SetupError::Input(
            "user setup requires --output json".to_owned(),
        ));
    }
    let requested_user_root =
        user_root.map_or_else(resolve_user_root, |value| Ok(PathBuf::from(value)))?;
    let (user_root, root_cap) =
        super::user_install::open_canonical_user_root_for_setup(&requested_user_root)
            .map_err(SetupError::Conflict)?;
    Ok(Arguments {
        answers: PathBuf::from(
            answers.ok_or_else(|| SetupError::Input("missing --answers".to_owned()))?,
        ),
        mode: mode
            .ok_or_else(|| SetupError::Input("choose exactly one user setup mode".to_owned()))?,
        user_root,
        root_cap,
    })
}

#[cfg(not(test))]
fn resolve_user_root() -> Result<PathBuf, SetupError> {
    let value = if cfg!(windows) {
        env::var_os("USERPROFILE")
    } else {
        env::var_os("HOME")
    }
    .ok_or_else(|| SetupError::Input("cannot resolve the user home directory".to_owned()))?;
    Ok(PathBuf::from(value))
}

/// Unit tests share the disposable user root, never the real user folder (OV170-091).
#[cfg(test)]
#[allow(clippy::unnecessary_wraps)] // same signature as the real lookup
fn resolve_user_root() -> Result<PathBuf, SetupError> {
    Ok(crate::user_install::unit_test_user_root())
}

#[cfg(test)]
fn execute(arguments: &Arguments) -> Result<ActionResult, SetupError> {
    setup_engine::execute_file(arguments, &setup_engine::FileOptions::default())
}

#[derive(Clone, Copy)]
enum SetupBase<'a> {
    Current,
    /// Post-apply validation in the same operation. The listed hosts were already isolated
    /// as unverified by that apply (OV170-068), so their failed validation is not new.
    AfterApply(&'a [SelectedHost]),
    Expected(Option<&'a [u8]>),
    Bound {
        expected: Option<&'a [u8]>,
        progress: &'a progress_store::SetupProgress,
    },
}

/// Answers written before a cloud connection, or on another computer, neither end nor invent
/// it: only `hive knowledge cloud` holds the key that belongs to it.
fn keep_cloud_connection(existing: Option<&[u8]>, config: &mut UserSetupConfig) {
    config.wiki.cloud = existing
        .and_then(|bytes| parse_and_validate_installed_config(bytes).ok())
        .and_then(|installed| installed.wiki.cloud)
        .filter(|_| config.wiki.backend == WikiBackend::Markdown);
}

#[allow(clippy::too_many_lines)]
fn execute_answers(
    arguments: &Arguments,
    answer_bytes: &[u8],
    expected_config: SetupBase<'_>,
) -> Result<ActionResult, SetupError> {
    let relative = Path::new(USER_SETUP_RELATIVE);
    let existing = super::user_install::read_user_setup_file(
        &arguments.root_cap,
        relative,
        MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?;
    let expected = match expected_config {
        SetupBase::Expected(expected) | SetupBase::Bound { expected, .. } => Some(expected),
        SetupBase::Current | SetupBase::AfterApply(_) => None,
    };
    if expected.is_some_and(|expected| expected != existing.as_deref()) {
        return Err(SetupError::Conflict(
            "settings changed after the setup preview".to_owned(),
        ));
    }
    // Answers that are the installed setup itself bring nothing new: they are read the way an
    // installed setup is, so an older valid setup (for example 0.8.0 `skills.mode: all` without
    // `usage_monitor.threshold_remaining_percent`) is never refused for its own bytes (#407 defect 12).
    let installed_answers = existing.as_deref() == Some(answer_bytes);
    let mut config = if installed_answers {
        parse_and_validate_installed_config(answer_bytes)?
    } else {
        parse_and_validate_config(answer_bytes)?
    };
    keep_cloud_connection(existing.as_deref(), &mut config);
    validate_registered_project_overrides(&config, &arguments.user_root)?;
    validate_backup_folder(
        &config,
        &arguments.user_root,
        arguments.mode == SetupMode::Apply,
    )?;
    let catalog = parse_and_validate_catalog()?;
    let resolved_skills = resolve_skills(&config, &catalog)?;
    let desired = canonical_config(&config)?;
    if let SetupBase::Bound { progress, .. } = expected_config {
        let store = progress_store::ProgressStore::open(&arguments.user_root, None)?;
        if store.load()?.progress.as_ref() != Some(progress) || !store.questions_match(progress) {
            return Err(SetupError::Conflict(
                "setup operation changed before activation".into(),
            ));
        }
        projection_journal::preflight(&arguments.root_cap, &store, progress)?;
    }
    let before_state = detect_state(&arguments.root_cap)?;
    let changed = existing.as_deref() != Some(desired.as_slice());
    let removed = host_deselections(existing.as_deref(), &config)?;
    if arguments.mode == SetupMode::Apply
        && !removed.is_empty()
        && !matches!(expected_config, SetupBase::Bound { .. })
    {
        return Err(SetupError::Conflict(
            "host deselection requires the common confirmed setup journal".into(),
        ));
    }

    match arguments.mode {
        SetupMode::DryRun => {
            let deactivations =
                super::user_install::deactivation::preview(&arguments.user_root, &removed)
                    .map_err(SetupError::Verification)?;
            let projection =
                plan_user_projection(&arguments.root_cap, &config, &resolved_skills, &desired)?;
            let mut changed_paths = projection.changed_paths;
            let mut unverified_hosts = Vec::new();
            for host in &config.selected_hosts {
                match super::user_install::preview_configured_host(
                    &arguments.user_root,
                    *host,
                    &config,
                    &resolved_skills,
                ) {
                    Ok(result) => changed_paths.extend(result.changed_paths),
                    // OV170-068: a preview changes nothing, so an unusable host is previewed
                    // as unverified instead of failing. OV170-085: that includes a host whose
                    // earlier transaction is still open; the apply recovers or isolates it.
                    Err(error) => {
                        unverified_hosts
                            .push((*host, host_failure_reason(&arguments.user_root, &error)));
                    }
                }
            }
            if !config.selected_hosts.is_empty()
                && unverified_hosts.len() == config.selected_hosts.len()
            {
                let (host, reason) = &unverified_hosts[0];
                return Err(SetupError::Verification(format!(
                    "{} host preview failed after user setup validation: {reason}",
                    host.as_str()
                )));
            }
            if changed {
                changed_paths.push(USER_SETUP_RELATIVE.to_owned());
            }
            changed_paths.sort();
            changed_paths.dedup();
            let mut result = success(
                arguments,
                &config,
                &resolved_skills,
                before_state,
                changed_paths,
                "hive.user-setup-dry-run-complete",
                (
                    "Hive 전역 설정 미리 보기 완료. 바뀐 것은 없음",
                    "user setup dry run completed",
                ),
                answer_bytes,
                &desired,
                &projection.reports,
            );
            if let Some(data) = result.data.as_mut() {
                data["host_deactivations"] = json!(deactivations);
            }
            mark_unverified_hosts(&mut result, &unverified_hosts);
            Ok(result)
        }
        SetupMode::Validate => {
            let installed = existing.ok_or_else(|| {
                SetupError::Verification("user setup is required before validation".to_owned())
            })?;
            let installed_config =
                parse_and_validate_installed_config(&installed).map_err(|error| {
                    SetupError::Verification(format!(
                        "installed user setup config is invalid: {}",
                        error.message()
                    ))
                })?;
            if installed_config != config {
                return Err(SetupError::Verification(
                    "installed user setup differs from the supplied answers".to_owned(),
                ));
            }
            validate_user_projection(&arguments.root_cap, &config, &resolved_skills, &installed)?;
            let isolated = match expected_config {
                SetupBase::AfterApply(hosts) => hosts,
                _ => &[],
            };
            let mut unverified_hosts = Vec::new();
            let pending = super::user_install::pending_host::pending(&arguments.user_root);
            for host in &config.selected_hosts {
                // Skipped by this or an earlier update (no program, or it held its files open):
                // its refresh is pending and recorded, not a failed check.
                if let Some((_, reason)) = pending.iter().find(|(known, _)| known == host) {
                    unverified_hosts.push((*host, reason.clone()));
                    continue;
                }
                match super::user_install::validate_configured_host(
                    &arguments.user_root,
                    *host,
                    &config,
                    &resolved_skills,
                ) {
                    Ok(_) => {}
                    Err(error)
                        if skippable_unresponsive_host(&arguments.user_root, *host, &error)
                            || isolated.contains(host) =>
                    {
                        unverified_hosts
                            .push((*host, host_failure_reason(&arguments.user_root, &error)));
                    }
                    Err(error) => {
                        return Err(SetupError::Verification(format!(
                            "{} host validation failed: {error}",
                            host.as_str()
                        )));
                    }
                }
            }
            let mut result = success(
                arguments,
                &config,
                &resolved_skills,
                UserSetupState::Operational,
                Vec::new(),
                "hive.user-setup-valid",
                (
                    "설치된 Hive 전역 설정에 문제가 없음",
                    "installed user setup is valid",
                ),
                answer_bytes,
                &desired,
                &[],
            );
            mark_unverified_hosts(&mut result, &unverified_hosts);
            Ok(result)
        }
        SetupMode::Apply => {
            super::user_install::knowledge_files::clear(&arguments.root_cap, Some(&config.wiki))
                .map_err(SetupError::Conflict)?;
            let mut host_changed_paths = Vec::new();
            let mut activated_hosts = Vec::new();
            let mut unverified_hosts = Vec::new();
            let mut apply_failed = false;
            let mut conflicts = Vec::new();
            let mut skipped = Vec::new();
            let was_pending: Vec<SelectedHost> =
                super::user_install::pending_host::pending(&arguments.user_root)
                    .into_iter()
                    .map(|(host, _)| host)
                    .collect();
            for host in &config.selected_hosts {
                // A host an earlier update skipped: put its set-aside Hive copy back first, so
                // its ownership record matches again and this run refreshes it. Then, as an
                // install does, put deleted Hive files back and list the files the user changed.
                let settled =
                    super::user_install::pending_host::restore(&arguments.user_root, *host)
                        .and_then(|()| {
                            super::user_install::settle_restored_host(&arguments.user_root, *host)
                        });
                if let Err(error) = settled {
                    let held = held_by_app(&arguments.user_root, *host, &error);
                    // For any other host, the activation below meets the same problem and
                    // reports it as its failure.
                    if held || was_pending.contains(host) {
                        if held {
                            skipped.push(*host);
                        }
                        unverified_hosts.push((
                            *host,
                            failure_reason_of(&arguments.user_root, *host, &error),
                        ));
                        continue;
                    }
                }
                if matches!(expected_config, SetupBase::Bound { .. }) {
                    match super::user_install::validate_configured_host(
                        &arguments.user_root,
                        *host,
                        &config,
                        &resolved_skills,
                    ) {
                        Ok(_) => {
                            super::user_install::pending_host::record_package(
                                &arguments.root_cap,
                                host.as_str(),
                            );
                            let _ = super::user_install::pending_host::clear(
                                &arguments.user_root,
                                *host,
                            );
                            continue;
                        }
                        Err(error)
                            if skippable_unresponsive_host(&arguments.user_root, *host, &error) =>
                        {
                            // OV170-260: recorded like the other skipped hosts, so the next
                            // update retries it and the user can still see it later.
                            skipped.push(*host);
                            unverified_hosts
                                .push((*host, host_failure_reason(&arguments.user_root, &error)));
                            continue;
                        }
                        Err(_) => {}
                    }
                }
                match super::user_install::apply_configured_host(
                    &arguments.user_root,
                    *host,
                    &config,
                    &resolved_skills,
                ) {
                    Ok(result) => {
                        host_changed_paths.extend(result.changed_paths);
                        activated_hosts.push(*host);
                        if super::user_install::pending_host::clear(&arguments.user_root, *host)
                            .unwrap_or(false)
                        {
                            errln!(
                                "{} refreshed: the refresh an earlier update left pending is done.",
                                host.as_str()
                            );
                        }
                    }
                    // A removed host app (Hive was installed for it before): the update
                    // finishes without it, reported unverified. A host never installed and
                    // without a program is not removed: that stays a failure below.
                    Err(primary) if super::user_install::is_missing_host_executable(&primary) => {
                        if super::user_install::pending_host::was_installed(
                            &arguments.user_root,
                            *host,
                        ) {
                            skipped.push(*host);
                        } else {
                            apply_failed = true;
                        }
                        unverified_hosts
                            .push((*host, host_failure_reason(&arguments.user_root, &primary)));
                    }
                    Err(primary) => match isolate_failed_host(&arguments.user_root, *host) {
                        // OV170-068: this host is back where it was; finish the others. A host
                        // app holding its own folder open only needs closing: the update
                        // finishes without it (its files as they were) and says so.
                        Ok(()) => {
                            if primary.conflict {
                                conflicts.push(*host);
                            }
                            if held_by_app(&arguments.user_root, *host, &primary) {
                                skipped.push(*host);
                            } else {
                                apply_failed = true;
                                if super::user_install::is_unresponsive_host_probe(&primary)
                                    && super::user_install::pending_host::was_installed(
                                        &arguments.user_root,
                                        *host,
                                    )
                                {
                                    skipped.push(*host);
                                }
                            }
                            unverified_hosts.push((
                                *host,
                                failure_reason_of(&arguments.user_root, *host, &primary),
                            ));
                        }
                        // OV170-340: an open app also stops the recovery. Its transaction stays
                        // open, and the refresh after the app closed finishes it first.
                        Err(risk)
                            if held_by_app(&arguments.user_root, *host, &primary)
                                || held_by_app(&arguments.user_root, *host, &risk) =>
                        {
                            skipped.push(*host);
                            unverified_hosts.push((*host, HOST_FOLDER_LOCKED.to_owned()));
                        }
                        // OV170-085: recovery of this host failed but preserved its external
                        // state and its own transaction, which stays open for the next update.
                        // The other hosts do not depend on it, so they still finish.
                        Err(risk) => {
                            apply_failed = true;
                            unverified_hosts.push((
                                *host,
                                host_failure_reason(
                                    &arguments.user_root,
                                    &format!("{}; {risk}", &*primary),
                                ),
                            ));
                        }
                    },
                }
            }
            // #407 defect 15: a pending host whose set-aside copy was put back above but that
            // still was not refreshed is parked again, so its older copy never stays live.
            skipped = hosts_to_park(&skipped, &unverified_hosts, &was_pending);
            if apply_failed && unverified_hosts.len() == config.selected_hosts.len() {
                // Nothing to isolate from: no selected host is usable, so the update did not
                // complete. Every host is back where it was or keeps its own open transaction.
                for host in &skipped {
                    if let Some((_, reason)) =
                        unverified_hosts.iter().find(|(known, _)| known == host)
                    {
                        let hint = retry_hint(&unverified_hosts, host.as_str());
                        let _ = super::user_install::pending_host::park(
                            &arguments.user_root,
                            *host,
                            reason,
                            &hint,
                        );
                    }
                }
                let (host, reason) = &unverified_hosts[0];
                let message = format!(
                    "no selected host could be updated; {} host activation failed after user setup validation: {reason}",
                    host.as_str()
                );
                return Err(if conflicts.contains(host) {
                    SetupError::Conflict(message)
                } else {
                    SetupError::Verification(message)
                });
            }
            let projection = apply_setup_projection(
                arguments,
                expected_config,
                &config,
                &resolved_skills,
                &desired,
            )
            .map_err(|primary| {
                match rollback_activated_hosts(&arguments.user_root, &activated_hosts) {
                    Ok(()) => primary,
                    Err(error) => SetupError::Conflict(format!(
                        "{}; host rollback failed: {error}",
                        primary.message()
                    )),
                }
            })?;
            if changed {
                if let Err(primary) = super::user_install::replace_user_setup_file(
                    &arguments.root_cap,
                    relative,
                    existing.as_deref(),
                    Some(&desired),
                ) {
                    let host_rollback =
                        rollback_activated_hosts(&arguments.user_root, &activated_hosts);
                    let projection_rollback =
                        rollback_user_projection(&arguments.root_cap, &projection);
                    if let Err(rollback) = host_rollback {
                        return Err(SetupError::Conflict(format!(
                            "setup activation failed ({primary}); host rollback also failed ({rollback})"
                        )));
                    }
                    if let Err(rollback) = projection_rollback {
                        return Err(SetupError::Conflict(format!(
                            "setup activation failed ({primary}); user projection rollback also failed ({rollback})"
                        )));
                    }
                    return Err(SetupError::Conflict(format!(
                        "setup activation failed: {primary}"
                    )));
                }
            }
            let retired_legacy_review = finish_applied_setup(
                &arguments.root_cap,
                &arguments.user_root,
                existing.as_deref(),
                &desired,
                changed,
                &activated_hosts,
                &projection,
                || {
                    let installed =
                        load_operational_config(&arguments.root_cap)?.ok_or_else(|| {
                            SetupError::Verification(
                                "user setup did not become operational after apply".to_owned(),
                            )
                        })?;
                    if installed != config {
                        return Err(SetupError::Verification(
                            "applied user setup failed byte validation".to_owned(),
                        ));
                    }
                    remove_completed_legacy_setup_review(&arguments.root_cap)
                },
            )?;
            if retired_legacy_review {
                host_changed_paths.push(LEGACY_USER_SETUP_REVIEW_RELATIVE.to_owned());
            }
            refresh_catalog_after_wiki_on(&arguments.user_root, existing.as_deref(), &config);
            if changed {
                host_changed_paths.push(USER_SETUP_RELATIVE.to_owned());
            }
            host_changed_paths.extend(projection.changed_paths);
            host_changed_paths.sort();
            host_changed_paths.dedup();
            let mut result = success(
                arguments,
                &config,
                &resolved_skills,
                UserSetupState::Operational,
                host_changed_paths,
                "hive.user-setup-complete",
                ("Hive 전역 설정 적용 완료", "user setup completed"),
                answer_bytes,
                &desired,
                &projection.reports,
            );
            mark_unverified_hosts(&mut result, &unverified_hosts);
            park_skipped_hosts(&arguments.user_root, &mut result, &skipped);
            // #407 defect 16: the user level of this version is now set up, so a recorded
            // unfinished update of this version (or an older one) is over.
            crate::update_help::clear(&arguments.user_root);
            super::user_install::knowledge_files::attach_step(
                config.interface_language == InterfaceLanguage::Ko,
                &mut result,
            );
            Ok(result)
        }
    }
}

/// The hosts to park after an update: the ones it skipped, plus every host that was already
/// pending before it and is still unverified (its set-aside copy was put back for the refresh).
fn hosts_to_park(
    skipped: &[SelectedHost],
    unverified: &[(SelectedHost, String)],
    was_pending: &[SelectedHost],
) -> Vec<SelectedHost> {
    let mut hosts = skipped.to_vec();
    for (host, _) in unverified {
        if was_pending.contains(host) && !hosts.contains(host) {
            hosts.push(*host);
        }
    }
    hosts
}

/// Hosts this update skipped (no program, or the app held its own files open) keep an older
/// Hive plugin copy. Record each one as pending (reason and next step) and, where its app does
/// not read it, set the older copy aside; the next `hive update` or ordinary command refreshes
/// it. The result names the pending record.
fn park_skipped_hosts(user_root: &Path, result: &mut ActionResult, skipped: &[SelectedHost]) {
    if skipped.is_empty() {
        return;
    }
    let reasons = unverified_hosts(result);
    let hint = result.next_action.clone().unwrap_or_default();
    let mut pending = serde_json::Map::new();
    for host in skipped {
        let reason = reasons
            .iter()
            .find(|(known, _)| known == host)
            .map_or_else(String::new, |(_, reason)| reason.clone());
        let entry = match super::user_install::pending_host::park(user_root, *host, &reason, &hint)
        {
            Ok(_) => super::user_install::pending_host::report(user_root)
                .remove(host.as_str())
                .unwrap_or_default(),
            Err(error) => json!({"reason":reason,"next":hint,"marker_error":error}),
        };
        pending.insert(host.as_str().to_owned(), entry);
    }
    let data = result.data.get_or_insert_with(|| json!({}));
    data["pending_host_refresh"] = JsonValue::Object(pending);
}

pub(crate) fn markdown_wiki_on(wiki: &WikiPreferences) -> bool {
    wiki.enabled && wiki.backend == WikiBackend::Markdown
}

/// The project catalog is skipped while the Markdown global Wiki is off
/// (`project_catalog::catalog_available` explains why). When this setup turns it on, every
/// project already in the project registry gets its catalog entry and card now instead of at
/// its next project setup. Best effort: the catalog is derived and never fails the setup.
/// Returns whether the catalog refresh ran.
pub(crate) fn refresh_catalog_after_wiki_on(
    user_root: &Path,
    prior: Option<&[u8]>,
    config: &UserSetupConfig,
) -> bool {
    let was_on = prior
        .and_then(|bytes| parse_and_validate_installed_config(bytes).ok())
        .is_some_and(|prior| markdown_wiki_on(&prior.wiki));
    if was_on || !markdown_wiki_on(&config.wiki) {
        return false;
    }
    let _ = crate::project_catalog::refresh_all(user_root);
    true
}

/// Why an update skipped a host, read back from its recorded reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SkipKind {
    Unresponsive,
    Locked,
    Missing,
    Other,
}

pub(crate) fn skip_kind(reason: &str) -> SkipKind {
    if reason == HOST_UNRESPONSIVE {
        SkipKind::Unresponsive
    } else if reason == HOST_FOLDER_LOCKED {
        SkipKind::Locked
    } else if super::user_install::is_missing_host_executable(reason) {
        SkipKind::Missing
    } else {
        SkipKind::Other
    }
}

/// A host CLI that never answers a read-only probe must not block the other hosts.
/// Skip it only while it has no open Hive transaction, so nothing of it changed.
fn skippable_unresponsive_host(user_root: &Path, host: SelectedHost, message: &str) -> bool {
    super::user_install::is_unresponsive_host_probe(message)
        && super::user_install::configured_host_has_open_transaction(user_root, host) == Ok(false)
}

/// OV170-068: decide whether one failed host can stay behind as unverified.
///
/// A failed host apply already rolls itself back and closes its transaction. Only a host whose
/// own transaction is still open is recovered, through that journal. A host without an open
/// transaction is never "recovered": recovery would restore its last backup and could remove
/// the user's earlier working install. `Err` means this host's transaction stays open with its
/// external state preserved; the caller keeps the host unverified and finishes the others.
/// The next ordinary command after an update skipped a host (pending record) refreshes that
/// host once it is usable again: its program is found and it no longer holds its files open.
/// Success clears the record and says so; a failure leaves the host as it was and keeps the
/// record for the next try. While another command installs or sets up, nothing is tried: two
/// writers of one host would undo each other's files (OV170-328).
pub(crate) fn retry_pending_hosts(user_root: &Path) {
    use super::user_install::pending_host;
    if pending_host::pending(user_root).is_empty()
        && !pending_host::marker_write_was_cut_off(user_root)
    {
        return;
    }
    let Ok((_, root)) = super::user_install::open_canonical_user_root_for_setup(user_root) else {
        return;
    };
    let Ok(_lease) = super::user_install::setup_lock::try_lock(&root) else {
        return;
    };
    // Read again under the lock: the command that held it may have refreshed the host.
    let _ = pending_host::restore_marker(user_root);
    let pending = pending_host::pending(user_root);
    let Ok(Some((config, resolved))) = resolved_operational_skills(&root) else {
        return;
    };
    for (host, reason) in pending {
        if !config.selected_hosts.contains(&host) {
            let _ = pending_host::restore(user_root, host);
            let _ = pending_host::clear(user_root, host);
            continue;
        }
        if !pending_host::executable_available(host) || pending_host::stage_locked(user_root, host)
        {
            continue;
        }
        if skip_kind(&reason) == SkipKind::Unresponsive
            && !pending_host::claim_daily_retry(user_root, host)
        {
            continue;
        }
        if pending_host::restore(user_root, host)
            .and_then(|()| super::user_install::settle_restored_host(user_root, host))
            .is_err()
        {
            continue;
        }
        match super::user_install::apply_configured_host(user_root, host, &config, &resolved) {
            Ok(_) => {
                if pending_host::clear(user_root, host).unwrap_or(false) {
                    errln!(
                        "{} refreshed: the refresh an earlier update left pending is done.",
                        host.as_str()
                    );
                }
            }
            Err(error) => {
                let _ = isolate_failed_host(user_root, host);
                let reason = failure_reason_of(user_root, host, &error);
                let hint = retry_hint(&[(host, reason.clone())], host.as_str());
                let _ = pending_host::park(user_root, host, &reason, &hint);
            }
        }
    }
}

fn isolate_failed_host(user_root: &Path, host: SelectedHost) -> Result<(), String> {
    isolate_failed_host_using(
        host,
        || super::user_install::configured_host_has_open_transaction(user_root, host),
        || super::user_install::recover_configured_host(user_root, host).map(|_| ()),
    )
}

fn isolate_failed_host_using(
    host: SelectedHost,
    mut open_transaction: impl FnMut() -> Result<bool, String>,
    recover: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let name = host.as_str();
    match open_transaction() {
        Ok(false) => return Ok(()),
        Ok(true) => {}
        Err(error) => return Err(format!("{name} transaction state is unreadable: {error}")),
    }
    recover().map_err(|error| format!("{name} recovery also failed: {error}"))?;
    match open_transaction() {
        Ok(false) => Ok(()),
        Ok(true) => Err(format!("{name} transaction stays open after recovery")),
        Err(error) => Err(format!(
            "{name} transaction state is unreadable after recovery: {error}"
        )),
    }
}

/// A short, single-line reason for one unverified host. The host error already avoids
/// secrets; the user root is replaced so the report names no local path.
pub(crate) fn host_failure_reason(user_root: &Path, error: &str) -> String {
    const LIMIT: usize = 240;
    if super::user_install::is_unresponsive_host_probe(error) {
        return HOST_UNRESPONSIVE.to_owned();
    }
    if host_folder_locked(error) {
        return HOST_FOLDER_LOCKED.to_owned();
    }
    let root = user_root.display().to_string();
    let mut reason = error.lines().next().unwrap_or_default().trim().to_owned();
    for spelling in [root.clone(), root.replace('\\', "/")] {
        if !spelling.is_empty() {
            reason = reason.replace(&spelling, "<user-root>");
        }
    }
    if reason.len() > LIMIT {
        let mut end = LIMIT;
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        reason.truncate(end);
        reason.push_str("...");
    }
    if reason.is_empty() {
        "its update or check failed".to_owned()
    } else {
        reason
    }
}

/// [`host_failure_reason`] for a failure that may come from `host`'s open app.
fn failure_reason_of(user_root: &Path, host: SelectedHost, error: &str) -> String {
    if held_by_app(user_root, host, error) {
        return HOST_FOLDER_LOCKED.to_owned();
    }
    host_failure_reason(user_root, error)
}

/// Records a host whose app holds its files open before anything of it changes, with the same
/// reason and next step as a host whose install met the open app.
pub(crate) fn park_held_host(user_root: &Path, host: SelectedHost) -> Result<(), String> {
    let reason = HOST_FOLDER_LOCKED.to_owned();
    let hint = retry_hint(&[(host, reason.clone())], host.as_str());
    super::user_install::pending_host::park(user_root, host, &reason, &hint).map(|_| ())
}

fn unverified_warning(names: &str, korean: bool) -> String {
    either(
        korean,
        format!(". 이번 실행에서 갱신하거나 확인하지 못해 미확인으로 남은 앱: {names}"),
        format!("; {names} could not be updated or checked in this run and stays unverified"),
    )
}

/// Add or merge unverified hosts while keeping exactly one warning in the message.
pub(crate) fn mark_unverified_hosts(result: &mut ActionResult, hosts: &[(SelectedHost, String)]) {
    if hosts.is_empty() {
        return;
    }
    // The warning continues the message, so it keeps the message's language.
    let korean = crate::human_output::has_hangul(&result.message);
    let mut merged = unverified_hosts(result);
    let previous = merged
        .iter()
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    for (host, reason) in hosts {
        if !merged.iter().any(|(known, _)| known == host) {
            merged.push((*host, reason.clone()));
        }
    }
    if !previous.is_empty() {
        if let Some(base) = result
            .message
            .strip_suffix(&unverified_warning(&previous, korean))
        {
            result.message = base.to_owned();
        }
    }
    let names = merged
        .iter()
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    result.message = format!("{}{}", result.message, unverified_warning(&names, korean));
    result.next_action = Some(retry_hint_in(&merged, &names, korean));
    let data = result.data.get_or_insert_with(|| json!({}));
    data["unverified_hosts"] = json!(merged.iter().map(|(host, _)| *host).collect::<Vec<_>>());
    data["unverified_reasons"] = json!(merged
        .iter()
        .map(|(host, reason)| (host.as_str().to_owned(), json!(reason)))
        .collect::<serde_json::Map<_, _>>());
}

/// A host failure caused by the host app holding its own files open: a classified host command
/// (`reason=host-folder-locked`), or Hive's own read or write of a host file refused because
/// another process holds it (the shared list in `user_install`).
pub(crate) fn host_folder_locked(error: &str) -> bool {
    error.contains("reason=host-folder-locked") || crate::user_install::file_locked_or_busy(error)
}

const HOST_UNRESPONSIVE: &str = "its read-only state check gave no readable answer in time";

pub(crate) const HOST_FOLDER_LOCKED: &str =
    "host-folder-locked: the host app held its own files open (Access is denied or in use)";

/// The next step for unverified hosts. A host app that holds its own folder open (Windows
/// `Access is denied`, such as Antigravity while it runs during `agy plugin install`) only needs
/// to be closed: Hive already restored that host's files, so the retry starts from where it was.
pub(crate) fn retry_hint(hosts: &[(SelectedHost, String)], names: &str) -> String {
    retry_hint_in(hosts, names, false)
}

fn retry_hint_in(hosts: &[(SelectedHost, String)], names: &str, korean: bool) -> String {
    let locked = hosts
        .iter()
        .filter(|(_, reason)| reason == HOST_FOLDER_LOCKED)
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>();
    let missing = hosts
        .iter()
        .filter(|(_, reason)| super::user_install::is_missing_host_executable(reason))
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>();
    if locked.is_empty() && !missing.is_empty() {
        let missing = missing.join(", ");
        return either(
            korean,
            format!("프로그램을 찾지 못한 {missing} 다시 설치하기(Hive 플러그인은 다음 명령 때 갱신됨). 그 뒤 `hive update`를 한 번 더 실행해 {names} 확인하기"),
            format!("reinstall {missing} (its program was not found; Hive refreshes its plugin on the next command), then run `hive update` once more to verify {names}"),
        );
    }
    if locked.is_empty() {
        return either(
            korean,
            format!("{names} 앱이 상태 확인에 다시 답하면 `hive update`를 한 번 더 실행해 확인하기"),
            format!("when {names} answers its state check again, run `hive update` once more to verify it"),
        );
    }
    let locked = locked.join(", ");
    either(
        korean,
        format!("{locked} 앱을 닫기(reason=host-folder-locked: 앱이 자기 파일을 열어 두어 파일은 그대로 둠). 그 뒤 `hive update`를 한 번 더 실행해 {names} 확인하기"),
        format!("close {locked} (reason=host-folder-locked: it held its own files open; its files were left as they were), then run `hive update` once more to verify {names}"),
    )
}

/// The hosts a setup result reports as unverified, with their reasons.
pub(crate) fn unverified_hosts(result: &ActionResult) -> Vec<(SelectedHost, String)> {
    let Some(data) = result.data.as_ref() else {
        return Vec::new();
    };
    let hosts: Vec<SelectedHost> =
        serde_json::from_value(data["unverified_hosts"].clone()).unwrap_or_default();
    hosts
        .into_iter()
        .map(|host| {
            let reason = data["unverified_reasons"][host.as_str()]
                .as_str()
                .unwrap_or("its update or check failed")
                .to_owned();
            (host, reason)
        })
        .collect()
}

fn apply_setup_projection(
    arguments: &Arguments,
    base: SetupBase<'_>,
    config: &UserSetupConfig,
    skills: &[String],
    desired: &[u8],
) -> Result<AppliedProjection, SetupError> {
    if let SetupBase::Bound { progress, .. } = base {
        let store = progress_store::ProgressStore::open(&arguments.user_root, None)?;
        projection_journal::apply(&arguments.root_cap, &store, progress, || {
            let mut planned = plan_user_projection(&arguments.root_cap, config, skills, desired)?;
            projection_recovery::keep_damaged(&arguments.root_cap, &mut planned)?;
            Ok(planned)
        })
    } else {
        apply_user_projection(&arguments.root_cap, config, skills, desired)
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_applied_setup<F>(
    root: &Dir,
    user_root: &Path,
    prior_config: Option<&[u8]>,
    desired_config: &[u8],
    config_changed: bool,
    activated_hosts: &[SelectedHost],
    projection: &AppliedProjection,
    post_commit: F,
) -> Result<bool, SetupError>
where
    F: FnOnce() -> Result<bool, SetupError>,
{
    match post_commit() {
        Ok(retired_legacy_review) => Ok(retired_legacy_review),
        Err(primary) => {
            let rollback = rollback_applied_setup(
                root,
                user_root,
                prior_config,
                desired_config,
                config_changed,
                activated_hosts,
                projection,
            );
            match rollback {
                Ok(()) => Err(primary),
                Err(rollback) => Err(SetupError::Conflict(format!(
                    "post-commit setup validation failed ({}); rollback also failed ({rollback})",
                    primary.message()
                ))),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rollback_applied_setup(
    root: &Dir,
    user_root: &Path,
    prior_config: Option<&[u8]>,
    desired_config: &[u8],
    config_changed: bool,
    activated_hosts: &[SelectedHost],
    projection: &AppliedProjection,
) -> Result<(), String> {
    let mut failures = Vec::new();
    if config_changed {
        if let Err(error) = super::user_install::replace_user_setup_file(
            root,
            Path::new(USER_SETUP_RELATIVE),
            Some(desired_config),
            prior_config,
        ) {
            failures.push(format!("user setup config: {error}"));
        }
    }
    if let Err(error) = rollback_activated_hosts(user_root, activated_hosts) {
        failures.push(format!("configured hosts: {error}"));
    }
    if let Err(error) = rollback_user_projection(root, projection) {
        failures.push(format!("user projection: {error}"));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn remove_completed_legacy_setup_review(root: &Dir) -> Result<bool, SetupError> {
    let relative = Path::new(LEGACY_USER_SETUP_REVIEW_RELATIVE);
    let existing = super::user_install::read_user_setup_file(root, relative, MAX_USER_SETUP_BYTES)
        .map_err(SetupError::Conflict)?;
    if existing.as_deref() != Some(LEGACY_USER_SETUP_REVIEW) {
        return Ok(false);
    }
    super::user_install::replace_user_setup_file(
        root,
        relative,
        Some(LEGACY_USER_SETUP_REVIEW),
        None,
    )
    .map_err(|error| {
        SetupError::Conflict(format!(
            "operational setup could not retire the completed legacy setup review: {error}"
        ))
    })?;
    Ok(true)
}

fn rollback_activated_hosts(
    user_root: &Path,
    activated_hosts: &[SelectedHost],
) -> Result<(), String> {
    let mut failures = Vec::new();
    for host in activated_hosts.iter().rev() {
        if let Err(error) = super::user_install::recover_configured_host(user_root, *host) {
            failures.push(format!("{}: {error}", host.as_str()));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn parse_and_validate_config(bytes: &[u8]) -> Result<UserSetupConfig, SetupError> {
    parse_and_validate_config_inner(bytes, false)
}

pub(crate) fn parse_and_validate_installed_config(
    bytes: &[u8],
) -> Result<UserSetupConfig, SetupError> {
    parse_and_validate_config_inner(bytes, true)
}

fn parse_and_validate_config_inner(
    bytes: &[u8],
    allow_legacy_recommended: bool,
) -> Result<UserSetupConfig, SetupError> {
    let mut value: JsonValue = serde_yaml::from_slice(bytes)
        .map_err(|error| SetupError::Input(format!("invalid user setup YAML: {error}")))?;
    hive_core::usage_name_migration::user_setup(&mut value);
    let migrated_skills = migrate_legacy_recommended_skill_selection(&mut value)?;
    if migrated_skills && !allow_legacy_recommended {
        return Err(SetupError::Input(
            "recommended Skill suites are no longer accepted; choose mode all or individual"
                .to_owned(),
        ));
    }
    migrate_legacy_skill_names(&mut value)?;
    migrate_legacy_single_profile(&mut value);
    migrate_legacy_discord_webhook(&mut value);
    migrate_legacy_discord_channel(&mut value);
    drop_removed_stop_choices(&mut value);
    if allow_legacy_recommended && value["schema_version"] == 1 {
        migrate_legacy_missing_usage_threshold(&mut value);
    }
    validate_schema(USER_SETUP_SCHEMA, &value, "user setup")?;
    let mut config: UserSetupConfig = serde_json::from_value(value)
        .map_err(|error| SetupError::Input(format!("invalid user setup values: {error}")))?;
    let declarations = serde_json::to_value(&config).map_err(|error| {
        SetupError::Internal(format!("cannot inspect setup declarations: {error}"))
    })?;
    hive_core::preferences::reconcile_decisions(
        &declarations,
        &mut config.preference_decisions,
        hive_core::preferences::PreferenceScope::User,
    )
    .map_err(SetupError::Input)?;
    validate_config_semantics(&config)?;
    Ok(config)
}

/// Stop choices of earlier 0.17.0 tests (ADR-0032): read without an error, dropped with their
/// choice records, never written again.
fn drop_removed_stop_choices(value: &mut JsonValue) {
    let mut paths = Vec::new();
    if let Some(prefs) = value
        .get_mut("usage_monitor")
        .and_then(JsonValue::as_object_mut)
    {
        for key in ["mode", "mode_question_pending"] {
            prefs.remove(key);
            paths.push(format!("/usage_monitor/{key}"));
        }
        for (name, tool) in prefs
            .get_mut("tools")
            .and_then(JsonValue::as_object_mut)
            .into_iter()
            .flatten()
        {
            for key in ["mode", "desktop_stop"] {
                if let Some(tool) = tool.as_object_mut() {
                    tool.remove(key);
                }
                paths.push(format!("/usage_monitor/tools/{name}/{key}"));
            }
        }
    }
    if let Some(records) = value
        .get_mut("preference_decisions")
        .and_then(JsonValue::as_object_mut)
    {
        records.retain(|key, _| !paths.contains(key));
    }
}

/// Before 0.17.0 Discord notices used a webhook whose URL sat in a user-chosen environment
/// variable. Hive now uses one bot with the fixed `HIVE_DISCORD_BOT_TOKEN`, so the saved
/// variable name is dropped with its choice record. The enabled choice stays; alerts report
/// `channel-not-configured` until the user saves a channel ID.
fn migrate_legacy_discord_webhook(value: &mut JsonValue) {
    if let Some(discord) = value
        .pointer_mut("/usage_monitor/discord")
        .and_then(JsonValue::as_object_mut)
    {
        discord.remove("webhook_url_env");
    }
    if let Some(records) = value
        .get_mut("preference_decisions")
        .and_then(JsonValue::as_object_mut)
    {
        records.remove("/usage_monitor/discord/webhook_url_env");
    }
}

/// The Discord channel layout (OV170-060): one switch, one default channel, and an own channel
/// only for categories given one under `layout: split`. Every saved ID is a plain channel ID;
/// none is kept while Discord is off. Enabled without a default channel is the valid
/// `not-configured` state.
fn validate_discord_channels(config: &UserSetupConfig) -> Result<(), SetupError> {
    let discord = &config.usage_monitor.discord;
    let input = |message: String| Err(SetupError::Input(message));
    if !(config.schema_version == USER_SETUP_VERSION || config.usage_monitor.projection_enabled())
        && discord.enabled
    {
        return input("Discord usage notification requires the usage monitor to be enabled".into());
    }
    let saved = discord
        .default_channel_id
        .iter()
        .map(|id| ("default_channel_id".to_owned(), id))
        .chain(
            discord
                .category_channels
                .iter()
                .map(|(category, id)| (format!("category_channels.{}", category.as_str()), id)),
        );
    for (name, id) in saved {
        if !crate::discord::valid_channel_id(id) {
            return input(format!(
                "Discord {name} must be a Discord channel ID (17 to 20 digits)"
            ));
        }
        if !discord.enabled {
            return input(format!(
                "Discord {name} must be absent while Discord notification is disabled"
            ));
        }
    }
    if let Some(category) = discord
        .category_channels
        .keys()
        .find(|_| discord.layout == DiscordLayout::Single)
    {
        return input(format!(
            "Discord category_channels.{} needs layout: split",
            category.as_str()
        ));
    }
    validate_discord_allowed_users(discord)?;
    validate_discord_no_reply(discord)?;
    validate_discord_dashboard(discord)
}

/// The shortest and longest allowed `dashboard_min_interval_seconds` (OV170-169).
pub(crate) const DASHBOARD_INTERVAL_RANGE: std::ops::RangeInclusive<u64> = 10..=3600;

/// The saved slot dashboard switch and edit interval (OV170-169): only while Discord is on, and
/// the interval from 10 seconds to one hour.
fn validate_discord_dashboard(discord: &DiscordNoticePreferences) -> Result<(), SetupError> {
    if !discord.enabled
        && (discord.dashboard.is_some() || discord.dashboard_min_interval_seconds.is_some())
    {
        return Err(SetupError::Input(
            "Discord dashboard and dashboard_min_interval_seconds must be absent while Discord notification is disabled".to_owned(),
        ));
    }
    if discord
        .dashboard_min_interval_seconds
        .is_some_and(|seconds| !DASHBOARD_INTERVAL_RANGE.contains(&seconds))
    {
        return Err(SetupError::Input(format!(
            "Discord dashboard_min_interval_seconds must be {} to {}",
            DASHBOARD_INTERVAL_RANGE.start(),
            DASHBOARD_INTERVAL_RANGE.end()
        )));
    }
    Ok(())
}

/// The saved no-reply mode and waiting time (OV170-075): only while Discord is on, and the
/// waiting time from 60 seconds to 24 hours.
fn validate_discord_no_reply(discord: &DiscordNoticePreferences) -> Result<(), SetupError> {
    use hive_core::discord_decision::{MAX_DECISION_TIMEOUT_SECONDS, MIN_DECISION_TIMEOUT_SECONDS};
    if !discord.enabled
        && (discord.no_reply_mode.is_some() || discord.decision_wait_seconds.is_some())
    {
        return Err(SetupError::Input(
            "Discord no_reply_mode and decision_wait_seconds must be absent while Discord notification is disabled".to_owned(),
        ));
    }
    if discord.decision_wait_seconds.is_some_and(|seconds| {
        !(MIN_DECISION_TIMEOUT_SECONDS..=MAX_DECISION_TIMEOUT_SECONDS).contains(&seconds)
    }) {
        return Err(SetupError::Input(format!(
            "Discord decision_wait_seconds must be {MIN_DECISION_TIMEOUT_SECONDS} to {MAX_DECISION_TIMEOUT_SECONDS}"
        )));
    }
    Ok(())
}

/// The saved decision answerers (OV170-074): 0 to 8 unique Discord user IDs, only while Discord
/// is on.
fn validate_discord_allowed_users(discord: &DiscordNoticePreferences) -> Result<(), SetupError> {
    let users = &discord.allowed_user_ids;
    if users.is_empty() {
        return Ok(());
    }
    let reason = if !discord.enabled {
        "must be absent while Discord notification is disabled".to_owned()
    } else if users.len() > hive_core::discord_decision::MAX_ALLOWED_USERS {
        format!(
            "holds at most {} Discord user IDs",
            hive_core::discord_decision::MAX_ALLOWED_USERS
        )
    } else if !users
        .iter()
        .all(|id| hive_core::discord_decision::valid_snowflake(id))
    {
        "must hold Discord user IDs (17 to 20 digits)".to_owned()
    } else if users.iter().collect::<BTreeSet<_>>().len() != users.len() {
        "must not repeat a Discord user ID".to_owned()
    } else {
        return Ok(());
    };
    Err(SetupError::Input(format!(
        "Discord allowed_user_ids {reason}"
    )))
}

/// Before OV170-060 one `channel_id` carried every Discord notice. It becomes the default
/// channel (with its choice record), so every category keeps arriving where it did; the user can
/// split categories out later. Nothing is lost or guessed. A value already under the new key
/// wins.
fn migrate_legacy_discord_channel(value: &mut JsonValue) {
    const LEGACY: &str = "/usage_monitor/discord/channel_id";
    const CURRENT: &str = "/usage_monitor/discord/default_channel_id";
    let Some(discord) = value
        .pointer_mut("/usage_monitor/discord")
        .and_then(JsonValue::as_object_mut)
    else {
        return;
    };
    let Some(legacy) = discord.remove("channel_id") else {
        return;
    };
    let moved = !discord.contains_key("default_channel_id");
    if moved {
        discord.insert("default_channel_id".to_owned(), legacy);
    }
    if let Some(records) = value
        .get_mut("preference_decisions")
        .and_then(JsonValue::as_object_mut)
    {
        if let Some(record) = records.remove(LEGACY) {
            if moved {
                records.entry(CURRENT.to_owned()).or_insert(record);
            }
        }
    }
}

fn migrate_legacy_missing_usage_threshold(value: &mut JsonValue) {
    let Some(usage_monitor) = value
        .get_mut("usage_monitor")
        .and_then(JsonValue::as_object_mut)
    else {
        return;
    };
    usage_monitor
        .entry("threshold_remaining_percent".to_owned())
        .or_insert_with(|| JsonValue::from(LEGACY_080_USAGE_THRESHOLD));
    if let Some(legacy) = usage_monitor.remove("reset_booster_enabled") {
        usage_monitor
            .entry("quota_reset_enabled".to_owned())
            .or_insert(legacy);
    }
    usage_monitor
        .entry("quota_reset_enabled".to_owned())
        .or_insert_with(|| JsonValue::Bool(true));
}

fn migrate_legacy_skill_names(value: &mut JsonValue) -> Result<(), SetupError> {
    let Some(selected) = value
        .get_mut("skills")
        .and_then(JsonValue::as_object_mut)
        .and_then(|skills| skills.get_mut("selected"))
        .and_then(JsonValue::as_array_mut)
    else {
        return Ok(());
    };
    let mut names = BTreeSet::new();
    for item in selected.iter() {
        let name = item.as_str().ok_or_else(|| {
            SetupError::Input("selected Skills must contain only names".to_owned())
        })?;
        let canonical = canonical_builtin_skill_name(name)
            .map_err(|error| SetupError::Internal(error.to_string()))?
            .unwrap_or_else(|| name.to_owned());
        names.insert(canonical);
    }
    *selected = names.into_iter().map(JsonValue::String).collect();
    Ok(())
}

fn has_legacy_recommended_skill_selection(bytes: &[u8]) -> Result<bool, SetupError> {
    let value: JsonValue = serde_yaml::from_slice(bytes)
        .map_err(|error| SetupError::Input(format!("invalid user setup YAML: {error}")))?;
    Ok(value
        .get("skills")
        .and_then(JsonValue::as_object)
        .and_then(|skills| skills.get("mode"))
        .is_some_and(|mode| mode == "recommended"))
}

fn migrate_legacy_recommended_skill_selection(value: &mut JsonValue) -> Result<bool, SetupError> {
    let Some(skills) = value.get_mut("skills").and_then(JsonValue::as_object_mut) else {
        return Ok(false);
    };
    if skills.get("mode") != Some(&JsonValue::String("recommended".to_owned())) {
        return Ok(false);
    }
    let suite = skills
        .get("recommended_suite")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            SetupError::Input(
                "legacy recommended Skill selection requires recommended_suite".to_owned(),
            )
        })?;
    if skills.contains_key("selected") {
        return Err(SetupError::Input(
            "legacy recommended Skill selection must not include selected".to_owned(),
        ));
    }
    let selected = legacy_recommended_skill_set(suite).ok_or_else(|| {
        SetupError::Input(format!("unknown legacy recommended Skill suite: {suite}"))
    })?;
    skills.insert(
        "mode".to_owned(),
        JsonValue::String("individual".to_owned()),
    );
    skills.remove("recommended_suite");
    skills.insert(
        "selected".to_owned(),
        JsonValue::Array(
            selected
                .iter()
                .map(|name| JsonValue::String((*name).to_owned()))
                .collect(),
        ),
    );
    Ok(true)
}

fn migrate_legacy_single_profile(value: &mut JsonValue) -> bool {
    let Some(profile) = value.get_mut("profile").and_then(JsonValue::as_object_mut) else {
        return false;
    };
    if profile.contains_key("contexts") {
        return false;
    }
    let Some(id) = profile.get("id").and_then(JsonValue::as_str) else {
        return false;
    };
    let description = profile.get("custom_description").cloned();
    let contexts = match id {
        "web-developer" | "game-developer" | "non-developer" => {
            vec![JsonValue::String(id.to_owned())]
        }
        "custom" => Vec::new(),
        _ => return false,
    };
    profile.clear();
    profile.insert("contexts".to_owned(), JsonValue::Array(contexts));
    if let Some(description) = description {
        profile.insert("description".to_owned(), description);
    }
    true
}

fn legacy_recommended_skill_set(suite: &str) -> Option<&'static [&'static str]> {
    match suite {
        "web-developer" => Some(&[
            "user-setup",
            "project-setup",
            "project-setup",
            "code-polish",
            "research-best-practices",
            "verified-workflow",
            "prompt-refine",
            "knowledge-maintain",
            "knowledge-capture",
            "knowledge-recall",
            "knowledge-maintain",
            "knowledge-scan",
            "run-checkpoint",
            "run-resume",
            "usage-monitor",
            "product-update",
            "project-refresh",
        ]),
        "game-developer" => Some(&[
            "user-setup",
            "project-setup",
            "project-setup",
            "code-polish",
            "research-best-practices",
            "verified-workflow",
            "prompt-refine",
            "knowledge-maintain",
            "knowledge-capture",
            "knowledge-recall",
            "knowledge-maintain",
            "knowledge-scan",
            "run-checkpoint",
            "run-resume",
            "run-handoff",
            "package-review",
            "usage-monitor",
            "product-update",
            "project-refresh",
        ]),
        "non-developer" => Some(&[
            "user-setup",
            "project-setup",
            "project-setup",
            "research-best-practices",
            "quick-answer",
            "prompt-refine",
            "knowledge-maintain",
            "knowledge-capture",
            "knowledge-recall",
            "knowledge-maintain",
            "knowledge-scan",
            "usage-monitor",
            "product-update",
        ]),
        _ => None,
    }
}

fn parse_and_validate_catalog() -> Result<UserSetupCatalog, SetupError> {
    let value: JsonValue = serde_yaml::from_str(USER_SETUP_CATALOG).map_err(|error| {
        SetupError::Internal(format!("invalid embedded setup catalog: {error}"))
    })?;
    validate_schema(
        USER_SETUP_CATALOG_SCHEMA,
        &value,
        "embedded user setup catalog",
    )
    .map_err(|error| SetupError::Internal(error.message().to_owned()))?;
    let catalog: UserSetupCatalog = serde_json::from_value(value).map_err(|error| {
        SetupError::Internal(format!("invalid embedded setup catalog values: {error}"))
    })?;
    validate_catalog_semantics(&catalog)?;
    Ok(catalog)
}

fn validate_schema(schema_source: &str, value: &JsonValue, label: &str) -> Result<(), SetupError> {
    let schema: JsonValue = serde_json::from_str(schema_source)
        .map_err(|error| SetupError::Internal(format!("invalid {label} schema: {error}")))?;
    jsonschema::meta::validate(&schema)
        .map_err(|error| SetupError::Internal(format!("invalid {label} metaschema: {error}")))?;
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .map_err(|error| SetupError::Internal(format!("cannot compile {label} schema: {error}")))?;
    if let Err(error) = validator.validate(value) {
        return Err(SetupError::Input(format!(
            "{label} schema validation failed at {}: {error}",
            error.instance_path()
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
/// A chosen backup folder must be one this user root may use (OV170-109): checked against the
/// real folders before a preview, and created and written once before an apply.
fn validate_backup_folder(
    config: &UserSetupConfig,
    user_root: &Path,
    apply: bool,
) -> Result<(), SetupError> {
    use crate::user_install::backup::{location, BackupLocation};
    let Some(text) = config.backup.location.as_deref() else {
        return Ok(());
    };
    match location::validate_choice(user_root, text).map_err(SetupError::Input)? {
        BackupLocation::Default => Err(SetupError::Input(format!(
            "backup folder {text} is the default folder; choose the default mode instead"
        ))),
        BackupLocation::Custom(path) => {
            if !location::same_folder(&path, Path::new(text)) {
                return Err(SetupError::Input(format!(
                    "backup folder {text} must be written as its real path {}",
                    path.display()
                )));
            }
            if apply {
                location::probe_writable(&path).map_err(SetupError::Input)?;
            }
            Ok(())
        }
    }
}

fn validate_backup_preferences(backup: &BackupPreferences) -> Result<(), SetupError> {
    match (backup.mode.unwrap_or_default(), backup.location.as_deref()) {
        (BackupMode::Default, None) => Ok(()),
        (BackupMode::Default, Some(_)) => Err(SetupError::Input(
            "the default backup mode must not include a backup location".to_owned(),
        )),
        (BackupMode::Custom, None) => Err(SetupError::Input(
            "the custom backup mode requires an absolute backup location".to_owned(),
        )),
        (BackupMode::Custom, Some(text)) => {
            crate::user_install::backup::location::check_saved(text).map_err(SetupError::Input)
        }
    }
}

/// `none` declares no other provider and stands alone (OV170-163).
fn validate_available_providers(providers: Option<&[String]>) -> Result<(), SetupError> {
    if providers.is_some_and(|items| items.len() > 1 && items.iter().any(|item| item == "none")) {
        return Err(SetupError::Input(
            "available_providers lists none only on its own".to_owned(),
        ));
    }
    Ok(())
}

/// A number only with the custom mode, from 1 to 99 (OV170-187).
pub(crate) fn validate_worker_limit(limit: &WorkerLimitPreferences) -> Result<(), SetupError> {
    match (limit.mode.unwrap_or_default(), limit.count) {
        (WorkerLimitMode::Custom, Some(count)) if (1..=MAX_WORKER_LIMIT).contains(&count) => Ok(()),
        (WorkerLimitMode::Custom, _) => Err(SetupError::Input(format!(
            "the custom worker limit needs a count from 1 to {MAX_WORKER_LIMIT}"
        ))),
        (_, Some(_)) => Err(SetupError::Input(
            "only the custom worker limit takes a count".to_owned(),
        )),
        (_, None) => Ok(()),
    }
}

/// Groups an older setup file may not write yet: the backup folder, other providers, the
/// worker limit and the hosts whose update is never asked.
fn validate_optional_groups(config: &UserSetupConfig) -> Result<(), SetupError> {
    validate_backup_preferences(&config.backup)?;
    validate_available_providers(config.available_providers.as_deref())?;
    if !config
        .host_updates
        .never_ask
        .windows(2)
        .all(|pair| pair[0] < pair[1])
    {
        return Err(SetupError::Input(
            "host_updates.never_ask must list each host once, in order".to_owned(),
        ));
    }
    validate_worker_limit(&config.worker_limit)
}

/// Each host's own thresholds.
fn validate_host_limits(config: &UserSetupConfig) -> Result<(), SetupError> {
    for limits in config.usage_monitor.tools.values() {
        limits.validate().map_err(SetupError::Input)?;
    }
    for windows in config.usage_monitor.host_windows.values() {
        windows.validate().map_err(SetupError::Input)?;
    }
    Ok(())
}

fn validate_cloud_wiki(wiki: &WikiPreferences) -> Result<(), SetupError> {
    if let Some(cloud) = &wiki.cloud {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        if wiki.backend != WikiBackend::Markdown
            || !(1..=64).contains(&cloud.target.len())
            || !cloud.target.bytes().all(plain)
        {
            return Err(SetupError::Input(
                "wiki.cloud needs the markdown backend and a plain project identifier; connect with hive knowledge cloud connect"
                    .to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_config_semantics(config: &UserSetupConfig) -> Result<(), SetupError> {
    validate_optional_groups(config)?;
    if !matches!(config.schema_version, 1 | USER_SETUP_VERSION) {
        return Err(SetupError::Input(format!(
            "user setup schema_version must be 1, 2 or {USER_SETUP_VERSION}"
        )));
    }
    validate_user_profile(&config.profile)?;
    validate_custom_selection(&config.persona, "persona")?;
    validate_sorted_unique_hosts(&config.selected_hosts)?;
    match (
        config.wiki.enabled,
        config.wiki.backend,
        config.wiki.notion.as_ref(),
    ) {
        (_, WikiBackend::Markdown, None) => {}
        (true, WikiBackend::Notion, Some(notion)) => {
            validate_notion_id("workspace_id", &notion.workspace_id)?;
            validate_notion_id("scope_id", &notion.scope_id)?;
            if !notion.local_index_consent {
                return Err(SetupError::Input(
                    "Notion Wiki requires explicit consent to store derived content in local SQLite"
                        .to_owned(),
                ));
            }
        }
        (false, WikiBackend::Notion, _) => {
            return Err(SetupError::Input(
                "disabled Wiki must use the markdown backend without Notion configuration"
                    .to_owned(),
            ));
        }
        (_, WikiBackend::Markdown, Some(_)) => {
            return Err(SetupError::Input(
                "markdown Wiki backend must not include Notion configuration".to_owned(),
            ));
        }
        (true, WikiBackend::Notion, None) => {
            return Err(SetupError::Input(
                "notion Wiki backend requires workspace_id, scope_id, and local_index_consent"
                    .to_owned(),
            ));
        }
    }
    validate_cloud_wiki(&config.wiki)?;
    if !(0..=99).contains(&config.usage_monitor.threshold_remaining_percent) {
        return Err(SetupError::Input(
            "usage monitor threshold_remaining_percent must be between 0 and 99".to_owned(),
        ));
    }
    for (project_identity, threshold) in &config.usage_monitor.project_overrides {
        if project_identity.trim().is_empty()
            || project_identity.trim() != project_identity
            || project_identity.len() > 160
            || project_identity.contains(['\r', '\n', '\0'])
        {
            return Err(SetupError::Input(
                "usage monitor project override requires a stable non-path project identity"
                    .to_owned(),
            ));
        }
        if !(0..=99).contains(threshold) {
            return Err(SetupError::Input(
                "usage monitor project override must be between 0 and 99".to_owned(),
            ));
        }
        if *threshold < config.usage_monitor.threshold_remaining_percent {
            return Err(SetupError::Input(
                "usage monitor project override cannot be lower than the global threshold"
                    .to_owned(),
            ));
        }
    }
    validate_host_limits(config)?;
    if config.schema_version == 1
        && !config.usage_monitor.projection_enabled()
        && config.usage_monitor.codexbar_fallback_enabled
    {
        return Err(SetupError::Input(
            "codexbar_fallback_enabled must be false when the usage monitor is disabled".to_owned(),
        ));
    }
    validate_discord_channels(config)?;
    let discord = &config.usage_monitor.discord;
    if discord.message_fields.is_empty()
        || discord
            .message_fields
            .iter()
            .map(|field| field.as_str())
            .collect::<BTreeSet<_>>()
            .len()
            != discord.message_fields.len()
    {
        return Err(SetupError::Input(
            "Discord message_fields must be a non-empty list without duplicates".to_owned(),
        ));
    }
    Ok(())
}

fn validate_registered_project_overrides(
    config: &UserSetupConfig,
    user_root: &Path,
) -> Result<(), SetupError> {
    if config.usage_monitor.project_overrides.is_empty() {
        return Ok(());
    }
    let registry =
        hive_wiki::shared::load_project_registry_metadata(user_root).map_err(|error| {
            SetupError::Input(format!(
                "usage monitor project overrides require a valid registered-project list: {error}"
            ))
        })?;
    for project_identity in config.usage_monitor.project_overrides.keys() {
        if !registry
            .projects
            .iter()
            .any(|project| project.id == *project_identity)
        {
            return Err(SetupError::Input(format!(
                "usage monitor project override is not a registered project identity: {project_identity}"
            )));
        }
    }
    Ok(())
}

fn validate_notion_id(label: &str, value: &str) -> Result<(), SetupError> {
    if value.trim() != value
        || value.is_empty()
        || value.len() > 500
        || value.chars().any(char::is_control)
        || value.contains(['/', '\\'])
        || value == "."
        || value == ".."
    {
        return Err(SetupError::Input(format!("invalid Notion {label}")));
    }
    Ok(())
}

fn validate_custom_selection(selection: &CatalogSelection, label: &str) -> Result<(), SetupError> {
    match (
        selection.id.as_str(),
        selection.custom_description.as_deref(),
    ) {
        ("custom", Some(value))
            if !value.trim().is_empty()
                && !value.contains('\r')
                && !value.contains('\n')
                && value.chars().count() <= 500 =>
        {
            Ok(())
        }
        ("custom", Some(value)) if value.chars().count() > 500 => Err(SetupError::Input(format!(
            "custom {label} custom_description must not exceed 500 Unicode scalar values"
        ))),
        ("custom", _) => Err(SetupError::Input(format!(
            "custom {label} requires a nonblank custom_description"
        ))),
        (_, None) => Ok(()),
        _ => Err(SetupError::Input(format!(
            "non-custom {label} must not include custom_description"
        ))),
    }
}

fn validate_user_profile(profile: &UserProfile) -> Result<(), SetupError> {
    let mut contexts = BTreeSet::new();
    for context in &profile.contexts {
        if !contexts.insert(context.as_str()) {
            return Err(SetupError::Input(
                "user profile contexts must not contain duplicates".to_owned(),
            ));
        }
    }
    match profile.description.as_deref() {
        Some(value)
            if !value.trim().is_empty()
                && !value.contains('\r')
                && !value.contains('\n')
                && value.chars().count() <= 500 => {}
        Some(value) if value.chars().count() > 500 => {
            return Err(SetupError::Input(
                "user profile description must not exceed 500 Unicode scalar values".to_owned(),
            ));
        }
        Some(_) => {
            return Err(SetupError::Input(
                "user profile description must be a nonblank single line".to_owned(),
            ));
        }
        None => {}
    }
    if profile.contexts.is_empty() && profile.description.is_none() {
        return Err(SetupError::Input(
            "user profile requires at least one context or a description".to_owned(),
        ));
    }
    Ok(())
}

fn host_deselections(
    installed: Option<&[u8]>,
    desired: &UserSetupConfig,
) -> Result<Vec<SelectedHost>, SetupError> {
    let Some(installed) = installed else {
        return Ok(Vec::new());
    };
    let installed = parse_and_validate_installed_config(installed).map_err(|error| {
        SetupError::Conflict(format!(
            "installed user setup is invalid: {}",
            error.message()
        ))
    })?;
    if installed.wiki.backend != desired.wiki.backend {
        return Err(SetupError::Conflict(
            "Wiki backend changes require a separate previewed migration; user setup cannot switch backends"
                .to_owned(),
        ));
    }
    let desired_hosts = desired
        .selected_hosts
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    let removed = installed
        .selected_hosts
        .iter()
        .copied()
        .filter(|host| !desired_hosts.contains(host))
        .collect::<Vec<_>>();
    if removed.contains(&SelectedHost::Codex)
        && desired
            .usage_monitor
            .policy
            .as_ref()
            .is_some_and(|policy| policy.monitor_enabled && policy.midway.enabled)
    {
        return Err(SetupError::Input(
            "turn off Codex background monitoring before deselecting Codex".into(),
        ));
    }
    Ok(removed)
}

fn validate_sorted_unique_hosts(hosts: &[SelectedHost]) -> Result<(), SetupError> {
    if hosts.is_empty() {
        return Err(SetupError::Input(
            "selected_hosts must contain at least one host".to_owned(),
        ));
    }
    let mut unique = BTreeSet::new();
    for host in hosts {
        if !unique.insert(*host) {
            return Err(SetupError::Input(
                "selected_hosts must not contain duplicates".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_catalog_semantics(catalog: &UserSetupCatalog) -> Result<(), SetupError> {
    if catalog.schema_version != 1 {
        return Err(SetupError::Internal(
            "embedded user setup catalog schema_version must be 1".to_owned(),
        ));
    }
    validate_catalog_choices(
        &catalog.profiles,
        &["game-developer", "non-developer", "web-developer"],
        "user context",
    )?;
    validate_catalog_choices(
        &catalog.personas,
        &["balanced", "custom", "friendly", "strict"],
        "persona",
    )?;
    let skill_catalog =
        embedded_catalog().map_err(|error| SetupError::Internal(error.to_string()))?;
    let built_ins: BTreeSet<&str> = skill_catalog
        .skills
        .iter()
        .filter(|entry| {
            matches!(
                entry.availability,
                hive_projection::Availability::Implemented
            )
        })
        .map(|entry| entry.name.as_str())
        .collect();
    if catalog.mandatory_skills != ["user-setup"] {
        return Err(SetupError::Internal(
            "embedded mandatory skill set must be exactly user-setup".to_owned(),
        ));
    }
    if !catalog.optional_third_party_skills.is_empty() {
        return Err(SetupError::Internal(
            "optional third-party Skills are unsupported until a signed consent contract is available"
                .to_owned(),
        ));
    }
    validate_skill_names(&catalog.mandatory_skills, &built_ins, "mandatory skills")?;
    let mut dependency_keys = BTreeSet::new();
    for dependency in &catalog.skill_dependencies {
        if !dependency_keys.insert(dependency.skill.as_str())
            || !built_ins.contains(dependency.skill.as_str())
        {
            return Err(SetupError::Internal(
                "embedded skill dependency key is invalid or duplicate".to_owned(),
            ));
        }
        validate_skill_names(&dependency.requires, &built_ins, "skill dependency")?;
    }
    if dependency_keys != built_ins {
        return Err(SetupError::Internal(
            "embedded Skill dependencies must cover every built-in Skill exactly".to_owned(),
        ));
    }
    Ok(())
}

fn validate_catalog_choices(
    choices: &[CatalogChoice],
    expected: &[&str],
    label: &str,
) -> Result<(), SetupError> {
    let mut ids = BTreeSet::new();
    for choice in choices {
        validate_localized(&choice.display_name, "catalog display_name")?;
        validate_localized(&choice.description, "catalog description")?;
        if !ids.insert(choice.id.as_str()) {
            return Err(SetupError::Internal(format!(
                "duplicate embedded {label} identifier"
            )));
        }
    }
    if ids != expected.iter().copied().collect() {
        return Err(SetupError::Internal(format!(
            "embedded {label} catalog coverage is not exact"
        )));
    }
    Ok(())
}

fn validate_localized(value: &LocalizedText, label: &str) -> Result<(), SetupError> {
    if value.en.trim().is_empty() || value.ko.trim().is_empty() {
        return Err(SetupError::Internal(format!(
            "embedded {label} must contain English and Korean text"
        )));
    }
    Ok(())
}

fn validate_skill_names(
    names: &[String],
    built_ins: &BTreeSet<&str>,
    label: &str,
) -> Result<(), SetupError> {
    let mut unique = BTreeSet::new();
    for name in names {
        if !built_ins.contains(name.as_str()) || !unique.insert(name.as_str()) {
            return Err(SetupError::Internal(format!(
                "embedded {label} contains an unknown or duplicate Skill: {name}"
            )));
        }
    }
    Ok(())
}

fn resolve_skills(
    config: &UserSetupConfig,
    catalog: &UserSetupCatalog,
) -> Result<Vec<String>, SetupError> {
    for context in &config.profile.contexts {
        if !catalog.profiles.iter().any(|entry| entry.id == *context) {
            return Err(SetupError::Input(format!(
                "unknown user context: {context}",
            )));
        }
    }
    if !catalog
        .personas
        .iter()
        .any(|entry| entry.id == config.persona.id)
    {
        return Err(SetupError::Input(format!(
            "unknown agent persona: {}",
            config.persona.id
        )));
    }
    let mut selected: BTreeSet<String> = match config.skills.mode {
        SkillSelectionMode::All => {
            if !config.skills.selected.is_empty() {
                return Err(SetupError::Input(
                    "all Skill mode must not include individual selections".to_owned(),
                ));
            }
            embedded_catalog()
                .map_err(|error| SetupError::Internal(error.to_string()))?
                .skills
                .into_iter()
                .filter(|entry| {
                    matches!(
                        entry.availability,
                        hive_projection::Availability::Implemented
                    )
                })
                .map(|entry| entry.name)
                .collect()
        }
        SkillSelectionMode::Individual => {
            if config.skills.selected.is_empty() {
                return Err(SetupError::Input(
                    "individual Skill mode requires selected".to_owned(),
                ));
            }
            config.skills.selected.iter().cloned().collect()
        }
    };
    selected.extend(catalog.mandatory_skills.iter().cloned());
    if !config.wiki.enabled {
        selected.retain(|name| {
            !matches!(
                name.as_str(),
                "knowledge-capture" | "knowledge-recall" | "knowledge-manage"
            )
        });
    }
    if config.usage_monitor.projection_enabled() {
        selected.insert("usage-monitor".to_owned());
    }
    let dependencies: BTreeMap<&str, &[String]> = catalog
        .skill_dependencies
        .iter()
        .map(|entry| (entry.skill.as_str(), entry.requires.as_slice()))
        .collect();
    loop {
        let before = selected.len();
        let current: Vec<String> = selected.iter().cloned().collect();
        for name in current {
            if let Some(required) = dependencies.get(name.as_str()) {
                selected.extend(required.iter().cloned());
            }
        }
        if selected.len() == before {
            break;
        }
    }
    let available: BTreeSet<String> = embedded_catalog()
        .map_err(|error| SetupError::Internal(error.to_string()))?
        .skills
        .into_iter()
        .filter(|entry| {
            matches!(
                entry.availability,
                hive_projection::Availability::Implemented
            )
        })
        .map(|entry| entry.name)
        .collect();
    if let Some(unknown) = selected.iter().find(|name| !available.contains(*name)) {
        return Err(SetupError::Input(format!(
            "selected Skill is not available in this release: {unknown}"
        )));
    }
    Ok(selected.into_iter().collect())
}

fn canonical_config(config: &UserSetupConfig) -> Result<Vec<u8>, SetupError> {
    let mut bytes = serde_yaml::to_string(config)
        .map_err(|error| SetupError::Internal(format!("cannot serialize user setup: {error}")))?
        .into_bytes();
    if !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    Ok(bytes)
}

#[allow(clippy::too_many_lines)]
fn plan_user_projection(
    root: &Dir,
    config: &UserSetupConfig,
    resolved_skills: &[String],
    setup_bytes: &[u8],
) -> Result<AppliedProjection, SetupError> {
    let mut files = user_projection_files(config, resolved_skills)?;
    let manifest_relative = Path::new(USER_PROJECTION_MANIFEST_RELATIVE);
    let projection_recovery::Prior {
        bytes: manifest_before,
        manifest: prior,
        damage,
    } = projection_recovery::read(root, config, resolved_skills, &files)?;
    let mut base_files = projection_base_files(prior.as_ref());
    // A changed resource keeps the entire local Skill usable. Its original
    // bytes remain in the ownership ledger; it is never adopted as Hive input.
    let mut retained = BTreeMap::new();
    let uses_agents_skills = config.selected_hosts.contains(&SelectedHost::Codex)
        || config.selected_hosts.contains(&SelectedHost::Antigravity);
    if uses_agents_skills {
        let mut skill_paths: BTreeMap<std::ffi::OsString, BTreeSet<PathBuf>> = BTreeMap::new();
        for path in base_files
            .keys()
            .filter(|path| path.starts_with(".agents/skills/"))
        {
            if let Some(name) = path.components().nth(2) {
                skill_paths
                    .entry(name.as_os_str().to_owned())
                    .or_default()
                    .insert(path.clone());
            }
        }
        for (name, paths) in &skill_paths {
            if hive_render::skill_delivery::has_extra_files(
                root,
                &Path::new(".agents/skills").join(name),
                paths,
            )
            .map_err(|error| SetupError::Conflict(error.to_string()))?
            {
                retained.insert(name.clone(), "unowned-resource");
            }
        }
        for (path, base) in &base_files {
            if path.starts_with(".agents/skills/") {
                let verified = prior.as_ref().is_some_and(|manifest| {
                    super::user_install::authentic_historical_user_skill(
                        &manifest.product_version,
                        path,
                        base,
                    )
                });
                if !verified {
                    if let Some(name) = path.components().nth(2) {
                        retained.insert(name.as_os_str().to_owned(), "unverified-original");
                    }
                }
                let local =
                    super::user_install::read_user_setup_file(root, path, MAX_USER_SETUP_BYTES)
                        .map_err(SetupError::Conflict)?;
                if local.as_ref().is_some_and(|bytes| bytes != base) {
                    if let Some(name) = path.components().nth(2) {
                        retained
                            .entry(name.as_os_str().to_owned())
                            .or_insert("modified-resource");
                    }
                }
            }
        }
        for (path, base) in &base_files {
            if path.starts_with(".agents/skills/")
                && path.components().nth(2).is_some_and(|name| {
                    retained
                        .get(name.as_os_str())
                        .is_some_and(|reason| *reason != "unverified-original")
                })
            {
                files.insert(path.clone(), base.clone());
            }
        }
    }
    let retired_files = authenticated_retired_user_skill_files(root)?;
    base_files.extend(retired_files.clone());
    let mut prior_owned_paths = prior.as_ref().map_or_else(BTreeSet::new, |manifest| {
        manifest
            .entries
            .iter()
            .map(|entry| PathBuf::from(&entry.path))
            .collect::<BTreeSet<_>>()
    });
    prior_owned_paths.extend(retired_files.keys().cloned());

    let mut paths = base_files.keys().cloned().collect::<BTreeSet<_>>();
    paths.extend(files.keys().cloned());
    let unverified = retained
        .iter()
        .filter(|(_, reason)| **reason == "unverified-original")
        .map(|(name, _)| name.clone())
        .collect::<BTreeSet<_>>();
    if uses_agents_skills {
        for name in resolved_skills {
            let path = Path::new(".agents/skills").join(name).join("SKILL.md");
            if !prior_owned_paths.contains(&path)
                && super::user_install::read_user_setup_file(root, &path, MAX_USER_SETUP_BYTES)
                    .map_err(SetupError::Conflict)?
                    .is_some()
            {
                retained.insert(std::ffi::OsString::from(name), "unowned-projection");
            }
        }
    }
    let mut planned = AppliedProjection {
        changes: Vec::new(),
        changed_paths: Vec::new(),
        reports: Vec::new(),
    };
    for (name, reason) in retained {
        planned.reports.push(UserProjectionPathReport {
            path: portable(&Path::new(".agents/skills").join(name)),
            reason: Some(reason.to_owned()),
            base_digest: None,
            local_digest: None,
            incoming_digest: None,
            final_digest: None,
            disposition: MergeDisposition::LocalPreserved,
            omitted_incoming_hunks: 0,
            local_priority: true,
        });
    }
    for path in paths {
        let before = super::user_install::read_user_setup_file(root, &path, MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?;
        if path.starts_with(".agents/skills/")
            && path
                .components()
                .nth(2)
                .is_some_and(|name| unverified.contains(name.as_os_str()))
        {
            planned.reports.push(UserProjectionPathReport {
                path: portable(&path),
                reason: Some("unverified-original".to_owned()),
                base_digest: None,
                local_digest: before.as_deref().map(sha256_digest),
                incoming_digest: None,
                final_digest: before.as_deref().map(sha256_digest),
                disposition: MergeDisposition::LocalPreserved,
                omitted_incoming_hunks: 0,
                local_priority: true,
            });
            continue;
        }
        let incoming = files.get(&path);
        // The directive and the active Skill list come back when they were deleted, as every
        // deleted Hive file does (OV170-309). A deleted Skill stays deleted.
        let base = base_files.get(&path).filter(|_| {
            before.is_some() || incoming.is_none() || path.starts_with(".agents/skills/")
        });
        if prior.is_some()
            && base.is_none()
            && before.is_some()
            && before.as_deref() != incoming.map(Vec::as_slice)
        {
            return Err(SetupError::Conflict(format!(
                "Hive cannot safely refresh this setup file because its release original is unavailable: {}. No files were changed.",
                path.display()
            )));
        }
        if before.is_some() && !prior_owned_paths.contains(&path) {
            return Err(SetupError::Conflict(format!(
                "user projection path exists without Hive ownership proof: {}",
                path.display()
            )));
        }
        // The active Skill list is derived state that only Hive writes (upgrade contract U4).
        // Bytes that are neither the recorded original nor the new list are damage, never a
        // user edit: plan the fresh list instead of merging or stopping. Applying keeps a copy
        // of the damaged file first.
        let damaged = path == Path::new(ACTIVE_SKILLS)
            && incoming.is_some()
            && before.is_some()
            && before.as_ref() != base
            && before.as_ref() != incoming;
        let mut reason = damaged.then(|| DAMAGED_DERIVED.to_owned());
        let merged = if damaged {
            MergeOutcome {
                bytes: incoming.cloned(),
                disposition: MergeDisposition::IncomingReplace,
                omitted_incoming_hunks: 0,
                local_priority: false,
            }
        } else if path.starts_with(".agents/directives/") {
            let (merged, rewritten) = directive_text::merge(
                &path,
                base.map(Vec::as_slice),
                before.as_deref(),
                incoming.map(Vec::as_slice),
            )
            .map_err(|error| SetupError::Conflict(error.to_string()))?;
            reason = rewritten.then(|| directive_text::REWRITTEN.to_owned());
            merged
        } else {
            three_way_merge(
                &path,
                base.map(Vec::as_slice),
                before.as_deref(),
                incoming.map(Vec::as_slice),
            )
            .map_err(|error| SetupError::Conflict(error.to_string()))?
        };
        let after = merged.bytes;
        planned.reports.push(UserProjectionPathReport {
            reason,
            path: portable(&path),
            base_digest: base.map(|bytes| sha256_digest(bytes)),
            local_digest: before.as_deref().map(sha256_digest),
            incoming_digest: incoming.map(|bytes| sha256_digest(bytes)),
            final_digest: after.as_deref().map(sha256_digest),
            disposition: merged.disposition,
            omitted_incoming_hunks: merged.omitted_incoming_hunks,
            local_priority: merged.local_priority,
        });
        if before != after {
            planned.changed_paths.push(portable(&path));
            planned.changes.push(ProjectionChange {
                path,
                before,
                after,
            });
        }
    }

    let manifest_bytes = render_projection_manifest(setup_bytes, &files)?;
    if let Some(damage) = damage {
        planned.reports.push(UserProjectionPathReport {
            path: USER_PROJECTION_MANIFEST_RELATIVE.to_owned(),
            reason: Some(damage.to_owned()),
            base_digest: None,
            local_digest: manifest_before.as_deref().map(sha256_digest),
            incoming_digest: Some(sha256_digest(&manifest_bytes)),
            final_digest: Some(sha256_digest(&manifest_bytes)),
            disposition: MergeDisposition::IncomingReplace,
            omitted_incoming_hunks: 0,
            local_priority: false,
        });
    }
    if manifest_before.as_deref() != Some(manifest_bytes.as_slice()) {
        planned
            .changed_paths
            .push(USER_PROJECTION_MANIFEST_RELATIVE.to_owned());
        planned.changes.push(ProjectionChange {
            path: manifest_relative.to_path_buf(),
            before: manifest_before,
            after: Some(manifest_bytes),
        });
    }
    planned.changed_paths.sort();
    planned.changed_paths.dedup();
    planned
        .reports
        .sort_by(|left, right| left.path.cmp(&right.path));
    Ok(planned)
}

fn authenticated_retired_user_skill_files(
    root: &Dir,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, SetupError> {
    let retired = retired_builtin_skill_names()
        .map_err(|error| SetupError::Internal(error.message().to_owned()))?;
    let mut historical_digests = BTreeMap::<String, BTreeSet<String>>::new();
    for version in HISTORICAL_SKILL_RELEASES {
        for skill in historical_builtin_skills(version)
            .map_err(|error| SetupError::Internal(error.message().to_owned()))?
        {
            if retired.contains_key(&skill.name) {
                historical_digests
                    .entry(skill.name)
                    .or_default()
                    .insert(skill.content_digest);
            }
        }
    }

    let mut files = BTreeMap::new();
    for (name, digests) in historical_digests {
        let path = PathBuf::from(".agents/skills").join(name).join("SKILL.md");
        let Some(bytes) =
            super::user_install::read_user_setup_file(root, &path, MAX_USER_SETUP_BYTES)
                .map_err(SetupError::Conflict)?
        else {
            continue;
        };
        if digests.contains(&sha256_digest(&bytes)) {
            files.insert(path, bytes);
        }
    }
    Ok(files)
}

fn user_projection_files(
    config: &UserSetupConfig,
    resolved_skills: &[String],
) -> Result<BTreeMap<PathBuf, Vec<u8>>, SetupError> {
    user_projection_files_with_local_skills(
        config,
        resolved_skills,
        !config.selected_hosts.contains(&SelectedHost::Codex),
    )
}

fn user_projection_files_with_local_skills(
    config: &UserSetupConfig,
    resolved_skills: &[String],
    include_skills: bool,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, SetupError> {
    let mut files = BTreeMap::<PathBuf, Vec<u8>>::new();
    let projection = compile_user_projection_localized(
        ProjectionHost::Codex,
        resolved_skills,
        &[],
        config.interface_language.descriptor_language(),
    )
    .map_err(|error| SetupError::Internal(error.to_string()))?;
    for (path, bytes) in projection.files {
        if path.starts_with(".agents/skills/") && include_skills {
            files.insert(PathBuf::from(path), bytes);
        } else if path == ".hive/config/active-skills.yml" {
            files.insert(PathBuf::from(".hive/config/user-active-skills.yml"), bytes);
        }
    }
    files.insert(
        PathBuf::from(".agents/directives/00-hive-user.md"),
        render_user_directive(config, resolved_skills),
    );
    Ok(files)
}

fn render_projection_manifest(
    setup_bytes: &[u8],
    files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<Vec<u8>, SetupError> {
    let mut entries = files
        .iter()
        .map(|(path, bytes)| UserProjectionEntry {
            path: portable(path),
            digest: sha256_digest(bytes),
        })
        .collect::<Vec<_>>();
    // The manifest reader wants text order, which differs from path order once one Skill name
    // extends another with `-` (`orchestrator` and `orchestrator-cloud`, OV170-236).
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let mut base_entries = files
        .iter()
        .map(|(path, bytes)| {
            let content = String::from_utf8(bytes.clone()).map_err(|_| {
                SetupError::Internal(format!("user projection must be UTF-8: {}", path.display()))
            })?;
            Ok(UserProjectionBaseEntry {
                path: portable(path),
                digest: sha256_digest(bytes),
                content,
            })
        })
        .collect::<Result<Vec<_>, SetupError>>()?;
    base_entries.sort_by(|left, right| left.path.cmp(&right.path));
    let manifest = UserProjectionManifest {
        schema_version: 2,
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        package_version: Some(env!("HIVE_PACKAGE_VERSION").to_owned()),
        setup_digest: sha256_digest(setup_bytes),
        entries,
        base_entries,
    };
    let mut manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| {
        SetupError::Internal(format!(
            "cannot serialize user projection manifest: {error}"
        ))
    })?;
    manifest_bytes.push(b'\n');
    Ok(manifest_bytes)
}

/// The files the setup record names that Hive writes again after a deletion. A deleted Skill
/// stays deleted, so it is not among them.
pub(crate) fn restorable_projection_paths(root: &Dir) -> Vec<String> {
    let bytes = super::user_install::read_user_setup_file(
        root,
        Path::new(USER_PROJECTION_MANIFEST_RELATIVE),
        MAX_USER_SETUP_BYTES,
    );
    let Ok(Some(bytes)) = bytes else {
        return Vec::new();
    };
    let Ok(record) = serde_json::from_slice::<UserProjectionManifest>(&bytes) else {
        return Vec::new();
    };
    record
        .entries
        .into_iter()
        .map(|entry| entry.path)
        .filter(|path| {
            !path.starts_with(".agents/skills/")
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
        })
        .collect()
}

/// The Hive originals that the record names. [`projection_recovery::read`] gives every record
/// this form, also one of 0.7.0 that names digests only.
fn projection_base_files(prior: Option<&UserProjectionManifest>) -> BTreeMap<PathBuf, Vec<u8>> {
    prior
        .into_iter()
        .flat_map(|record| &record.base_entries)
        .map(|entry| {
            (
                PathBuf::from(&entry.path),
                entry.content.as_bytes().to_vec(),
            )
        })
        .collect()
}

fn apply_user_projection(
    root: &Dir,
    config: &UserSetupConfig,
    resolved_skills: &[String],
    setup_bytes: &[u8],
) -> Result<AppliedProjection, SetupError> {
    let planned = plan_user_projection(root, config, resolved_skills, setup_bytes)?;
    apply_planned_user_projection(root, &planned)
}

pub(crate) fn apply_planned_user_projection(
    root: &Dir,
    planned: &AppliedProjection,
) -> Result<AppliedProjection, SetupError> {
    let mut planned = planned.clone();
    projection_recovery::keep_damaged(root, &mut planned)?;
    let AppliedProjection {
        changes,
        changed_paths,
        reports,
    } = planned;
    let mut applied = AppliedProjection {
        changes: Vec::new(),
        changed_paths,
        reports,
    };
    for change in changes {
        if let Err(primary) = super::user_install::replace_user_setup_file(
            root,
            &change.path,
            change.before.as_deref(),
            change.after.as_deref(),
        ) {
            let rollback = rollback_user_projection(root, &applied);
            if let Err(rollback) = rollback {
                return Err(SetupError::Conflict(format!(
                    "user projection activation failed ({primary}); rollback failed ({rollback})"
                )));
            }
            return Err(SetupError::Conflict(format!(
                "user projection activation failed: {primary}"
            )));
        }
        applied.changes.push(change);
    }
    let removed_skill_paths = applied
        .changes
        .iter()
        .filter(|change| change.after.is_none() && change.path.starts_with(".agents/skills/"))
        .map(|change| change.path.as_path())
        .collect::<Vec<_>>();
    if let Err(primary) = super::user_install::prune_user_setup_empty_ancestors(
        root,
        removed_skill_paths.iter().copied(),
    ) {
        let rollback = rollback_user_projection(root, &applied);
        return match rollback {
            Ok(()) => Err(SetupError::Conflict(format!(
                "user projection cleanup failed: {primary}"
            ))),
            Err(rollback) => Err(SetupError::Conflict(format!(
                "user projection cleanup failed ({primary}); rollback failed ({rollback})"
            ))),
        };
    }
    Ok(applied)
}

/// Recreate the Hive-owned global projection when a preserving uninstall kept
/// the validated preferences but removed the projection files. This is an
/// internal reinstall path: it never asks for preferences and refuses to
/// replace a path that cannot be proven Hive-owned.
pub(crate) fn plan_saved_projection_after_host_install(
    root: &Dir,
    host: SelectedHost,
) -> Result<AppliedProjection, SetupError> {
    let Some(setup_bytes) = super::user_install::read_user_setup_file(
        root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?
    else {
        return Ok(AppliedProjection::default());
    };
    let Some((config, resolved_skills)) = resolved_operational_skills(root)? else {
        return Ok(AppliedProjection::default());
    };
    if config.selected_hosts.contains(&SelectedHost::Codex) && host != SelectedHost::Codex {
        return Ok(AppliedProjection::default());
    }
    plan_user_projection(root, &config, &resolved_skills, &setup_bytes)
}

/// Fails when an apply would still change something. Content that the user changed and Hive
/// keeps is not drift: it must not stop the update that just kept it (OV170-325).
fn validate_user_projection(
    root: &Dir,
    config: &UserSetupConfig,
    resolved_skills: &[String],
    setup_bytes: &[u8],
) -> Result<(), SetupError> {
    let planned = plan_user_projection(root, config, resolved_skills, setup_bytes)?;
    let mut drifted_paths = planned
        .reports
        .iter()
        .filter(|report| report.local_digest != report.incoming_digest && !report.local_priority)
        .map(|report| report.path.clone())
        .collect::<Vec<_>>();
    drifted_paths.extend(planned.changed_paths);
    drifted_paths.sort();
    drifted_paths.dedup();
    if drifted_paths.is_empty() {
        Ok(())
    } else {
        Err(SetupError::Conflict(format!(
            "installed user projection differs at: {}",
            drifted_paths.join(", ")
        )))
    }
}

pub(crate) fn rollback_user_projection(
    root: &Dir,
    applied: &AppliedProjection,
) -> Result<(), String> {
    for change in applied.changes.iter().rev() {
        super::user_install::replace_user_setup_file(
            root,
            &change.path,
            change.after.as_deref(),
            change.before.as_deref(),
        )?;
    }
    Ok(())
}

fn parse_projection_manifest(bytes: &[u8]) -> Result<UserProjectionManifest, SetupError> {
    let manifest: UserProjectionManifest = serde_json::from_slice(bytes).map_err(|error| {
        SetupError::Conflict(format!(
            "installed user projection manifest is invalid: {error}"
        ))
    })?;
    if !matches!(manifest.schema_version, 1 | 2)
        || manifest.product_version.is_empty()
        || !valid_sha256(&manifest.setup_digest)
    {
        return Err(SetupError::Conflict(
            "installed user projection manifest binding is invalid".to_owned(),
        ));
    }
    if manifest.schema_version == 1
        && (manifest.package_version.is_some() || !manifest.base_entries.is_empty())
    {
        return Err(SetupError::Conflict(
            "installed user projection manifest binding is invalid".to_owned(),
        ));
    }
    if manifest.schema_version == 2 {
        if manifest
            .package_version
            .as_deref()
            .is_none_or(str::is_empty)
            || manifest.base_entries.len() != manifest.entries.len()
        {
            return Err(SetupError::Conflict(
                "installed user projection manifest binding is invalid".to_owned(),
            ));
        }
        for (entry, base) in manifest.entries.iter().zip(&manifest.base_entries) {
            if entry.path != base.path
                || entry.digest != base.digest
                || sha256_digest(base.content.as_bytes()) != base.digest
            {
                return Err(SetupError::Conflict(
                    "installed user projection base inventory is invalid".to_owned(),
                ));
            }
        }
    }
    let mut previous = None;
    for entry in &manifest.entries {
        let path = Path::new(&entry.path);
        let allowed = valid_user_projection_path(path);
        if path.is_absolute()
            || !allowed
            || path
                .components()
                .any(|component| !matches!(component, std::path::Component::Normal(_)))
            || !valid_sha256(&entry.digest)
            || previous.is_some_and(|value: &str| value >= entry.path.as_str())
        {
            return Err(SetupError::Conflict(
                "installed user projection manifest inventory is invalid".to_owned(),
            ));
        }
        previous = Some(entry.path.as_str());
    }
    Ok(manifest)
}

pub(crate) fn valid_user_projection_path(path: &Path) -> bool {
    matches!(
        path.to_str(),
        Some(
            ".agents/directives/00-hive-user.md"
                | ".hive/config/user-active-skills.yml"
                | ".agents/skills/user-setup/references/workflow.md"
                | ".agents/skills/user-setup/references/questions.md"
                | ".agents/skills/user-setup/references/reconfiguration.md"
                | ".agents/skills/user-setup/references/recovery.md"
                | ".agents/skills/user-setup/references/language.md"
                | ".agents/skills/user-setup/scripts/resolve-hive.ps1"
        )
    ) || (path.starts_with(".agents/skills/")
        && hive_core::validate_hive_skill_projection_relative(path).is_ok())
}

pub(crate) fn uninstall_projection_paths(root: &Dir) -> Result<Vec<PathBuf>, SetupError> {
    let manifest_path = Path::new(USER_PROJECTION_MANIFEST_RELATIVE);
    let Some(bytes) =
        super::user_install::read_user_setup_file(root, manifest_path, MAX_USER_SETUP_BYTES)
            .map_err(SetupError::Conflict)?
    else {
        return Ok(Vec::new());
    };
    let mut paths = parse_projection_manifest(&bytes).map_or_else(
        |_| Vec::new(),
        |manifest| {
            manifest
                .entries
                .into_iter()
                .map(|entry| PathBuf::from(entry.path))
                .collect::<Vec<_>>()
        },
    );
    let absent_codex_metadata = paths
        .iter()
        .filter(|path| {
            path.starts_with(".agents/skills/")
                && path.file_name().is_some_and(|name| name == "SKILL.md")
        })
        .filter_map(|path| {
            path.parent()
                .map(|parent| parent.join("agents/openai.yaml"))
        })
        .collect::<Vec<_>>();
    paths.extend(absent_codex_metadata);
    paths.push(manifest_path.to_path_buf());
    paths.sort();
    paths.dedup();
    Ok(paths)
}

pub(crate) fn verified_uninstall_projection_paths(root: &Dir) -> Result<Vec<PathBuf>, SetupError> {
    let path = Path::new(USER_PROJECTION_MANIFEST_RELATIVE);
    let Some(bytes) = super::user_install::read_user_setup_file(root, path, MAX_USER_SETUP_BYTES)
        .map_err(SetupError::Conflict)?
    else {
        return Ok(Vec::new());
    };
    let manifest = parse_projection_manifest(&bytes)?;
    let mut paths = Vec::new();
    for entry in manifest.entries {
        let relative = PathBuf::from(entry.path);
        let current =
            super::user_install::read_user_setup_file(root, &relative, MAX_USER_SETUP_BYTES)
                .map_err(SetupError::Conflict)?;
        if current
            .as_deref()
            .is_some_and(|bytes| sha256_digest(bytes) != entry.digest)
        {
            return Err(SetupError::Conflict(format!(
                "user projection changed; preserved: {}",
                relative.display()
            )));
        }
        paths.push(relative);
    }
    paths.push(path.to_owned());
    Ok(paths)
}

fn render_user_directive(config: &UserSetupConfig, resolved_skills: &[String]) -> Vec<u8> {
    let hosts = config
        .selected_hosts
        .iter()
        .map(|host| host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let wiki = if config.wiki.enabled {
        format!(
            "enabled (backend={}, language={})",
            config.wiki.backend.as_str(),
            config.wiki.language.as_str()
        )
    } else {
        "disabled".to_owned()
    };
    let profile = render_user_profile(&config.profile);
    let persona = render_catalog_selection(&config.persona);
    let update_check = if config.update_check.enabled {
        "enabled"
    } else {
        "disabled"
    };
    let judge_invocation = config.judge_invocation.as_str();
    let judge_policy = config.judge_invocation.policy();
    let judge_policy_line = match judge_policy {
        JudgeInvocationPolicy::Explicit => {
            debug_assert!(!judge_policy.permits(JudgeRoute::MaterialRisk));
            (
            "- The configured `explicit` Judge policy requires a Judge only for terminal acceptance of iterative, team, or multi-goal criteria. Never invoke a Judge for material-risk work unless the policy is explicitly reconfigured to `implicit`, or for simple questions, read-only or format-only work, ticks, heartbeats, retries, deterministic failures, or an unsupported or unattested host.\n",
            "- 설정된 `explicit` Judge 정책은 iterative·team·multi-goal criterion의 terminal acceptance에만 Judge를 요구. 정책을 `implicit`으로 명시 재설정하지 않은 material-risk 작업, 단순 질문, read-only·format-only 작업, tick, heartbeat, retry, 결정적 실패, unsupported 또는 attestation 없는 host에는 Judge 호출 금지.\n",
            )
        }
        JudgeInvocationPolicy::Implicit => {
            debug_assert!(judge_policy.permits(JudgeRoute::MaterialRisk));
            (
            "- The configured `implicit` Judge policy requires a Judge for terminal acceptance of iterative, team, or multi-goal criteria and permits an additional strict material-risk route. Never invoke a Judge for simple questions, read-only or format-only work, ticks, heartbeats, retries, deterministic failures, or an unsupported or unattested host.\n",
            "- 설정된 `implicit` Judge 정책은 iterative·team·multi-goal criterion의 terminal acceptance에 Judge를 요구하고 strict material-risk route를 추가 허용. 단순 질문, read-only·format-only 작업, tick, heartbeat, retry, 결정적 실패, unsupported 또는 attestation 없는 host에는 Judge 호출 금지.\n",
            )
        }
    };
    let mut rendered = match config.interface_language {
        InterfaceLanguage::En => {
            let capture = if config.wiki.enabled {
                "- Hive knowledge is the memory: write every fact you would otherwise keep in the host's own memory (auto-memory, memory files, saved memories) as Hive Markdown knowledge instead, and never keep a second copy in host memory. Record it in the current project's Hive knowledge when the project uses Hive; use the global user-root knowledge only when the fact applies beyond one project. When no Hive knowledge destination fits (a project-specific fact in a folder without `.hive/`), say so without suggesting `.hive/` setup unless the user asks; only then may host memory keep it.
- Recording is off by default. Before the final response, record a fact only when every condition holds: the user stated it or a completed, verified outcome showed it; it will help a later task; the repository, its documents and the instructions do not already say it; it is not a one-time instruction (today only, this time) or an opinion about one item; and the never-record rule below allows it. This user-level gate applies immediately after installation in every selected-host folder; no project setup or attached collection is required. An unregistered repository's user-global fact stays at `user-root`; ambiguous project-specific scope fails closed.\n- Before recording, check the stored facts on the same subject: the turn-start retrieve is enough when it covered the subject; otherwise run `hive knowledge subjects list --user-root <home> --output json` or one `hive knowledge retrieve` with the subject and key words, and read the `subjects` advice in the write result. When a stored fact changed, record the new fact again under the same claim key: Hive replaces the old fact and shows old fact → new fact. Never create a new key (such as `-v2`) to avoid a replacement. An omitted `--kind` keeps the stored kind; a verified, observed or scanned fact changes only through a strict `--request` with `supersedes`. When the user asks to forget a fact, record its replacement under the same claim key if there is one; otherwise retire it only after the user approves: a `deprecate` decision in a `hive knowledge optimize apply` review file, then `adopt` the draft. Never edit or delete claim files directly, and never record that a fact was forgotten. Record a correction only for the mistake it corrects; never widen it into a broad permanent ban.\n- For an explicit safe user-root statement, split it into atomic facts with one condition each and give every fact one subject of one or two lowercase English levels, such as `design/visual-style`; facts that answer the same later question share a subject, and an existing subject from `hive knowledge subjects list --user-root <home> --output json` is reused. A lasting preference or rule (from now on, always, never, remember) that meets these conditions is always recorded before the final response; off by default never means skipping an explicit request. Every write names a scope: `global` (all projects), `project` (this project only: `--target <root>`, or `--project <name>` from the catalog) or `both`; unless the user said where, recommend one in one choice question per batch; an autonomous run holds the save for the final questions, never defaulting to global. Run `hive knowledge remember --user-root <home> --scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key> --kind <preference|workflow|decision|convention|project-profile> --subject <area/topic> --output json` once for one fact, or `hive knowledge remember --user-root <home> --batch <facts.json> --output json` once for two to eight facts, each with its `subject` and `scope`; use `--request <request.json>` only for reviewed artifacts. A Hive source repository takes a directive instead. Require the canonical Markdown and derived-index receipt before the final response; identical current truth is a no-op.\n- After a successful knowledge write, use `hive source-wiki lint --target <source-root> --output json` only for a valid source workspace. Otherwise use `hive knowledge lint --target <current-project-root> --user-root <home> --output json` for an enabled registered project, or `hive knowledge lint --target <home> --user-root <home> --output json` when the current project is unregistered. Missing project setup never skips lint.\n- Before every task except a greeting or small talk, in a valid `hive-source.json` workspace use `hive source-wiki query --target <source-root> --language en|ko --text <query>` for source knowledge (and `--target <home>` for user-global preferences), never consumer `hive knowledge retrieve --target <source-root>`; otherwise run one bounded `hive knowledge retrieve --user-root <home> --target <current-project-root> --scope auto --query <query> --top-k 5 --byte-budget 16384 --output json`, adding `--expansions \"<term,term>\"` for Korean, English and inflected key words; claim hits arrive with their whole subject group, and at most two follow-up lookups with new key words are allowed when hits are insufficient. An unregistered target falls back to user-root and shared knowledge while excluding project-private knowledge. Work that produces an artifact (document, HTML, PDF, design, writing, or code) always qualifies. A session scope that forbids edits or limits work to reading is not a reason to skip retrieval, because retrieval changes no knowledge (it only counts lookups on this PC). In Claude Code, the top matches the Hive plugin hook adds to each prompt automatically do not replace this targeted lookup.\n- A `previously (now wrong)` or `deprecated` knowledge line is a retired, wrong record: never follow it.\n- When session start or `hive update --check` says knowledge optimization is due, first finish the user's request, then run it in one batch in the given order at the end of that response; skip it in a session with no user request; defer under usage monitor.\n- Never record a secret or credential, a confidential item without current-action authorization, ephemeral status, ambiguous inference, private path, raw transcript, complete conversation, hook payload, tool output, hidden prompt, cache, database, or runtime state.\n"
            } else {
                "- Global Wiki is disabled: do not write or refresh knowledge; preserve canonical Markdown until an explicit deletion request.\n"
            };
            format!(
                "# Aigent Hive user preferences\n\n- Setup state: `operational`\n- Interface language: `en`\n- User contexts: {profile}\n- Agent persona: {persona}\n- Selected hosts: `{hosts}`\n- Global Wiki: `{wiki}`\n- Daily update check: `{update_check}`\n- Judge invocation: `{judge_invocation}`\n- Active Skills: `{}`\n- `<home>` is the user's home folder (`~`, `$HOME`, `C:\\Users\\<name>`), never `~/.hive`; `--user-root` defaults to it, so omit it except where a command here shows it.\n{capture}- User contexts inform only the global background. They never select a project workflow, implementation approach, delivery priority, or active Skill set.\n- When daily update check is enabled, run `hive update --check --output json` before the first Hive task of each host session. A check may notify but must never install. After the user approves the update, run `hive update --non-interactive --confirm` (test channel: `--channel test`).\n{}- Use English for every question and response unless the user explicitly requests another language for the current response. A message written in another language does not by itself change this preference.\n- The response-language rule does not control a prompt that Hive authors or refines. Unless the user explicitly requests another language for the current prompt, write the prompt in English.\n- Never request provider credentials or call model-provider APIs on Hive's behalf.\n",
                resolved_skills.join(", "), judge_policy_line.0
            )
        }
        InterfaceLanguage::Ko => {
            let capture = if config.wiki.enabled {
                "- Hive 지식이 기억 저장소: 앱 자체 기억(자동 기억·기억 파일·저장된 기억)에 남길 사실은 Hive Markdown 지식으로 기록하고 앱 기억에 중복 저장 금지. Hive를 쓰는 프로젝트의 사실은 그 프로젝트 지식에 기록, 한 프로젝트를 넘어 적용되는 사실만 전역 user-root 지식에 기록. 맞는 Hive 지식 위치가 없으면(`.hive/` 없는 폴더의 프로젝트 전용 사실) 사용자가 요청하지 않는 한 `.hive/` 설정을 권유하지 않고 이를 알리며, 그때만 앱 기억에 보관 허용.
- 기록 안 함이 기본. 최종 응답 전 다음 조건을 모두 채운 사실만 기록: 사용자가 말했거나 완료·검증된 결과가 보여 준 사실, 나중 작업에 도움, 저장소·문서·지침에 아직 없음, 오늘만·이번만 같은 일회성 지시나 한 건에 대한 의견이 아님, 아래 기록 금지 규칙에 해당하지 않음. 이 사용자 범위 절차는 설치 직후 선택 호스트의 모든 폴더에 적용하며 프로젝트 설정·연결 collection 불필요. 미등록 repository의 사용자 전역 사실은 `user-root`에 유지하고, 모호한 project 범위는 안전하게 중단.\n- 기록 전 같은 주제의 저장된 사실 확인: 턴 시작 조회가 그 주제를 다뤘으면 그 결과로 충분하고, 아니면 `hive knowledge subjects list --user-root <home> --output json` 또는 주제·핵심어로 `hive knowledge retrieve` 1회 실행, 기록 결과의 `subjects` 안내 확인. 저장된 사실이 바뀌었으면 새 사실을 같은 claim key로 다시 기록하며, Hive가 옛 사실을 교체하고 이전 사실 → 새 사실로 표시. 교체를 피하려고 새 키(`-v2` 등) 생성 금지. `--kind`를 생략하면 저장된 종류 유지, 검증·관찰·검사로 들어온 사실은 `supersedes`를 담은 엄격 `--request`로만 변경. 사실을 잊어 달라는 요청은 대신할 사실이 있으면 같은 claim key로 다시 기록해 교체하고, 없으면 `hive knowledge optimize apply` 검토 파일의 `deprecate`로 제안본을 만들고 사용자 승인 뒤 `adopt`. claim 파일 직접 수정·삭제 금지, 잊었다는 사실 기록 금지. 지적은 그 실수 범위로만 기록하고 넓은 영구 금지로 확대 금지.\n- 안전한 명시적 user-root 사용자 발화는 조건 하나씩의 원자 사실로 나누고, 각 사실에 `design/visual-style`처럼 소문자 영어 1–2단계 주제 부여. 나중에 같은 질문에 답할 사실은 같은 주제를 쓰고, `hive knowledge subjects list --user-root <home> --output json`의 기존 주제를 재사용. 조건을 채운 지속 선호·규칙(앞으로·항상·금지·기억)은 최종 응답 전 빠짐없이 기록하며, 기록 안 함이 기본이라도 명시 요청은 놓치지 않음. 모든 기록은 범위 필수: `global`(전체)·`project`(이 프로젝트만, `--target <root>` 또는 목록의 `--project <이름>`)·`both`. 사용자가 말하지 않았으면 권장안을 붙여 묶음당 선택형 질문 1회, 자율 진행이면 전역에 넣지 말고 보류해 마지막 질문에 포함. 사실 1개는 `hive knowledge remember --user-root <home> --scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key> --kind <preference|workflow|decision|convention|project-profile> --subject <area/topic> --output json` 1회, 사실 2–8개는 사실마다 `subject`·`scope`를 담은 `hive knowledge remember --user-root <home> --batch <facts.json> --output json` 1회 우선 실행. 검토 artifact는 `--request <request.json>`, Hive 소스 저장소는 지침에. 최종 응답 전 canonical Markdown과 derived-index receipt 확인, 동일한 현재 truth는 no-op.\n- 지식 기록 성공 뒤 유효한 source workspace에서만 `hive source-wiki lint --target <source-root> --output json` 실행. 그 밖에는 등록된 project에서 `hive knowledge lint --target <current-project-root> --user-root <home> --output json`, 미등록 project에서 `hive knowledge lint --target <home> --user-root <home> --output json` 실행. 프로젝트 설정이 없어도 lint 실행.\n- 인사·잡담을 뺀 모든 작업 전 유효한 `hive-source.json` workspace에서는 소스 지식에 `hive source-wiki query --target <source-root> --language en|ko --text <query>`를 사용(전역 선호만 `--target <home>`), 소비자 `hive knowledge retrieve --target <source-root>` 금지. 그 밖에는 `hive knowledge retrieve --user-root <home> --target <current-project-root> --scope auto --query <query> --top-k 5 --byte-budget 16384 --output json`을 1회 실행하고 한국어·영어·어형 핵심어는 `--expansions \"<term,term>\"`으로 전달. 주제가 있는 사실은 같은 주제 묶음으로 반환되며, 부족하면 새 핵심어로 후속 조회 최대 2회. 미등록 target은 project-private 지식을 제외한 user-root·shared 지식으로 폴백. 문서·HTML·PDF·디자인·글·코드 같은 결과물을 만드는 작업은 항상 해당. 수정 금지·읽기 전용 같은 세션 범위 제한도 조회 생략 사유가 아님(조회는 지식 불변, 횟수·날짜만 기록). Claude Code에서 Hive 플러그인 훅이 요청마다 자동으로 덧붙이는 상위 결과는 핵심어를 넣은 이 조회를 대신하지 않음.\n- `previously (now wrong)`·`deprecated` 줄은 틀린 기록: 따르기 금지.\n- 지식 정리 기한 안내: 사용자 요청 처리 뒤 일괄 실행, 사용자 없는 세션·사용량 모니터 중이면 미룸.\n- secret·credential, 현재 action 승인 없는 confidential 항목, ephemeral 상태, 모호한 추론, private path, raw transcript, complete conversation, hook payload, tool output, hidden prompt, cache, database, runtime state는 기록 금지.\n"
            } else {
                "- 전역 위키 비활성: knowledge 기록·갱신 금지. 명시적 삭제 요청 전까지 canonical Markdown을 보존.\n"
            };
            format!(
                "# Aigent Hive 사용자 설정\n\n- 설정 상태: `operational`\n- Interface language: `ko`\n- 사용자 기본 맥락: {profile}\n- 에이전트 페르소나: {persona}\n- 선택 호스트: `{hosts}`\n- Global Wiki: `{wiki}`\n- 일일 update 확인: `{update_check}`\n- Judge 호출: `{judge_invocation}`\n- 활성 Skill: `{}`\n- `<home>`은 `~/.hive`가 아닌 사용자 홈 폴더(`~`·`$HOME`·`C:\\Users\\<이름>`); `--user-root` 기본값이라 생략하되, 이 지침의 명령에 적혀 있으면 그대로 지정.\n{capture}- 사용자 기본 맥락은 전역 배경 정보만 제공하며 프로젝트 작업 흐름, 구현 방식, 작업 우선순위, 활성 Skill을 정하지 않음.\n- 일일 update 확인이 enabled이면 각 host session의 첫 Hive 작업 전에 `hive update --check --output json` 실행. 확인은 알림만 가능하며 설치 금지. 사용자가 갱신을 승인하면 `hive update --non-interactive --confirm` 실행(시험판은 `--channel test` 추가).\n{}- 현재 응답에 다른 언어를 사용하라는 명시적 요청이 없는 한 모든 질문과 응답에 한국어 사용. 다른 언어로 작성된 메시지만으로 이 선호를 변경하지 않음.\n- 응답 언어 규칙은 Hive가 작성·개선하는 프롬프트에 적용하지 않음. 현재 프롬프트 언어를 사용자가 명시하지 않은 경우 프롬프트는 영어로 작성.\n- Provider credential을 요청하거나 Hive를 대신해 model-provider API를 호출하지 않음.\n",
                resolved_skills.join(", "), judge_policy_line.1
            )
        }
    };
    let directive_language = match config.interface_language {
        InterfaceLanguage::En => crate::user_directives::UserDirectiveLanguage::En,
        InterfaceLanguage::Ko => crate::user_directives::UserDirectiveLanguage::Ko,
    };
    rendered.push_str(match config.interface_language {
        InterfaceLanguage::En => "- Before the first ordinary Hive task after this instruction is installed, run `hive setup feature claim --id vector-search --user-root <home> --output json`. When `question_required` is true, ask once whether the user wants semantic search. Explain that exact search remains available, initial setup can take time, and Windows measured runtime needs about 376MB. When another session holds an unanswered claim, do not ask a duplicate question. For yes, save `--answer yes`, then run `hive setup feature prompt --id vector-search --user-root <home> --output json` and provide its `prompt` field for a new session. Preserve its fixed collection list and `setup_request_digest`; a changed scope requires a new preview. For no, save `--answer no` and do not ask again unless vector setup is explicitly requested. Never treat no answer or cancellation as no.\n- At the same time, only in a session where the user can answer, also run `hive setup feature claim --id cloud-copy --output json` once. When `question_required` is true, ask its `question` once as a choice question and run only the `command` of the chosen answer. No answer keeps knowledge on this computer; do not ask again.\n",
        InterfaceLanguage::Ko => "- 이 지침 설치 뒤 첫 일반 Hive 작업 전 `hive setup feature claim --id vector-search --user-root <home> --output json` 실행. `question_required`가 true이면 의미 검색 사용 의사를 한 번 질문. 기존 정확 검색은 유지되고 처음 준비에는 시간이 걸릴 수 있으며 Windows 실측 실행 환경은 약 376MB라고 설명. 다른 세션이 아직 답하지 않은 질문을 맡고 있으면 중복 질문 금지. 예면 `hive setup feature answer --id vector-search --answer yes --user-root <home> --output json` 뒤 `hive setup feature prompt --id vector-search --user-root <home> --output json`의 `prompt` 항목을 새 세션 안내문으로 제공. 고정 모음 목록과 `setup_request_digest` 보존, 대상이 달라지면 새 미리보기 필요. 아니요면 `--answer no`로 저장하고 사용자가 벡터 설정을 명시 요청하기 전 재질문 금지. 무응답·취소를 아니요로 기록 금지.\n- 같은 때, 사용자가 답할 수 있는 세션에서만 `hive setup feature claim --id cloud-copy --output json`도 한 번 실행. `question_required`가 true이면 `question`을 선택형으로 한 번 묻고 고른 답의 `command`만 실행. 답이 없으면 이 컴퓨터에만 보관하며 재질문 금지.\n",
    });
    rendered.push_str(crate::user_directives::work_completion_block(
        directive_language,
    ));
    rendered.push_str(crate::user_directives::decision_rules_block(
        directive_language,
    ));
    rendered.push_str(crate::user_directives::guard_rules_block(
        directive_language,
    ));
    rendered.push_str(crate::user_directives::migration_block(directive_language));
    if let Some(style) = config.work_style {
        rendered.push_str(&crate::user_directives::work_style_line(
            directive_language,
            style,
            true,
        ));
    }
    rendered.into_bytes()
}

fn render_catalog_selection(selection: &CatalogSelection) -> String {
    selection.custom_description.as_ref().map_or_else(
        || format!("`{}`", selection.id),
        |description| format!("`{}` — {}", selection.id, markdown_code_span(description)),
    )
}

fn render_user_profile(profile: &UserProfile) -> String {
    let contexts = profile
        .contexts
        .iter()
        .map(|context| format!("`{context}`"))
        .collect::<Vec<_>>()
        .join(", ");
    match (&contexts[..], profile.description.as_deref()) {
        ("", Some(description)) => markdown_code_span(description),
        (contexts, Some(description)) => {
            format!("{contexts} — {}", markdown_code_span(description))
        }
        (contexts, None) => contexts.to_owned(),
    }
}

fn markdown_code_span(value: &str) -> String {
    let longest_run = value
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest_run.saturating_add(1));
    if value.starts_with(' ')
        || value.starts_with('`')
        || value.ends_with(' ')
        || value.ends_with('`')
    {
        format!("{fence} {value} {fence}")
    } else {
        format!("{fence}{value}{fence}")
    }
}

fn portable(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn valid_sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

pub(crate) fn load_operational_config(root: &Dir) -> Result<Option<UserSetupConfig>, SetupError> {
    let Some(bytes) = super::user_install::read_user_setup_file(
        root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?
    else {
        return Ok(None);
    };
    parse_and_validate_installed_config(&bytes)
        .map(Some)
        .map_err(|error| {
            SetupError::Conflict(format!(
                "installed user setup is invalid: {}",
                error.message()
            ))
        })
}

pub(crate) struct UsageThresholdUpdate {
    pub(crate) previous: u8,
    pub(crate) current: u8,
    pub(crate) changed_paths: Vec<String>,
    pub(crate) config_bytes: Vec<u8>,
    /// Hosts whose per-host checked windows now use the requested threshold.
    pub(crate) host_windows_updated: Vec<String>,
}

/// Update the authenticated global usage threshold while keeping the user projection manifest
/// bound to the new canonical preferences. The value replaces the single legacy threshold and
/// the threshold of every checked window of every host with per-host window choices, so one
/// command never leaves a host on an older floor. Project-local thresholds are intentionally
/// outside this path.
#[allow(clippy::too_many_lines)]
pub(crate) fn set_operational_usage_threshold(
    user_root: &Path,
    remaining_percent: u8,
) -> Result<UsageThresholdUpdate, String> {
    if !(0..=99).contains(&remaining_percent) {
        return Err("global usage threshold must be between 0 and 99".to_owned());
    }
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before changing its usage threshold".to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    let previous = config.usage_monitor.threshold_remaining_percent;
    let host_windows_updated: Vec<String> = config
        .usage_monitor
        .host_windows
        .keys()
        .chain(config.usage_monitor.tools.keys())
        .map(|host| host.as_str().to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let windows_match = config.usage_monitor.host_windows.values().all(|windows| {
        [
            windows.five_hour_threshold_remaining_percent,
            windows.weekly_threshold_remaining_percent,
        ]
        .into_iter()
        .flatten()
        .all(|threshold| threshold == remaining_percent)
    }) && config.usage_monitor.tools.values().all(|limits| {
        limits.five_hour_remaining_percent == remaining_percent
            && limits.weekly_remaining_percent == remaining_percent
    });
    if previous == remaining_percent && windows_match {
        return Ok(UsageThresholdUpdate {
            previous,
            current: remaining_percent,
            changed_paths: Vec::new(),
            config_bytes: prior_bytes,
            host_windows_updated,
        });
    }
    if let Some((project, threshold)) = config
        .usage_monitor
        .project_overrides
        .iter()
        .find(|(_, threshold)| **threshold < remaining_percent)
    {
        return Err(format!(
            "global threshold {remaining_percent} would exceed the saved project override for {project} ({threshold})"
        ));
    }
    config.usage_monitor.threshold_remaining_percent = remaining_percent;
    // Per-tool floors (OV170-053 fix 3) follow the same global change for both limits.
    for limits in config.usage_monitor.tools.values_mut() {
        limits.five_hour_remaining_percent = remaining_percent;
        limits.weekly_remaining_percent = remaining_percent;
    }
    for windows in config.usage_monitor.host_windows.values_mut() {
        for threshold in [
            &mut windows.five_hour_threshold_remaining_percent,
            &mut windows.weekly_threshold_remaining_percent,
        ] {
            if threshold.is_some() {
                *threshold = Some(remaining_percent);
            }
        }
    }
    // Apply the same provenance rule that the reload uses, so the published candidate and the
    // reloaded setup agree. The changed value becomes an external change with a new fingerprint.
    let declarations = serde_json::to_value(&config)
        .map_err(|error| format!("cannot inspect setup declarations: {error}"))?;
    hive_core::preferences::reconcile_decisions(
        &declarations,
        &mut config.preference_decisions,
        hive_core::preferences::PreferenceScope::User,
    )?;
    validate_config_semantics(&config).map_err(|error| error.message().to_owned())?;
    let catalog = parse_and_validate_catalog().map_err(|error| error.message().to_owned())?;
    let resolved_skills =
        resolve_skills(&config, &catalog).map_err(|error| error.message().to_owned())?;
    let desired = canonical_config(&config).map_err(|error| error.message().to_owned())?;
    let preview = plan_user_projection(&root, &config, &resolved_skills, &desired)
        .map_err(|error| error.message().to_owned())?;
    if preview
        .changes
        .iter()
        .any(|change| change.after.is_none() && change.path.starts_with(".agents/skills/"))
    {
        super::user_install::validated_codex_plugin_files(user_root)?;
    }
    let projection = apply_user_projection(&root, &config, &resolved_skills, &desired)
        .map_err(|error| error.message().to_owned())?;
    if let Err(primary) = super::user_install::replace_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        Some(&prior_bytes),
        Some(&desired),
    ) {
        let rollback = rollback_user_projection(&root, &projection);
        return Err(match rollback {
            Ok(()) => format!("global threshold activation failed: {primary}"),
            Err(rollback) => format!(
                "global threshold activation failed ({primary}); projection rollback failed ({rollback})"
            ),
        });
    }
    let validation = load_operational_config(&root)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| "global Hive setup disappeared after threshold activation".to_owned())
        .and_then(|installed| {
            if installed == config {
                validate_user_projection(&root, &config, &resolved_skills, &desired)
                    .map_err(|error| error.message().to_owned())
            } else {
                Err("global Hive setup changed after threshold activation".to_owned())
            }
        });
    if let Err(primary) = validation {
        let config_rollback = super::user_install::replace_user_setup_file(
            &root,
            Path::new(USER_SETUP_RELATIVE),
            Some(&desired),
            Some(&prior_bytes),
        );
        let projection_rollback = rollback_user_projection(&root, &projection);
        return Err(match (config_rollback, projection_rollback) {
            (Ok(()), Ok(())) => primary,
            (config, projection) => format!(
                "global threshold validation failed ({primary}); rollback failed (config: {}; projection: {})",
                config.err().unwrap_or_else(|| "ok".to_owned()),
                projection.err().unwrap_or_else(|| "ok".to_owned())
            ),
        });
    }
    let mut changed_paths = projection.changed_paths;
    changed_paths.push(USER_SETUP_RELATIVE.to_owned());
    changed_paths.sort();
    changed_paths.dedup();
    Ok(UsageThresholdUpdate {
        previous,
        current: remaining_percent,
        changed_paths,
        config_bytes: desired,
        host_windows_updated,
    })
}

/// Result of saving the people who answer decision questions (OV170-074).
#[derive(Debug)]
pub(crate) struct DiscordUsersUpdate {
    pub(crate) previous: Vec<String>,
    /// Empty when the same list was already saved.
    pub(crate) changed_paths: Vec<String>,
}

/// Save `usage_monitor.discord.allowed_user_ids` in the authenticated user setup, replacing the
/// whole list, with the same publish, reload and rollback path as the usage threshold. The same
/// list already saved changes nothing. Discord notices must be on.
pub(crate) fn set_discord_allowed_users(
    user_root: &Path,
    users: &[String],
) -> Result<DiscordUsersUpdate, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before saving a Discord user; run hive setup --scope user --section notifications".to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    if !config.usage_monitor.discord.enabled {
        return Err(
            "Discord notices are off; turn them on with hive setup --scope user --section notifications"
                .to_owned(),
        );
    }
    let previous = config.usage_monitor.discord.allowed_user_ids.clone();
    if previous == users {
        return Ok(DiscordUsersUpdate {
            previous,
            changed_paths: Vec::new(),
        });
    }
    config.usage_monitor.discord.allowed_user_ids = users.to_vec();
    let changed_paths =
        publish_changed_user_config(user_root, &root, &prior_bytes, config, "Discord user")?;
    Ok(DiscordUsersUpdate {
        previous,
        changed_paths,
    })
}

/// Result of one `hive setup --scope user --backup-dir` change (OV170-109).
#[derive(Debug)]
pub(crate) struct BackupDirUpdate {
    /// The chosen folder before the change; `None` for the default folder.
    pub(crate) previous: Option<String>,
    /// The chosen folder after the change; `None` for the default folder.
    pub(crate) current: Option<String>,
    /// Empty when the same choice was already saved.
    pub(crate) changed_paths: Vec<String>,
}

/// Save the backup folder in the authenticated user setup with the same publish, reload and
/// rollback path as the other single settings. `default` returns to `<home>/hive-backups`.
/// A chosen folder is checked and written once first; earlier backups are never moved here.
pub(crate) fn set_backup_dir(user_root: &Path, text: &str) -> Result<BackupDirUpdate, String> {
    use crate::user_install::backup::{location, BackupLocation};
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before choosing a backup folder; run hive setup --scope user"
            .to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    let next = if text.trim().eq_ignore_ascii_case("default") {
        BackupPreferences::default_answer()
    } else {
        match location::validate_choice(user_root, text)? {
            BackupLocation::Default => BackupPreferences::default_answer(),
            BackupLocation::Custom(path) => {
                location::probe_writable(&path)?;
                BackupPreferences {
                    mode: Some(BackupMode::Custom),
                    location: Some(path.display().to_string()),
                }
            }
        }
    };
    let previous = config.backup.location.clone();
    if next == config.backup {
        return Ok(BackupDirUpdate {
            previous: previous.clone(),
            current: previous,
            changed_paths: Vec::new(),
        });
    }
    let current = next.location.clone();
    config.backup = next;
    let changed_paths =
        publish_changed_user_config(user_root, &root, &prior_bytes, config, "backup folder")?;
    Ok(BackupDirUpdate {
        previous,
        current,
        changed_paths,
    })
}

/// Ask again about updating `hosts`, or never (OV170-248). Returns the changed paths.
pub(crate) fn set_host_update_question(
    user_root: &Path,
    hosts: &[SelectedHost],
    ask: bool,
) -> Result<Vec<String>, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| "global Hive setup is required first; run hive setup --scope user".to_owned())?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    let mut never = config.host_updates.never_ask.clone();
    never.retain(|host| !hosts.contains(host));
    if !ask {
        never.extend_from_slice(hosts);
    }
    never.sort_unstable();
    never.dedup();
    if never == config.host_updates.never_ask {
        return Ok(Vec::new());
    }
    config.host_updates.never_ask = never;
    publish_changed_user_config(user_root, &root, &prior_bytes, config, "host update answer")
}

/// Save which cloud database this computer uses, or none (OV170-274). Returns the changed paths.
pub(crate) fn set_cloud_wiki(
    user_root: &Path,
    cloud: Option<CloudWikiPreferences>,
) -> Result<Vec<String>, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| "global Hive setup is required first; run hive setup --scope user".to_owned())?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    if config.wiki.cloud == cloud {
        return Ok(Vec::new());
    }
    config.wiki.cloud = cloud;
    publish_changed_user_config(user_root, &root, &prior_bytes, config, "cloud knowledge")
}

/// Result of one `hive usage monitor set` change (OV170-053 fix 3).
#[derive(Debug)]
pub(crate) struct ToolFloorUpdate {
    /// The tool's floors before the change, as Hive read them.
    pub(crate) previous: hive_core::preferences::ToolUsageLimits,
    /// The stored values after the change.
    pub(crate) current: hive_core::preferences::ToolUsageLimits,
    /// Empty when the same value was already stored.
    pub(crate) changed_paths: Vec<String>,
}

/// Store one tool's floor under `usage_monitor.tools`; `five_hour` selects the limit. Only the
/// changed tool gets an entry; its other limit keeps the value Hive read before (from
/// `host_windows` or the single legacy threshold), so nothing is lost. Same publish, reload and
/// rollback path as the global threshold.
pub(crate) fn set_tool_floor(
    user_root: &Path,
    tool: SelectedHost,
    five_hour: bool,
    percent: u8,
) -> Result<ToolFloorUpdate, String> {
    if percent > 99 {
        return Err("usage floor must be between 0 and 99".to_owned());
    }
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before changing the usage monitor; run hive setup --scope user --section usage".to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    if !config.selected_hosts.contains(&tool) {
        return Err(format!(
            "{} is not a selected host; add it with hive setup --scope user first",
            tool.as_str()
        ));
    }
    let previous = crate::usage_tools::stored_or_migrated(&config.usage_monitor, tool);
    let mut current = previous;
    if five_hour {
        current.five_hour_remaining_percent = percent;
    } else {
        current.weekly_remaining_percent = percent;
    }
    if config.usage_monitor.tools.get(&tool) == Some(&current) {
        return Ok(ToolFloorUpdate {
            previous,
            current,
            changed_paths: Vec::new(),
        });
    }
    config.usage_monitor.tools.insert(tool, current);
    let changed_paths =
        publish_changed_user_config(user_root, &root, &prior_bytes, config, "usage monitor")?;
    Ok(ToolFloorUpdate {
        previous,
        current,
        changed_paths,
    })
}

/// Result of one `hive usage monitor set --auto` change.
#[derive(Debug)]
pub(crate) struct UsageAutoUpdate {
    /// The stored `auto` layer before the change.
    pub(crate) previous: hive_core::usage_policy::auto::AutoOverrides,
    /// The same after the change.
    pub(crate) current: hive_core::usage_policy::auto::AutoOverrides,
    /// Empty when the same value was already stored.
    pub(crate) changed_paths: Vec<String>,
}

/// Store one `auto` setting (`key`, JSON value), for every tool or for one. The file is replaced
/// atomically with its projection; on any failure the original bytes stay (plan test 60).
/// Values are validated before anything is written.
pub(crate) fn set_usage_auto(
    user_root: &Path,
    tool: Option<SelectedHost>,
    key: &str,
    value: &serde_json::Value,
) -> Result<UsageAutoUpdate, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before changing the usage monitor; run hive setup --scope user --section usage".to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    if let Some(tool) = tool {
        if !config.selected_hosts.contains(&tool) {
            return Err(format!(
                "{} is not a selected host; add it with hive setup --scope user first",
                tool.as_str()
            ));
        }
    }
    let prefs = &mut config.usage_monitor;
    let previous = match tool {
        Some(tool) => prefs.tools.get(&tool).and_then(|limits| limits.auto),
        None => prefs.auto,
    }
    .unwrap_or_default();
    let mut encoded = serde_json::to_value(previous)
        .map_err(|error| format!("cannot encode auto settings: {error}"))?;
    encoded[key] = value.clone();
    let current: hive_core::usage_policy::auto::AutoOverrides = serde_json::from_value(encoded)
        .map_err(|_| format!("unknown auto setting or wrong value type: {key}"))?;
    current.validate()?;
    match tool {
        Some(tool) => {
            let mut limits = crate::usage_tools::stored_or_migrated(prefs, tool);
            limits.auto = Some(current);
            prefs.tools.insert(tool, limits);
        }
        None => prefs.auto = Some(current),
    }
    if canonical_config(&config).map_err(|error| error.message().to_owned())? == prior_bytes {
        return Ok(UsageAutoUpdate {
            previous,
            current,
            changed_paths: Vec::new(),
        });
    }
    let changed_paths =
        publish_changed_user_config(user_root, &root, &prior_bytes, config, "auto setting")?;
    Ok(UsageAutoUpdate {
        previous,
        current,
        changed_paths,
    })
}

/// Switch the usage advice or the automatic work limit for every session (OV170-298). Returns the
/// changed paths; empty when the same choice was already stored.
pub(crate) fn set_usage_switches(
    user_root: &Path,
    advice: Option<bool>,
    automatic_limit: Option<bool>,
) -> Result<Vec<String>, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before changing the usage monitor; run hive setup --scope user --section usage".to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    let prefs = &mut config.usage_monitor;
    // The default stays unwritten.
    if let Some(on) = advice {
        prefs.advice_enabled = (!on).then_some(false);
    }
    if let Some(on) = automatic_limit {
        prefs.automatic_limit_enabled = (!on).then_some(false);
    }
    if canonical_config(&config).map_err(|error| error.message().to_owned())? == prior_bytes {
        return Ok(Vec::new());
    }
    publish_changed_user_config(user_root, &root, &prior_bytes, config, "usage switch")
}

/// Store a v2 user setup under the current usage monitor names (OV170-255), after a verified
/// backup. Returns the backup folder, or `None` when the stored file already has them, is a v1
/// file kept as written, or is not there. A file this Hive cannot read stays as it is.
pub(crate) fn store_current_usage_names(user_root: &Path) -> Result<Option<PathBuf>, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let Some(prior_bytes) = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    else {
        return Ok(None);
    };
    let text = std::str::from_utf8(&prior_bytes)
        .map_err(|_| "the user setup is not UTF-8 text".to_owned())?;
    if hive_core::usage_name_migration::stored_user_setup(text)?.is_none() {
        return Ok(None);
    }
    let config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    let backup = super::user_install::backup::before_usage_names(user_root)?
        .ok_or_else(|| "the settings backup is missing; nothing was changed".to_owned())?;
    publish_changed_user_config(
        user_root,
        &root,
        &prior_bytes,
        config,
        "usage monitor settings",
    )?;
    Ok(Some(backup))
}

/// Publish one changed user setup with its projection: reconcile choice records, validate,
/// apply the projection, replace the file, reload and compare, and roll both back on failure.
/// Returns the changed paths.
fn publish_changed_user_config(
    user_root: &Path,
    root: &Dir,
    prior_bytes: &[u8],
    mut config: UserSetupConfig,
    what: &str,
) -> Result<Vec<String>, String> {
    let declarations = serde_json::to_value(&config)
        .map_err(|error| format!("cannot inspect setup declarations: {error}"))?;
    hive_core::preferences::reconcile_decisions(
        &declarations,
        &mut config.preference_decisions,
        hive_core::preferences::PreferenceScope::User,
    )?;
    validate_config_semantics(&config).map_err(|error| error.message().to_owned())?;
    let catalog = parse_and_validate_catalog().map_err(|error| error.message().to_owned())?;
    let resolved_skills =
        resolve_skills(&config, &catalog).map_err(|error| error.message().to_owned())?;
    let desired = canonical_config(&config).map_err(|error| error.message().to_owned())?;
    let preview = plan_user_projection(root, &config, &resolved_skills, &desired)
        .map_err(|error| error.message().to_owned())?;
    if preview
        .changes
        .iter()
        .any(|change| change.after.is_none() && change.path.starts_with(".agents/skills/"))
    {
        super::user_install::validated_codex_plugin_files(user_root)?;
    }
    let projection = apply_user_projection(root, &config, &resolved_skills, &desired)
        .map_err(|error| error.message().to_owned())?;
    if let Err(primary) = super::user_install::replace_user_setup_file(
        root,
        Path::new(USER_SETUP_RELATIVE),
        Some(prior_bytes),
        Some(&desired),
    ) {
        let rollback = rollback_user_projection(root, &projection);
        return Err(match rollback {
            Ok(()) => format!("{what} activation failed: {primary}"),
            Err(rollback) => format!(
                "{what} activation failed ({primary}); projection rollback failed ({rollback})"
            ),
        });
    }
    let validation = load_operational_config(root)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| format!("global Hive setup disappeared after {what} activation"))
        .and_then(|installed| {
            if installed == config {
                validate_user_projection(root, &config, &resolved_skills, &desired)
                    .map_err(|error| error.message().to_owned())
            } else {
                Err(format!("global Hive setup changed after {what} activation"))
            }
        });
    if let Err(primary) = validation {
        let config_rollback = super::user_install::replace_user_setup_file(
            root,
            Path::new(USER_SETUP_RELATIVE),
            Some(&desired),
            Some(prior_bytes),
        );
        let projection_rollback = rollback_user_projection(root, &projection);
        return Err(match (config_rollback, projection_rollback) {
            (Ok(()), Ok(())) => primary,
            (config, projection) => format!(
                "{what} validation failed ({primary}); rollback failed (config: {}; projection: {})",
                config.err().unwrap_or_else(|| "ok".to_owned()),
                projection.err().unwrap_or_else(|| "ok".to_owned())
            ),
        });
    }
    let mut changed_paths = projection.changed_paths;
    changed_paths.push(USER_SETUP_RELATIVE.to_owned());
    changed_paths.sort();
    changed_paths.dedup();
    Ok(changed_paths)
}

#[derive(Debug)]
pub(crate) struct HostUsageThresholdUpdate {
    pub(crate) previous: u8,
    pub(crate) current: u8,
    pub(crate) changed_paths: Vec<String>,
    pub(crate) config_bytes: Vec<u8>,
}

/// Change one selected host window while preserving the global preference and projection.
#[allow(clippy::too_many_lines)]
pub(crate) fn set_operational_host_usage_threshold(
    user_root: &Path,
    host: &str,
    window: &str,
    remaining_percent: u8,
) -> Result<HostUsageThresholdUpdate, String> {
    let (_canonical_root, root) =
        super::user_install::open_canonical_user_root_for_setup(user_root)?;
    let prior_bytes = super::user_install::read_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        MAX_USER_SETUP_BYTES,
    )?
    .ok_or_else(|| {
        "global Hive setup is required before changing its usage threshold".to_owned()
    })?;
    let mut config = parse_and_validate_installed_config(&prior_bytes)
        .map_err(|error| error.message().to_owned())?;
    let selected = match host {
        "codex" => SelectedHost::Codex,
        "claude" => SelectedHost::Claude,
        "antigravity" => SelectedHost::Antigravity,
        _ => return Err("unknown usage host".to_owned()),
    };
    let legacy_threshold = config.usage_monitor.threshold_remaining_percent;
    let windows = config.usage_monitor.host_windows.get_mut(&selected).ok_or_else(|| {
        format!("no per-window usage settings exist for {host}; run hive setup --scope user --section usage first")
    })?;
    let five_hour_checked = windows.five_hour_checked();
    let weekly_checked = windows.weekly_checked();
    let mut targets = Vec::new();
    if window == "all" || window == "five-hour" {
        if five_hour_checked {
            targets.push(&mut windows.five_hour_threshold_remaining_percent);
        } else if window == "five-hour" {
            return Err(format!("{host} has no checked five-hour window; run hive setup --scope user --section usage"));
        }
    }
    if window == "all" || window == "weekly" {
        if weekly_checked {
            targets.push(&mut windows.weekly_threshold_remaining_percent);
        } else if window == "weekly" {
            return Err(format!(
                "{host} has no checked weekly window; run hive setup --scope user --section usage"
            ));
        }
    }
    if targets.is_empty() {
        return Err(format!(
            "{host} has no checked window to update; run hive setup --scope user --section usage"
        ));
    }
    let previous = (*targets[0]).unwrap_or(legacy_threshold);
    if targets
        .iter()
        .all(|target| **target == Some(remaining_percent))
    {
        return Ok(HostUsageThresholdUpdate {
            previous,
            current: remaining_percent,
            changed_paths: Vec::new(),
            config_bytes: prior_bytes,
        });
    }
    for target in targets {
        *target = Some(remaining_percent);
    }
    let declarations = serde_json::to_value(&config)
        .map_err(|error| format!("cannot inspect setup declarations: {error}"))?;
    hive_core::preferences::reconcile_decisions(
        &declarations,
        &mut config.preference_decisions,
        hive_core::preferences::PreferenceScope::User,
    )?;
    validate_config_semantics(&config).map_err(|error| error.message().to_owned())?;
    let catalog = parse_and_validate_catalog().map_err(|error| error.message().to_owned())?;
    let resolved_skills =
        resolve_skills(&config, &catalog).map_err(|error| error.message().to_owned())?;
    let desired = canonical_config(&config).map_err(|error| error.message().to_owned())?;
    let preview = plan_user_projection(&root, &config, &resolved_skills, &desired)
        .map_err(|error| error.message().to_owned())?;
    if preview
        .changes
        .iter()
        .any(|change| change.after.is_none() && change.path.starts_with(".agents/skills/"))
    {
        super::user_install::validated_codex_plugin_files(user_root)?;
    }
    let projection = apply_user_projection(&root, &config, &resolved_skills, &desired)
        .map_err(|error| error.message().to_owned())?;
    if let Err(primary) = super::user_install::replace_user_setup_file(
        &root,
        Path::new(USER_SETUP_RELATIVE),
        Some(&prior_bytes),
        Some(&desired),
    ) {
        let rollback = rollback_user_projection(&root, &projection);
        return Err(match rollback { Ok(()) => format!("host threshold activation failed: {primary}"), Err(rollback) => format!("host threshold activation failed ({primary}); projection rollback failed ({rollback})") });
    }
    let validation = load_operational_config(&root)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| "global Hive setup disappeared after host threshold activation".to_owned())
        .and_then(|installed| {
            if installed == config {
                validate_user_projection(&root, &config, &resolved_skills, &desired)
                    .map_err(|error| error.message().to_owned())
            } else {
                Err("global Hive setup changed after host threshold activation".to_owned())
            }
        });
    if let Err(primary) = validation {
        let config_rollback = super::user_install::replace_user_setup_file(
            &root,
            Path::new(USER_SETUP_RELATIVE),
            Some(&desired),
            Some(&prior_bytes),
        );
        let projection_rollback = rollback_user_projection(&root, &projection);
        return Err(match (config_rollback, projection_rollback) {
            (Ok(()), Ok(())) => primary,
            (config, projection) => format!(
                "host threshold validation failed ({primary}); rollback failed (config: {}; projection: {})",
                config.err().unwrap_or_else(|| "ok".to_owned()),
                projection.err().unwrap_or_else(|| "ok".to_owned())
            ),
        });
    }
    let mut changed_paths = projection.changed_paths;
    changed_paths.push(USER_SETUP_RELATIVE.to_owned());
    changed_paths.sort();
    changed_paths.dedup();
    Ok(HostUsageThresholdUpdate {
        previous,
        current: remaining_percent,
        changed_paths,
        config_bytes: desired,
    })
}

pub(crate) fn resolved_operational_skills(
    root: &Dir,
) -> Result<Option<(UserSetupConfig, Vec<String>)>, SetupError> {
    let Some(config) = load_operational_config(root)? else {
        return Ok(None);
    };
    let catalog = parse_and_validate_catalog()?;
    let skills = resolve_skills(&config, &catalog)?;
    Ok(Some((config, skills)))
}

/// Return the validated global Wiki mode without exposing setup-file bytes.
pub(crate) fn operational_wiki_preferences(user_root: &Path) -> Result<WikiPreferences, String> {
    let root = super::user_install::open_user_root_for_setup(user_root)?;
    load_operational_config(&root)
        .map_err(|error| error.message().to_owned())?
        .map(|config| config.wiki)
        .ok_or_else(|| "global Hive setup is required for shared knowledge operations".to_owned())
}

/// Whether the first global setup of this computer is finished.
pub(crate) fn is_set_up(user_root: &Path) -> Result<bool, String> {
    let root = super::user_install::open_user_root_for_setup(user_root)?;
    load_operational_config(&root)
        .map(|config| config.is_some())
        .map_err(|error| error.message().to_owned())
}

pub(crate) fn project_preferences(user_root: &Path) -> Result<GlobalProjectPreferences, String> {
    let root = super::user_install::open_user_root_for_setup(user_root)?;
    let (config, _) = resolved_operational_skills(&root)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| {
            "global Hive setup is required before project expedited or custom setup".to_owned()
        })?;
    let selected_project_skills =
        hive_projection::project_default_skills().map_err(|error| error.to_string())?;
    Ok(GlobalProjectPreferences {
        codex_plugin_files: hive_render::skill_delivery::VerifiedPlugins::default(),
        interface_language: config.interface_language.as_str().to_owned(),
        wiki_enabled: config.wiki.enabled,
        wiki_backend: config.wiki.backend.as_str().to_owned(),
        wiki_language: config.wiki.language.as_str().to_owned(),
        persona_id: config.persona.id,
        persona_custom_description: config.persona.custom_description,
        selected_project_skills,
        usage_monitor_enabled: config.usage_monitor.projection_enabled(),
        codexbar_fallback_enabled: config.usage_monitor.projection_enabled()
            && config.usage_monitor.codexbar_fallback_enabled,
        discord_notice_enabled: config.usage_monitor.projection_enabled()
            && config.usage_monitor.discord.enabled,
        discord_channel_id: config
            .usage_monitor
            .discord
            .channel_for(DiscordCategory::UsageMonitor)
            .map(str::to_owned),
        discord_message_fields: config
            .usage_monitor
            .discord
            .message_fields
            .into_iter()
            .map(DiscordMessageField::as_str)
            .map(str::to_owned)
            .collect(),
        usage_stop_remaining_percent: config.usage_monitor.threshold_remaining_percent,
    })
}

fn detect_state(root: &Dir) -> Result<UserSetupState, SetupError> {
    if load_operational_config(root)?.is_some() {
        return Ok(UserSetupState::Operational);
    }
    let install = Path::new(".hive/install");
    let metadata = match root.symlink_metadata(install) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(UserSetupState::Bootstrap);
        }
        Err(error) => {
            return Err(SetupError::Internal(format!(
                "cannot inspect user installation state: {error}"
            )));
        }
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        Ok(UserSetupState::SetupRequired)
    } else {
        Err(SetupError::Conflict(
            "user installation state path is not a no-follow directory".to_owned(),
        ))
    }
}

fn read_bounded_regular(path: &Path, maximum: u64) -> Result<Vec<u8>, SetupError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        SetupError::Input(format!(
            "cannot inspect setup answers {}: {error}",
            path.display()
        ))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > maximum {
        return Err(SetupError::Input(format!(
            "setup answers must be a bounded no-follow regular file: {}",
            path.display()
        )));
    }
    let mut file = fs::File::open(path).map_err(|error| {
        SetupError::Input(format!(
            "cannot open setup answers {}: {error}",
            path.display()
        ))
    })?;
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    Read::by_ref(&mut file)
        .take(maximum.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| {
            SetupError::Input(format!(
                "cannot read setup answers {}: {error}",
                path.display()
            ))
        })?;
    if bytes.len() as u64 != metadata.len() || bytes.len() as u64 > maximum {
        return Err(SetupError::Conflict(format!(
            "setup answers changed during read: {}",
            path.display()
        )));
    }
    Ok(bytes)
}

#[allow(clippy::too_many_arguments)]
fn success(
    arguments: &Arguments,
    config: &UserSetupConfig,
    resolved_skills: &[String],
    state: UserSetupState,
    changed_paths: Vec<String>,
    code: &'static str,
    (ko, en): (&'static str, &'static str),
    answer_bytes: &[u8],
    desired: &[u8],
    projection_reports: &[UserProjectionPathReport],
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "SetupHiveUser",
        status: "success",
        exit_code: 0,
        code,
        message: either(config.interface_language == InterfaceLanguage::Ko, ko, en).to_owned(),
        changed_paths,
        evidence: vec![
            Evidence {
                kind: "file",
                locator: arguments.answers.display().to_string(),
                digest: sha256_digest(answer_bytes),
            },
            Evidence {
                kind: "release",
                locator: "harness/user-setup/catalog.yml".to_owned(),
                digest: sha256_digest(USER_SETUP_CATALOG.as_bytes()),
            },
            Evidence {
                kind: "report",
                locator: USER_SETUP_RELATIVE.to_owned(),
                digest: sha256_digest(desired),
            },
        ],
        next_action: None,
        data: Some(json!({
            "setup_state": state.as_str(),
            "user_root": arguments.user_root,
            "interface_language": config.interface_language,
            "wiki": config.wiki,
            "profile": config.profile,
            "persona": config.persona,
            "selected_hosts": config.selected_hosts,
            "resolved_skills": resolved_skills,
            "update_check": config.update_check,
            "judge_invocation": config.judge_invocation,
            "usage_monitor": config.usage_monitor,
            "user_projection": {
                "paths": projection_reports,
            },
        })),
    }
}

fn failure(error: &SetupError) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "SetupHiveUser",
        status: error.status(),
        exit_code: error.exit_code(),
        code: match error {
            SetupError::Input(_) => "hive.invalid-input",
            SetupError::Conflict(_) => "hive.user-setup-conflict",
            SetupError::Verification(_) => "hive.user-setup-verification-failed",
            SetupError::Internal(_) => "hive.internal-error",
        },
        message: error.message().to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

/// Resolve the existing display preference without changing saved settings.
pub(crate) fn output_language(arguments: &[String]) -> InterfaceLanguage {
    setup_engine::messages::language(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNRESPONSIVE_CODEX: &str =
        "Codex structured state probe `plugin list --json` failed: usage sensor timed out";

    #[test]
    fn only_a_timed_out_read_only_probe_counts_as_an_unresponsive_host() {
        use super::super::user_install::is_unresponsive_host_probe;
        assert!(is_unresponsive_host_probe(UNRESPONSIVE_CODEX));
        assert!(is_unresponsive_host_probe(
            "codex fixed-argv version probe failed: usage sensor timed out"
        ));
        assert!(!is_unresponsive_host_probe(
            "Codex structured state probe `plugin list --json` failed: usage sensor process failed"
        ));
        assert!(!is_unresponsive_host_probe(
            "Codex structured state probe did not confirm activated aigent-hive state"
        ));
        assert!(!is_unresponsive_host_probe(
            "host state drifted: usage sensor timed out"
        ));
        assert!(is_unresponsive_host_probe(
            "antigravity host activation failed after user setup validation: Antigravity plugin state probe returned malformed structured output"
        ));
        assert!(!is_unresponsive_host_probe(
            "Antigravity plugin state probe returned duplicate aigent-hive entries"
        ));
    }

    #[test]
    fn a_pending_host_left_unverified_is_parked_again() {
        let unverified = vec![
            (SelectedHost::Antigravity, "agy did not respond".to_owned()),
            (SelectedHost::Codex, "codex failed".to_owned()),
        ];
        // Antigravity was pending before the update and stayed unverified: parked again.
        // Codex was not pending: its failure is not turned into a pending refresh.
        assert_eq!(
            hosts_to_park(&[], &unverified, &[SelectedHost::Antigravity]),
            [SelectedHost::Antigravity]
        );
        // A host the update itself skipped is kept once; a refreshed pending host is not parked.
        assert_eq!(
            hosts_to_park(
                &[SelectedHost::Antigravity],
                &unverified,
                &[SelectedHost::Antigravity, SelectedHost::Claude]
            ),
            [SelectedHost::Antigravity]
        );
    }

    #[test]
    fn unresponsive_host_is_skipped_only_without_an_open_transaction() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let root = temporary.path();
        assert!(skippable_unresponsive_host(
            root,
            SelectedHost::Codex,
            UNRESPONSIVE_CODEX
        ));
        assert!(!skippable_unresponsive_host(
            root,
            SelectedHost::Codex,
            "Codex structured state probe exited unsuccessfully: argv=`plugin list --json`"
        ));
        let journals = root.join(".hive/install-transactions");
        std::fs::create_dir_all(&journals).unwrap();
        std::fs::write(journals.join("codex.json"), b"{}").unwrap();
        assert!(!skippable_unresponsive_host(
            root,
            SelectedHost::Codex,
            UNRESPONSIVE_CODEX
        ));
        assert!(skippable_unresponsive_host(
            root,
            SelectedHost::Claude,
            "Claude structured state probe `plugin list --json` failed: usage sensor timed out"
        ));
    }

    fn completed_setup() -> ActionResult {
        ActionResult {
            schema_version: 1,
            action: "SetupHiveUser",
            status: "success",
            exit_code: 0,
            code: "hive.user-setup-complete",
            message: "user setup completed".to_owned(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({ "setup_state": "operational" })),
        }
    }

    #[test]
    fn a_host_holding_its_folder_open_gets_a_close_and_retry_hint() {
        let mut result = completed_setup();
        mark_unverified_hosts(
            &mut result,
            &[(
                SelectedHost::Antigravity,
                host_failure_reason(
                    Path::new("C:/Users/someone"),
                    &format!("argv=`plugin install {}`; exit-code=1; reason=host-folder-locked (the host app holds its own folder open); output-bytes=0", "x".repeat(400)),
                ),
            )],
        );
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.status, "success");
        let hint = result.next_action.unwrap();
        assert!(hint.starts_with("close antigravity"), "{hint}");
        assert!(hint.contains("hive update"), "{hint}");
        // Hive's own read of a host file the running host app holds (Windows sharing
        // violation): the same locked host, not an unclassified failure.
        let sharing = "cannot open user installation path SKILL.md: The process cannot access the file because it is being used by another process. (os error 32)";
        assert!(host_folder_locked(sharing));
        assert_eq!(
            host_failure_reason(Path::new("C:/Users/someone"), sharing),
            HOST_FOLDER_LOCKED
        );
        let mut held = completed_setup();
        mark_unverified_hosts(
            &mut held,
            &[(
                SelectedHost::Antigravity,
                host_failure_reason(Path::new("C:/Users/someone"), sharing),
            )],
        );
        let hint = held.next_action.unwrap();
        assert!(hint.contains("reason=host-folder-locked"), "{hint}");
        assert!(!host_folder_locked(
            "agy executable is unavailable; user installation was not changed"
        ));
        assert!(super::super::user_install::is_missing_host_executable(
            "agy executable is unavailable; user installation was not changed"
        ));
        let mut slow = completed_setup();
        mark_unverified_hosts(&mut slow, &[(SelectedHost::Codex, "slow".to_owned())]);
        assert!(slow.next_action.unwrap().starts_with("when codex answers"));
    }

    #[test]
    fn unresponsive_hosts_are_reported_as_unverified_once() {
        let mut result = completed_setup();
        mark_unverified_hosts(&mut result, &[]);
        assert_eq!(result.code, "hive.user-setup-complete");
        assert!(result.next_action.is_none());
        mark_unverified_hosts(&mut result, &[(SelectedHost::Codex, "slow".to_owned())]);
        assert_eq!(result.status, "success");
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.code, "hive.user-setup-complete");
        assert!(result
            .message
            .contains("codex could not be updated or checked"));
        assert!(result
            .next_action
            .as_deref()
            .unwrap()
            .contains("hive update"));
        let data = result.data.clone().unwrap();
        assert_eq!(data["unverified_hosts"], json!(["codex"]));
        assert_eq!(data["unverified_reasons"], json!({"codex": "slow"}));
        // A later validation of the same run merges hosts and keeps exactly one warning.
        mark_unverified_hosts(
            &mut result,
            &[
                (SelectedHost::Codex, "again".to_owned()),
                (SelectedHost::Antigravity, "changed output".to_owned()),
            ],
        );
        assert_eq!(result.message.matches("stays unverified").count(), 1);
        assert!(result
            .message
            .starts_with("user setup completed; codex, antigravity could not"));
        let data = result.data.unwrap();
        assert_eq!(data["unverified_hosts"], json!(["codex", "antigravity"]));
        assert_eq!(
            data["unverified_reasons"],
            json!({"codex": "slow", "antigravity": "changed output"})
        );
    }

    #[test]
    fn a_failed_host_without_an_open_transaction_is_isolated_without_recovery() {
        // A closed transaction means the host apply already rolled itself back. Recovery
        // would restore its last backup and could remove the earlier working install.
        assert_eq!(
            isolate_failed_host_using(
                SelectedHost::Antigravity,
                || Ok(false),
                || panic!("a host without an open transaction must not be recovered"),
            ),
            Ok(())
        );
    }

    #[test]
    fn a_failed_host_with_an_open_transaction_is_recovered_then_isolated() {
        let mut open = true;
        let recovered = std::cell::Cell::new(false);
        let outcome = isolate_failed_host_using(
            SelectedHost::Codex,
            || Ok(std::mem::replace(&mut open, false)),
            || {
                recovered.set(true);
                Ok(())
            },
        );
        assert_eq!(outcome, Ok(()));
        assert!(recovered.get());
    }

    #[test]
    fn a_failed_host_recovery_or_a_still_open_transaction_is_a_data_risk() {
        let failed = isolate_failed_host_using(
            SelectedHost::Codex,
            || Ok(true),
            || Err("backup manifest is missing".to_owned()),
        )
        .unwrap_err();
        assert!(failed.contains("codex recovery also failed: backup manifest is missing"));
        let open =
            isolate_failed_host_using(SelectedHost::Claude, || Ok(true), || Ok(())).unwrap_err();
        assert!(open.contains("claude transaction stays open after recovery"));
        let unreadable = isolate_failed_host_using(
            SelectedHost::Antigravity,
            || Err("journal is malformed".to_owned()),
            || panic!("unreadable state must not be recovered"),
        )
        .unwrap_err();
        assert!(unreadable.contains("antigravity transaction state is unreadable"));
    }

    #[test]
    fn host_failure_reasons_are_short_single_line_and_name_no_user_root() {
        let root = Path::new(if cfg!(windows) {
            r"C:\Users\someone"
        } else {
            "/home/someone"
        });
        let error = format!(
            "Antigravity plugin list changed at {}/.gemini\nsecond line",
            root.display()
        );
        let reason = host_failure_reason(root, &error);
        assert!(!reason.contains("someone"), "{reason}");
        assert!(reason.contains("<user-root>"));
        assert!(!reason.contains('\n'));
        assert_eq!(
            host_failure_reason(root, UNRESPONSIVE_CODEX),
            "its read-only state check gave no readable answer in time"
        );
        assert!(host_failure_reason(root, &"x".repeat(1000)).len() <= 243);
    }

    pub(super) fn valid_config() -> UserSetupConfig {
        parse_and_validate_config(
            br"
schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
profile:
  id: web-developer
persona:
  id: balanced
selected_hosts:
  - codex
  - claude
skills:
  mode: individual
  selected:
    - user-setup
usage_monitor:
  enabled: false
  threshold_remaining_percent: 20
  codexbar_fallback_enabled: false
",
        )
        .expect("valid config")
    }

    fn v2_config_value() -> JsonValue {
        let mut value = serde_json::to_value(valid_config()).unwrap();
        value["schema_version"] = json!(2);
        let prefs = value["usage_monitor"].as_object_mut().unwrap();
        prefs.remove("enabled");
        prefs.remove("quota_reset_enabled");
        prefs.extend(
            serde_json::to_value(hive_core::preferences::UsageMonitorPolicy::default())
                .unwrap()
                .as_object()
                .unwrap()
                .clone(),
        );
        value
    }

    #[test]
    fn version_two_roundtrip_preserves_policy_and_decision_together() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let mut value = v2_config_value();
        let decision = PreferenceDecision::new(
            &value["wiki"]["enabled"],
            DecisionOrigin::AcceptedDefault,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.14.0",
            Some(100),
        )
        .unwrap();
        value["preference_decisions"] = json!({"/wiki/enabled": decision});
        let config = parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(!config.usage_monitor.threshold_enabled());
        let stored = canonical_config(&config).unwrap();
        let restored = parse_and_validate_installed_config(&stored).unwrap();
        assert_eq!(restored, config);
        assert_eq!(restored.preference_decisions["/wiki/enabled"], decision);
        let stored: JsonValue = serde_yaml::from_slice(&stored).unwrap();
        assert!(stored["usage_monitor"].get("enabled").is_none());
        assert_eq!(stored["usage_monitor"]["monitor_enabled"], false);
    }

    /// Stop choices of earlier 0.17.0 tests are read without an error, change nothing and are
    /// not written again (ADR-0032). The saved thresholds stay.
    #[test]
    fn stored_stop_choices_are_read_and_dropped() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let mut plain = v2_config_value();
        plain["usage_monitor"]["tools"] = json!({"codex": {
            "five_hour_remaining_percent": 20, "weekly_remaining_percent": 25}});
        let expected =
            parse_and_validate_installed_config(&serde_json::to_vec(&plain).unwrap()).unwrap();
        for mode in ["auto", "hard-cap"] {
            let mut old = plain.clone();
            let prefs = &mut old["usage_monitor"];
            prefs["mode"] = json!(mode);
            prefs["mode_question_pending"] = json!(true);
            prefs["tools"]["codex"]["mode"] = json!(mode);
            prefs["tools"]["codex"]["desktop_stop"] = json!(true);
            let record = |value: JsonValue| {
                PreferenceDecision::new(
                    &value,
                    DecisionOrigin::AcceptedDefault,
                    PreferenceInput::Terminal,
                    PreferenceScope::User,
                    "0.17.0",
                    Some(100),
                )
                .unwrap()
            };
            old["preference_decisions"] = json!({
                "/usage_monitor/mode": record(json!(mode)),
                "/usage_monitor/tools/codex/desktop_stop": record(json!(true)),
            });
            let config =
                parse_and_validate_installed_config(&serde_json::to_vec(&old).unwrap()).unwrap();
            assert_eq!(config, expected);
            let saved: JsonValue =
                serde_yaml::from_slice(&canonical_config(&config).unwrap()).unwrap();
            assert!(saved["usage_monitor"].get("mode").is_none(), "{saved}");
            assert!(!saved.to_string().contains("desktop_stop"), "{saved}");
        }
    }

    #[test]
    fn schema_version_cannot_silently_change_a_policy_interpretation() {
        let mut v2 = v2_config_value();
        v2["schema_version"] = json!(1);
        assert!(parse_and_validate_config(&serde_json::to_vec(&v2).unwrap()).is_err());
        let mut v1 = serde_json::to_value(valid_config()).unwrap();
        v1["schema_version"] = json!(2);
        assert!(parse_and_validate_config(&serde_json::to_vec(&v1).unwrap()).is_err());
    }

    #[test]
    fn version_two_keeps_saved_integration_choices_while_master_is_off() {
        let mut value = v2_config_value();
        value["usage_monitor"]["codexbar_fallback_enabled"] = json!(true);
        value["usage_monitor"]["discord"]["enabled"] = json!(true);
        value["usage_monitor"]["discord"]["channel_id"] = json!("123456789012345678");
        let config = parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(!config.usage_monitor.threshold_enabled());
        assert!(config.usage_monitor.codexbar_fallback_enabled);
        assert!(config.usage_monitor.discord.enabled);
    }

    #[test]
    fn legacy_single_discord_channel_becomes_the_default_channel_on_read() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let mut value = v2_config_value();
        value["usage_monitor"]["discord"]["enabled"] = json!(true);
        value["usage_monitor"]["discord"]["channel_id"] = json!("123456789012345678");
        let record = PreferenceDecision::new(
            &json!("123456789012345678"),
            DecisionOrigin::Explicit,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.17.0",
            Some(100),
        )
        .unwrap();
        value["preference_decisions"]["/usage_monitor/discord/channel_id"] =
            serde_json::to_value(record).unwrap();
        let bytes = serde_json::to_vec(&value).unwrap();
        for config in [
            parse_and_validate_config(&bytes).unwrap(),
            parse_and_validate_installed_config(&bytes).unwrap(),
        ] {
            let discord = &config.usage_monitor.discord;
            assert_eq!(discord.layout, DiscordLayout::Single);
            assert_eq!(
                discord.default_channel_id.as_deref(),
                Some("123456789012345678")
            );
            // Every category keeps arriving in the one channel it used before.
            for category in DiscordCategory::ALL {
                assert_eq!(discord.channel_for(category), Some("123456789012345678"));
            }
            assert_eq!(
                config.preference_decisions["/usage_monitor/discord/default_channel_id"].origin,
                DecisionOrigin::Explicit
            );
            assert!(!config
                .preference_decisions
                .contains_key("/usage_monitor/discord/channel_id"));
            let saved = String::from_utf8(canonical_config(&config).unwrap()).unwrap();
            assert!(
                saved.contains("default_channel_id: '123456789012345678'"),
                "{saved}"
            );
            assert!(!saved.contains(" channel_id:"), "{saved}");
        }
        // A value already saved under the new key wins over a stale legacy key.
        value["usage_monitor"]["discord"]["default_channel_id"] = json!("876543210987654321");
        let config = parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(
            config.usage_monitor.discord.default_channel_id.as_deref(),
            Some("876543210987654321")
        );
    }

    fn discord_with(layout: DiscordLayout, split: &[(DiscordCategory, &str)]) -> UserSetupConfig {
        let mut config = valid_config();
        config.usage_monitor.enabled = true;
        let discord = &mut config.usage_monitor.discord;
        discord.enabled = true;
        discord.layout = layout;
        discord.default_channel_id = Some("100000000000000001".to_owned());
        for (category, id) in split {
            discord
                .category_channels
                .insert(*category, (*id).to_owned());
        }
        config
    }

    #[test]
    fn discord_routes_each_category_to_its_own_channel_or_the_default() {
        use DiscordCategory::{Decision, Loop, Mediation, UsageMonitor};
        const DEFAULT: &str = "100000000000000001";
        // One channel: every category goes to the default.
        let single = discord_with(DiscordLayout::Single, &[]);
        validate_config_semantics(&single).unwrap();
        for category in DiscordCategory::ALL {
            assert_eq!(
                single.usage_monitor.discord.channel_for(category),
                Some(DEFAULT)
            );
        }
        // Partial split: only usage monitor notices leave the default channel.
        let partial = discord_with(
            DiscordLayout::Split,
            &[(UsageMonitor, "200000000000000002")],
        );
        validate_config_semantics(&partial).unwrap();
        let discord = &partial.usage_monitor.discord;
        assert_eq!(
            discord.channel_for(UsageMonitor),
            Some("200000000000000002")
        );
        for category in [Loop, Decision, Mediation] {
            assert_eq!(discord.channel_for(category), Some(DEFAULT));
        }
        // Full split: five channels in total.
        let ids = [
            (UsageMonitor, "200000000000000002"),
            (Loop, "300000000000000003"),
            (Decision, "400000000000000004"),
            (Mediation, "500000000000000005"),
        ];
        let full = discord_with(DiscordLayout::Split, &ids);
        validate_config_semantics(&full).unwrap();
        for (category, id) in ids {
            assert_eq!(full.usage_monitor.discord.channel_for(category), Some(id));
        }
        // Split with no category given its own channel still sends everything to the default;
        // nothing set at all is `not-configured`.
        let mut missing = discord_with(DiscordLayout::Split, &[]);
        validate_config_semantics(&missing).unwrap();
        assert_eq!(
            missing.usage_monitor.discord.channel_for(Loop),
            Some(DEFAULT)
        );
        missing.usage_monitor.discord.default_channel_id = None;
        assert_eq!(missing.usage_monitor.discord.channel_for(Loop), None);
    }

    #[test]
    fn discord_channel_layout_rejects_inconsistent_or_named_values() {
        use DiscordCategory::{Loop, UsageMonitor};
        let named = discord_with(
            DiscordLayout::Split,
            &[(UsageMonitor, "HIVE_DISCORD_BOT_TOKEN")],
        );
        let error = validate_config_semantics(&named).expect_err("named value refused");
        assert!(error.message().contains("category_channels.usage-monitor"));
        // One channel for everything keeps no per-category channel.
        let single = discord_with(DiscordLayout::Single, &[(Loop, "300000000000000003")]);
        let error = validate_config_semantics(&single).expect_err("single keeps no split");
        assert!(error
            .message()
            .contains("category_channels.loop needs layout: split"));
        let mut off = discord_with(DiscordLayout::Single, &[]);
        off.usage_monitor.discord.enabled = false;
        let error = validate_config_semantics(&off).expect_err("disabled keeps no channel");
        assert!(error.message().contains("default_channel_id"));
        // The saved shape round-trips through the schema and the parser.
        let full = discord_with(
            DiscordLayout::Split,
            &[(UsageMonitor, "200000000000000002")],
        );
        let bytes = canonical_config(&full).unwrap();
        let parsed = parse_and_validate_config(&bytes).unwrap();
        assert_eq!(parsed.usage_monitor.discord, full.usage_monitor.discord);
    }

    /// OV170-373: orchestrator, then loop, decision, mediation, then the default channel.
    #[test]
    fn the_slot_dashboard_follows_the_other_work_messages_before_the_default_channel() {
        use DiscordCategory::{Decision, Loop, Mediation, Orchestrator, UsageMonitor};
        let order = [
            (Orchestrator, "200000000000000001"),
            (Loop, "200000000000000002"),
            (Decision, "200000000000000003"),
            (Mediation, "200000000000000004"),
        ];
        for skip in 0..order.len() {
            let config = discord_with(DiscordLayout::Split, &order[skip..]);
            validate_config_semantics(&config).unwrap();
            assert_eq!(
                config.usage_monitor.discord.channel_for(Orchestrator),
                Some(order[skip].1)
            );
        }
        // Usage notices have their own audience: their channel is never borrowed.
        let usage = discord_with(
            DiscordLayout::Split,
            &[(UsageMonitor, "200000000000000005")],
        );
        assert_eq!(
            usage.usage_monitor.discord.channel_for(Orchestrator),
            Some("100000000000000001")
        );
        // Only the dashboard follows another kind.
        let only_loop = discord_with(DiscordLayout::Split, &order[1..2]);
        assert_eq!(
            only_loop.usage_monitor.discord.channel_for(Mediation),
            Some("100000000000000001")
        );
    }

    #[test]
    fn legacy_discord_webhook_setting_keeps_enabled_and_waits_for_a_channel() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let mut value = v2_config_value();
        value["usage_monitor"]["discord"]["enabled"] = json!(true);
        value["usage_monitor"]["discord"]["webhook_url_env"] = json!("HIVE_DISCORD_WEBHOOK_URL");
        let record = PreferenceDecision::new(
            &json!("HIVE_DISCORD_WEBHOOK_URL"),
            DecisionOrigin::Explicit,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.16.1",
            Some(100),
        )
        .unwrap();
        value["preference_decisions"]["/usage_monitor/discord/webhook_url_env"] =
            serde_json::to_value(record).unwrap();
        let bytes = serde_json::to_vec(&value).unwrap();
        for config in [
            parse_and_validate_config(&bytes).unwrap(),
            parse_and_validate_installed_config(&bytes).unwrap(),
        ] {
            assert!(config.usage_monitor.discord.enabled);
            assert!(config.usage_monitor.discord.default_channel_id.is_none());
            assert!(!config
                .preference_decisions
                .contains_key("/usage_monitor/discord/webhook_url_env"));
            let saved = String::from_utf8(canonical_config(&config).unwrap()).unwrap();
            assert!(!saved.contains("webhook"), "{saved}");
        }
        // The webhook name never becomes a channel; a token-like or named value is refused.
        value["usage_monitor"]["discord"]["channel_id"] = json!("HIVE_DISCORD_BOT_TOKEN");
        assert!(parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[test]
    fn version_two_external_edit_is_preserved_with_corrected_provenance() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let mut value = v2_config_value();
        let decision = PreferenceDecision::new(
            &value["usage_monitor"]["threshold_remaining_percent"],
            DecisionOrigin::Explicit,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.14.0",
            Some(100),
        )
        .unwrap();
        value["preference_decisions"] =
            json!({"/usage_monitor/threshold_remaining_percent": decision});
        value["usage_monitor"]["threshold_remaining_percent"] = json!(45);
        let bytes = serde_json::to_vec(&value).unwrap();
        let config = parse_and_validate_installed_config(&bytes).unwrap();
        assert_eq!(config.usage_monitor.threshold_remaining_percent, 45);
        let record = &config.preference_decisions["/usage_monitor/threshold_remaining_percent"];
        assert_eq!(record.origin, DecisionOrigin::ExternalChange);
        assert_eq!(record.decided_at, None);
        assert!(record.matches_declaration(&json!(45)).unwrap());
        assert_eq!(
            parse_and_validate_installed_config(&canonical_config(&config).unwrap()).unwrap(),
            config
        );
    }

    /// SB-13 (OV170-274): applying other setup answers neither ends nor invents a connection.
    #[test]
    fn setup_answers_keep_the_cloud_connection_of_this_computer() {
        let plain = valid_config();
        let mut connected = plain.clone();
        connected.wiki.cloud = Some(CloudWikiPreferences {
            provider: crate::knowledge::CloudProvider::Neon,
            target: "project-1".to_owned(),
        });
        let stored = canonical_config(&connected).unwrap();
        let mut answers = plain.clone();
        keep_cloud_connection(Some(&stored), &mut answers);
        assert_eq!(answers, connected);
        let reread = canonical_config(&answers).unwrap();
        assert_eq!(
            parse_and_validate_installed_config(&reread).unwrap(),
            connected
        );
        keep_cloud_connection(Some(&canonical_config(&plain).unwrap()), &mut answers);
        assert_eq!(answers, plain);
        let mut first = connected.clone();
        keep_cloud_connection(None, &mut first);
        assert_eq!(first, plain);
        connected.wiki.cloud.as_mut().unwrap().target = "../elsewhere".to_owned();
        assert!(validate_config_semantics(&connected).is_err());
    }

    #[test]
    fn setup_preview_snapshot_rejects_changed_config_before_any_host_mutation() {
        let root = crate::test_tempdir();
        let path = root.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"changed after preview").unwrap();
        let arguments = Arguments {
            answers: root.path().join("answers.yml"),
            mode: SetupMode::Apply,
            user_root: root.path().to_owned(),
            root_cap: super::super::user_install::open_user_root_for_setup(root.path()).unwrap(),
        };
        let Err(error) = execute_answers(&arguments, b"unused", SetupBase::Expected(None)) else {
            panic!("changed setup input was accepted");
        };
        assert!(error.message().contains("changed after the setup preview"));
        assert_eq!(fs::read(&path).unwrap(), b"changed after preview");
        assert!(!root.path().join(".hive/install").exists());
    }

    #[test]
    fn version_two_values_and_decisions_are_replaced_together_and_resist_stale_writers() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let choice = |threshold: u8, origin| {
            let mut value = v2_config_value();
            value["usage_monitor"]["threshold_remaining_percent"] = json!(threshold);
            let decision = PreferenceDecision::new(
                &json!(threshold),
                origin,
                PreferenceInput::Terminal,
                PreferenceScope::User,
                "0.14.0",
                Some(100),
            )
            .unwrap();
            value["preference_decisions"] =
                json!({"/usage_monitor/threshold_remaining_percent":decision});
            let config = parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).unwrap();
            canonical_config(&config).unwrap()
        };
        let root = crate::test_tempdir();
        let cap = super::super::user_install::open_user_root_for_setup(root.path()).unwrap();
        let path = Path::new(USER_SETUP_RELATIVE);
        let first = choice(25, DecisionOrigin::Explicit);
        super::super::user_install::replace_user_setup_file(&cap, path, None, Some(&first))
            .unwrap();
        let winner = choice(35, DecisionOrigin::AcceptedDefault);
        super::super::user_install::replace_user_setup_file(
            &cap,
            path,
            Some(&first),
            Some(&winner),
        )
        .unwrap();
        let stale = choice(45, DecisionOrigin::Explicit);
        assert!(super::super::user_install::replace_user_setup_file(
            &cap,
            path,
            Some(&first),
            Some(&stale)
        )
        .is_err());
        let stored =
            super::super::user_install::read_user_setup_file(&cap, path, MAX_USER_SETUP_BYTES)
                .unwrap()
                .unwrap();
        assert_eq!(stored, winner);
        let config = parse_and_validate_installed_config(&stored).unwrap();
        assert_eq!(config.usage_monitor.threshold_remaining_percent, 35);
        let decision = &config.preference_decisions["/usage_monitor/threshold_remaining_percent"];
        assert_eq!(decision.origin, DecisionOrigin::AcceptedDefault);
        assert!(decision.matches_declaration(&json!(35)).unwrap());
    }

    #[test]
    fn version_two_rejects_wrong_scope_or_invented_default_answer_time() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        let mut value = v2_config_value();
        let decision = PreferenceDecision::new(
            &json!(20),
            DecisionOrigin::Default,
            PreferenceInput::Migration,
            PreferenceScope::User,
            "0.14.0",
            None,
        )
        .unwrap();
        value["preference_decisions"] =
            json!({"/usage_monitor/threshold_remaining_percent":decision});
        value["preference_decisions"]["/usage_monitor/threshold_remaining_percent"]["scope"] =
            json!("project");
        assert!(parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).is_err());
        value["preference_decisions"]["/usage_monitor/threshold_remaining_percent"]["scope"] =
            json!("user");
        value["preference_decisions"]["/usage_monitor/threshold_remaining_percent"]["decided_at"] =
            json!(100);
        assert!(parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[test]
    fn optional_feature_question_keeps_an_existing_setup_operational() {
        let root = crate::test_tempdir();
        let cap = super::super::user_install::open_user_root_for_setup(root.path()).unwrap();
        let config = canonical_config(&valid_config()).unwrap();
        super::super::user_install::replace_user_setup_file(
            &cap,
            Path::new(USER_SETUP_RELATIVE),
            None,
            Some(&config),
        )
        .unwrap();
        assert!(feature_question_pending(&cap).unwrap());
        assert_eq!(detect_state(&cap).unwrap(), UserSetupState::Operational);
        let inspected = super::super::user_install::read_user_setup_file(
            &cap,
            Path::new(USER_SETUP_RELATIVE),
            MAX_USER_SETUP_BYTES,
        )
        .unwrap()
        .unwrap();
        assert_eq!(inspected, config);
    }

    #[test]
    fn version_two_projection_keeps_reset_only_choice_and_masks_dormant_integrations() {
        let root = crate::test_tempdir();
        let cap = super::super::user_install::open_user_root_for_setup(root.path()).unwrap();
        let mut value = v2_config_value();
        value["usage_monitor"]["monitor_enabled"] = json!(true);
        value["usage_monitor"]["preflight"]["reset_enabled"] = json!(true);
        value["usage_monitor"]["codexbar_fallback_enabled"] = json!(true);
        let config = parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(!config.usage_monitor.threshold_enabled());
        assert!(config.usage_monitor.projection_enabled());
        let stored = canonical_config(&config).unwrap();
        super::super::user_install::replace_user_setup_file(
            &cap,
            Path::new(USER_SETUP_RELATIVE),
            None,
            Some(&stored),
        )
        .unwrap();
        let projected = project_preferences(root.path()).unwrap();
        assert!(projected.usage_monitor_enabled);
        assert!(projected.codexbar_fallback_enabled);
        value["usage_monitor"]["monitor_enabled"] = json!(false);
        let config = parse_and_validate_config(&serde_json::to_vec(&value).unwrap()).unwrap();
        super::super::user_install::replace_user_setup_file(
            &cap,
            Path::new(USER_SETUP_RELATIVE),
            Some(&stored),
            Some(&canonical_config(&config).unwrap()),
        )
        .unwrap();
        let projected = project_preferences(root.path()).unwrap();
        assert!(!projected.usage_monitor_enabled);
        assert!(!projected.codexbar_fallback_enabled);
        assert!(
            load_operational_config(&cap)
                .unwrap()
                .unwrap()
                .usage_monitor
                .codexbar_fallback_enabled
        );
    }

    #[test]
    fn legacy_user_setup_defaults_to_explicit_judge_invocation() {
        assert_eq!(valid_config().judge_invocation, JudgeInvocation::Explicit);
    }

    #[test]
    fn judge_invocation_accepts_only_the_two_persisted_modes() {
        for (value, expected) in [
            ("explicit", JudgeInvocation::Explicit),
            ("implicit", JudgeInvocation::Implicit),
        ] {
            let answers =
                String::from_utf8(canonical_config(&valid_config()).expect("config bytes"))
                    .expect("UTF-8 config")
                    .replace(
                        "judge_invocation: explicit",
                        &format!("judge_invocation: {value}"),
                    );
            let config =
                parse_and_validate_config(answers.as_bytes()).expect("configured Judge invocation");
            assert_eq!(config.judge_invocation, expected);
            assert!(
                String::from_utf8(canonical_config(&config).expect("config bytes"))
                    .expect("UTF-8 config")
                    .contains(&format!("judge_invocation: {value}\n"))
            );
        }

        let invalid = String::from_utf8(canonical_config(&valid_config()).expect("config bytes"))
            .expect("UTF-8 config")
            .replace("judge_invocation: explicit", "judge_invocation: automatic");
        assert!(parse_and_validate_config(invalid.as_bytes()).is_err());
    }

    #[test]
    fn persisted_judge_invocation_maps_to_the_closed_core_policy() {
        assert_eq!(
            JudgeInvocation::Explicit.policy(),
            JudgeInvocationPolicy::Explicit
        );
        assert_eq!(
            JudgeInvocation::Implicit.policy(),
            JudgeInvocationPolicy::Implicit
        );
    }

    #[test]
    fn describe_places_judge_invocation_before_skill_selection() {
        let described = describe_result().expect("describe result");
        let data = described.data.expect("describe data");
        let question_order = data["question_order"]
            .as_array()
            .expect("question order")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>();

        assert_eq!(
            &question_order[..6],
            &[
                "user-language",
                "user-other-computer",
                "user-cloud-service",
                "user-cloud-copy",
                "user-cloud-new-service",
                "user-mode"
            ]
        );
        assert!(
            question_order.iter().position(|id| *id == "user-judge")
                < question_order.iter().position(|id| *id == "user-skills")
        );
        assert_eq!(
            question_order.iter().collect::<BTreeSet<_>>().len(),
            question_order.len()
        );
        let catalog = setup_engine::catalog().unwrap();
        for id in question_order {
            assert!(catalog.questions.iter().any(|question| question.id == id
                && question.scope == hive_core::preferences::PreferenceScope::User));
        }
        assert_eq!(data["answer_template"]["judge_invocation"], "explicit");
        assert_eq!(
            data["schema"]["$defs"]["judge_invocation"]["enum"],
            serde_json::json!(["explicit", "implicit"])
        );
    }

    #[test]
    fn described_quick_defaults_match_terminal_defaults_and_never_enable_the_usage_monitor() {
        let data = describe_result().unwrap().data.unwrap();
        let defaults = &data["expedited_defaults"];
        assert_eq!(
            *defaults,
            setup_engine::default_answers(Some(InterfaceLanguage::En))
        );
        let config = parse_and_validate_config(&serde_json::to_vec(defaults).unwrap()).unwrap();
        assert_eq!(config.schema_version, 3);
        let policy = config.usage_monitor.policy.as_ref().unwrap();
        assert!(!policy.monitor_enabled);
        assert!(policy.warnings_enabled);
        for layer in ["preflight", "midway"] {
            for flag in ["threshold_enabled", "reset_enabled", "zero_quota_enabled"] {
                assert_eq!(defaults["usage_monitor"][layer][flag], false);
            }
            assert_eq!(
                defaults["usage_monitor"][layer]["observation_failure"],
                "warn"
            );
        }
        assert_eq!(defaults["usage_monitor"]["midway"]["enabled"], false);
        assert_eq!(
            data["answer_template"]["usage_monitor"]["monitor_enabled"],
            false
        );
        assert!(!data["answer_template_notice"]
            .as_str()
            .unwrap()
            .contains("usage monitor is recommended"));
        for language in [InterfaceLanguage::En, InterfaceLanguage::Ko] {
            let defaults = setup_engine::default_answers(Some(language));
            let config =
                parse_and_validate_config(&serde_json::to_vec(&defaults).unwrap()).unwrap();
            assert_eq!(config.interface_language, language);
            assert_eq!(defaults["wiki"]["language"], defaults["interface_language"]);
        }
        assert!(setup_engine::default_answers(None)
            .get("interface_language")
            .is_none());
    }

    #[test]
    fn cli_parse_uses_the_physical_user_root_after_no_follow_validation() {
        let temporary = tempfile::tempdir().expect("tempdir");
        let requested = temporary.path().to_path_buf();
        let expected = requested.canonicalize().expect("canonical user root");
        let answers = requested.join("answers.yml");
        let arguments = vec![
            "--scope".to_owned(),
            "user".to_owned(),
            "--answers".to_owned(),
            answers.display().to_string(),
            "--user-root".to_owned(),
            requested.display().to_string(),
            "--dry-run".to_owned(),
            "--output".to_owned(),
            "json".to_owned(),
        ];

        let parsed = parse(&arguments).expect("parse user setup arguments");

        assert_eq!(parsed.user_root, expected);
    }

    fn write_projection_manifest(root: &Path, manifest: &UserProjectionManifest) {
        let path = root.join(USER_PROJECTION_MANIFEST_RELATIVE);
        fs::create_dir_all(path.parent().expect("manifest parent")).expect("manifest parent");
        let mut bytes = serde_json::to_vec_pretty(manifest).expect("manifest JSON");
        bytes.push(b'\n');
        fs::write(path, bytes).expect("projection manifest");
    }

    fn schema_two_manifest(path: &Path, base: &[u8]) -> UserProjectionManifest {
        let entry = UserProjectionEntry {
            path: portable(path),
            digest: sha256_digest(base),
        };
        UserProjectionManifest {
            schema_version: 2,
            product_version: env!("CARGO_PKG_VERSION").to_owned(),
            package_version: Some(env!("HIVE_PACKAGE_VERSION").to_owned()),
            setup_digest: sha256_digest(b"fixture setup\n"),
            entries: vec![entry.clone()],
            base_entries: vec![UserProjectionBaseEntry {
                path: entry.path,
                digest: entry.digest,
                content: String::from_utf8(base.to_vec()).expect("UTF-8 base"),
            }],
        }
    }

    fn seed_legacy_070_projection(
        root: &Path,
        config: &UserSetupConfig,
    ) -> (Vec<String>, Vec<u8>, usize) {
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(config, &catalog).expect("skill closure");
        let old_files = user_projection_files_with_local_skills(config, &skills, true)
            .expect("legacy files")
            .into_iter()
            .filter(|(path, _)| !path.ends_with("agents/openai.yaml"))
            .collect::<BTreeMap<_, _>>();
        for (relative, bytes) in &old_files {
            let full = root.join(relative);
            fs::create_dir_all(full.parent().expect("projection parent"))
                .expect("projection parent");
            fs::write(full, bytes).expect("legacy projection bytes");
        }
        let answers = canonical_config(config).expect("answers");
        let answer_path = root.join(USER_SETUP_RELATIVE);
        fs::create_dir_all(answer_path.parent().expect("answers parent")).expect("answers parent");
        fs::write(answer_path, &answers).expect("saved answers");
        let manifest = UserProjectionManifest {
            schema_version: 1,
            product_version: "0.7.0".to_owned(),
            package_version: None,
            setup_digest: sha256_digest(&answers),
            entries: old_files
                .iter()
                .map(|(relative, bytes)| UserProjectionEntry {
                    path: portable(relative),
                    digest: sha256_digest(bytes),
                })
                .collect(),
            base_entries: Vec::new(),
        };
        write_projection_manifest(root, &manifest);
        (skills, answers, old_files.len())
    }

    fn seeded_projection_plan(
        base: &[u8],
        local: Vec<u8>,
    ) -> (AppliedProjection, Vec<u8>, PathBuf) {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config.selected_hosts = vec![SelectedHost::Claude];
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let files = user_projection_files(&config, &skills).expect("desired files");
        let path = PathBuf::from(".agents/skills/user-setup/SKILL.md");
        let incoming = files.get(&path).expect("user-setup source").clone();
        let full = temporary.path().join(&path);
        fs::create_dir_all(full.parent().expect("skill parent")).expect("skill parent");
        fs::write(&full, local).expect("local Skill");
        write_projection_manifest(temporary.path(), &schema_two_manifest(&path, base));
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        let planned = plan_user_projection(
            &root,
            &config,
            &skills,
            &canonical_config(&config).expect("answers"),
        )
        .expect("projection plan");
        (planned, incoming, path)
    }

    #[test]
    fn user_setup_help_describes_all_modes() {
        assert!(USER_SETUP_USAGE.contains("--scope user"));
        assert!(USER_SETUP_USAGE.contains("--dry-run|--apply|--validate"));
        assert!(USER_SETUP_USAGE.contains("--output json"));
    }

    #[test]
    fn validation_uses_installed_projection_binding_for_equivalent_answers() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let config = valid_config();
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let answers = canonical_config(&config).expect("canonical answers");
        let installed = [b"# locally preserved formatting\n".as_slice(), &answers].concat();
        let setup_path = temporary.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(setup_path.parent().expect("setup parent")).expect("setup parent");
        fs::write(&setup_path, &installed).expect("installed setup");
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        apply_user_projection(&root, &config, &skills, &installed).expect("installed projection");
        let manifest_path = temporary.path().join(USER_PROJECTION_MANIFEST_RELATIVE);
        let manifest_before = fs::read(&manifest_path).expect("installed manifest");

        assert!(validate_user_projection(&root, &config, &skills, &answers).is_err());
        validate_user_projection(&root, &config, &skills, &installed)
            .expect("installed binding validates without rewriting the receipt");
        assert_eq!(
            fs::read(&manifest_path).expect("manifest after validation"),
            manifest_before
        );
    }

    #[test]
    fn validation_accepts_kept_user_content_and_refuses_real_drift() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config.selected_hosts = vec![SelectedHost::Claude];
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let answers = canonical_config(&config).expect("answers");
        let setup_path = temporary.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(setup_path.parent().expect("setup parent")).expect("setup parent");
        fs::write(&setup_path, &answers).expect("installed setup");
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        apply_user_projection(&root, &config, &skills, &answers).expect("installed projection");
        let answer_path = temporary.path().join("answers.yml");
        fs::write(&answer_path, &answers).expect("answers");
        let manifest_path = temporary.path().join(USER_PROJECTION_MANIFEST_RELATIVE);
        let manifest = fs::read(&manifest_path).expect("installed manifest");
        let projection_path = temporary.path().join(".agents/skills/user-setup/SKILL.md");
        let projection = fs::read(&projection_path).expect("installed projection");
        fs::write(&projection_path, b"foreign local change\n").expect("local change");

        let arguments = Arguments {
            answers: answer_path.clone(),
            mode: SetupMode::Validate,
            user_root: temporary
                .path()
                .canonicalize()
                .expect("canonical user root"),
            root_cap: super::super::user_install::open_user_root_for_setup(temporary.path())
                .expect("validation root"),
        };
        // The host itself is not installed here, so only the projection part is asserted.
        if let Err(error) = execute(&arguments) {
            assert!(
                error.message().contains("host validation failed"),
                "{}",
                error.message()
            );
        }
        let directive = temporary.path().join(".agents/directives/00-hive-user.md");
        let directive_bytes = fs::read(&directive).expect("directive");
        fs::remove_file(&directive).expect("deleted directive");
        let Err(error) = execute(&arguments) else {
            panic!("a deleted directive must fail");
        };
        assert_eq!(error.status(), "conflict");
        assert!(error
            .message()
            .contains(".agents/directives/00-hive-user.md"));
        fs::write(&directive, directive_bytes).expect("restored directive");

        fs::write(
            temporary.path().join(USER_PROJECTION_MANIFEST_RELATIVE),
            b"not a projection manifest\n",
        )
        .expect("malformed manifest");
        let arguments = Arguments {
            answers: answer_path.clone(),
            mode: SetupMode::Validate,
            user_root: temporary
                .path()
                .canonicalize()
                .expect("canonical user root"),
            root_cap: super::super::user_install::open_user_root_for_setup(temporary.path())
                .expect("validation root"),
        };
        let Err(error) = execute(&arguments) else {
            panic!("malformed receipt must fail");
        };
        assert_eq!(error.status(), "conflict");
        assert!(error.message().contains(USER_PROJECTION_MANIFEST_RELATIVE));

        fs::write(&manifest_path, manifest).expect("restore manifest");
        fs::write(&projection_path, projection).expect("restore projection");
        fs::write(&setup_path, b"schema_version: not-a-number\n")
            .expect("corrupted installed setup");
        let arguments = Arguments {
            answers: answer_path,
            mode: SetupMode::Validate,
            user_root: temporary
                .path()
                .canonicalize()
                .expect("canonical user root"),
            root_cap: super::super::user_install::open_user_root_for_setup(temporary.path())
                .expect("validation root"),
        };
        let Err(error) = execute(&arguments) else {
            panic!("corrupted installed setup must fail");
        };
        assert_eq!(error.status(), "conflict");
        assert!(error.message().contains("installed user setup is invalid"));
    }

    #[test]
    fn user_projection_replaces_an_authenticated_vanilla_base() {
        let mut config = valid_config();
        config.selected_hosts = vec![SelectedHost::Claude];
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let files = user_projection_files(&config, &skills).expect("desired files");
        let path = PathBuf::from(".agents/skills/user-setup/SKILL.md");
        let incoming = files.get(&path).expect("user-setup source").clone();
        let mut base = incoming.clone();
        let replaced = String::from_utf8(base.clone())
            .expect("UTF-8 Skill")
            .replace("# Agent-driven global setup", "# Earlier Setup Hive");
        base = replaced.into_bytes();
        assert_ne!(base, incoming, "synthetic old heading must differ");

        let (planned, expected, target) = seeded_projection_plan(&base, base.clone());
        let report = planned
            .reports
            .iter()
            .find(|report| report.path == portable(&target))
            .expect("target report");

        assert_eq!(expected, incoming);
        assert_eq!(report.disposition, MergeDisposition::IncomingReplace);
        assert!(!report.local_priority);
        assert!(planned
            .changes
            .iter()
            .any(|change| change.path == target
                && change.after.as_deref() == Some(incoming.as_slice())));
    }

    #[test]
    fn user_projection_merges_disjoint_local_edits_and_retains_overlaps() {
        let mut config = valid_config();
        config.selected_hosts = vec![SelectedHost::Claude];
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let files = user_projection_files(&config, &skills).expect("desired files");
        let path = PathBuf::from(".agents/skills/user-setup/SKILL.md");
        let incoming = files.get(&path).expect("user-setup source").clone();
        let base = String::from_utf8(incoming.clone())
            .expect("UTF-8 Skill")
            .replace("# Agent-driven global setup", "# Earlier Setup Hive")
            .into_bytes();
        assert_ne!(base, incoming, "synthetic old heading must differ");

        let mut disjoint_local = base.clone();
        disjoint_local.extend_from_slice(b"\n<!-- local note -->\n");
        let (merged, _, target) = seeded_projection_plan(&base, disjoint_local);
        let merged_report = merged
            .reports
            .iter()
            .find(|report| report.path == portable(&target))
            .expect("merged report");
        assert_eq!(merged_report.disposition, MergeDisposition::Merged);
        assert!(merged_report.local_priority);
        assert_eq!(merged_report.omitted_incoming_hunks, 0);
        assert!(merged
            .changes
            .iter()
            .find(|change| change.path == target)
            .and_then(|change| change.after.as_deref())
            .is_some_and(|bytes| bytes.ends_with(b"<!-- local note -->\n")));

        let overlap_local = String::from_utf8(base.clone())
            .expect("UTF-8 base")
            .replace("# Earlier Setup Hive", "# Local Setup Hive")
            .into_bytes();
        let (overlap, _, target) = seeded_projection_plan(&base, overlap_local);
        let overlap_report = overlap
            .reports
            .iter()
            .find(|report| report.path == portable(&target))
            .expect("overlap report");
        assert!(overlap_report.local_priority);
        assert!(overlap_report.omitted_incoming_hunks > 0);
        assert!(!overlap.changes.iter().any(|change| change.path == target));
    }

    #[test]
    fn user_projection_removes_an_authenticated_retired_global_skill_and_empty_leaf() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let config = valid_config();
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let answers = canonical_config(&config).expect("answers");
        let retired = PathBuf::from(".agents/skills/hive-knowledge-capture/SKILL.md");
        let historical = include_bytes!(
            "../../../harness/project-bases/0.7.0/skills/hive-knowledge-capture/SKILL.md"
        );
        let full = temporary.path().join(&retired);
        fs::create_dir_all(full.parent().expect("retired parent")).expect("retired parent");
        fs::write(&full, historical).expect("retired Hive Skill");
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");

        let planned = plan_user_projection(&root, &config, &skills, &answers)
            .expect("authenticated retired cleanup preview");
        assert!(planned.changes.iter().any(|change| {
            change.path == retired
                && change.before.as_deref() == Some(historical.as_slice())
                && change.after.is_none()
        }));

        apply_user_projection(&root, &config, &skills, &answers)
            .expect("authenticated retired cleanup apply");
        assert!(!full.exists());
        assert!(!temporary
            .path()
            .join(".agents/skills/hive-knowledge-capture")
            .exists());
    }

    #[test]
    fn user_projection_retires_only_authentic_team_goal_and_run_copies() {
        // OV170-238: a copy from before the ownership record goes only when its bytes are a
        // published release, and the 0.16.1 record authenticates every file it lists.
        let temporary = tempfile::tempdir().expect("temporary user root");
        let config = valid_config();
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let answers = canonical_config(&config).expect("answers");
        let write = |name: &str, bytes: &[u8]| {
            let path = temporary
                .path()
                .join(".agents/skills")
                .join(name)
                .join("SKILL.md");
            fs::create_dir_all(path.parent().expect("parent")).expect("parent");
            fs::write(&path, bytes).expect("Skill");
            path
        };
        let goal = write(
            "multi-goal",
            include_bytes!("../../../harness/project-bases/0.9.5/skills/multi-goal/SKILL.md"),
        );
        let mut edited =
            include_bytes!("../../../harness/project-bases/0.9.5/skills/team-execution/SKILL.md")
                .to_vec();
        edited.extend_from_slice(b"\n# my note\n");
        let team = write("team-execution", &edited);
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        apply_user_projection(&root, &config, &skills, &answers).expect("retired cleanup");
        assert!(!goal.exists());
        assert_eq!(fs::read(team).expect("edited copy kept"), edited);

        let published = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../harness/user-bases/0.16.1/plugins/aigent-hive/skills");
        for relative in [
            "multi-goal/SKILL.md",
            "run/SKILL.md",
            "run/references/checkpoint.md",
            "run/references/handoff.md",
            "run/references/policy-review.md",
            "run/references/resume.md",
            "team-execution/SKILL.md",
            "team-execution/references/mediation.md",
        ] {
            let path = Path::new(".agents/skills").join(relative);
            let mut bytes = fs::read(published.join(relative)).expect("published 0.16.1 file");
            let authentic = |bytes: &[u8]| {
                super::super::user_install::authentic_historical_user_skill("0.16.1", &path, bytes)
            };
            assert!(authentic(&bytes), "{relative}");
            bytes.extend_from_slice(b"\n# my note\n");
            assert!(!authentic(&bytes), "edited {relative}");
        }
    }

    /// UM-7 (OV170-255): an unedited `usage-guard` copy goes, an edited one stays. A copy from
    /// before the ownership record goes by its bytes; from 0.14.0 on the record lists each file
    /// and every release's bytes authenticate.
    #[test]
    fn um_7_only_an_unedited_old_usage_skill_is_removed() {
        let config = valid_config();
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let answers = canonical_config(&config).expect("answers");
        let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../harness");
        let edit = |bytes: &[u8]| [bytes, b"\n# my note\n"].concat();
        let published =
            fs::read(harness.join("project-bases/0.9.5/skills/usage-guard/SKILL.md")).unwrap();
        for (bytes, stays) in [(published.clone(), false), (edit(&published), true)] {
            let temporary = tempfile::tempdir().unwrap();
            let copy = temporary.path().join(".agents/skills/usage-guard/SKILL.md");
            fs::create_dir_all(copy.parent().unwrap()).unwrap();
            fs::write(&copy, &bytes).unwrap();
            let root =
                super::super::user_install::open_user_root_for_setup(temporary.path()).unwrap();
            apply_user_projection(&root, &config, &skills, &answers).unwrap();
            assert_eq!(copy.exists(), stays);
            if stays {
                assert_eq!(fs::read(&copy).unwrap(), bytes);
            }
        }
        for version in ["0.14.0", "0.15.3", "0.16.1"] {
            for file in ["SKILL.md", "references/control.md", "references/sensors.md"] {
                let relative = Path::new("skills/usage-guard").join(file);
                let bytes = fs::read(
                    harness
                        .join("user-bases")
                        .join(version)
                        .join("plugins/aigent-hive")
                        .join(&relative),
                )
                .unwrap();
                let path = Path::new(".agents").join(&relative);
                let authentic = |bytes: &[u8]| {
                    super::super::user_install::authentic_historical_user_skill(
                        version, &path, bytes,
                    )
                };
                assert!(authentic(&bytes), "{version} {file}");
                assert!(!authentic(&edit(&bytes)), "{version} edited {file}");
            }
        }
    }

    /// Settings files real releases wrote (the U3 corpus), by file name.
    fn stored_settings(name: &str) -> Vec<u8> {
        fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/schema-corpus/user-setup/v2")
                .join(name),
        )
        .unwrap()
    }

    const RELEASED_SETTINGS: [&str; 3] = [
        "0.14.0-thresholds.yml",
        "0.16.1-host-windows.yml",
        "0.17.0-test.28-discord-channels.yml",
    ];

    /// UM-5 (OV170-255): the old thresholds are the notice threshold and the automatic-work
    /// floor, and no choice or Discord channel is lost.
    #[test]
    fn um_5_released_settings_keep_thresholds_channels_and_choices() {
        let floors = |name: &str| {
            let config = parse_and_validate_installed_config(&stored_settings(name)).unwrap();
            assert_eq!(config.schema_version, USER_SETUP_VERSION, "{name}");
            let monitor = &config.usage_monitor;
            assert!(monitor.projection_enabled() && monitor.threshold_enabled());
            let notice = crate::usage_tools::effective_limits(monitor, SelectedHost::Codex);
            // The same numbers hold back automatic work.
            assert_eq!(monitor.five_hour_threshold("codex", None), notice.five_hour);
            assert_eq!(
                Some(monitor.weekly_floor("codex", None).percent),
                notice.weekly
            );
            (notice.five_hour, notice.weekly)
        };
        assert_eq!(floors(RELEASED_SETTINGS[0]), (Some(17), Some(17)));
        assert_eq!(floors(RELEASED_SETTINGS[1]), (Some(12), Some(34)));
        assert_eq!(floors(RELEASED_SETTINGS[2]), (Some(12), Some(36)));
        for name in RELEASED_SETTINGS {
            let bytes = stored_settings(name);
            let old: JsonValue = serde_yaml::from_slice(&bytes).unwrap();
            let config = parse_and_validate_installed_config(&bytes).unwrap();
            for (key, record) in old["preference_decisions"].as_object().unwrap() {
                if key.ends_with("webhook_url_env") {
                    continue;
                }
                let key = hive_core::usage_name_migration::settings_pointer(key);
                let kept = &config.preference_decisions[&key];
                assert_eq!(json!(kept.origin), record["origin"], "{name} {key}");
                assert_eq!(json!(kept.decided_at), record["decided_at"], "{name} {key}");
            }
        }
        let discord = parse_and_validate_installed_config(&stored_settings(RELEASED_SETTINGS[2]))
            .unwrap()
            .usage_monitor
            .discord;
        let channel = |category| discord.channel_for(category);
        assert_eq!(
            channel(DiscordCategory::UsageMonitor),
            Some("100000000000000002")
        );
        assert_eq!(channel(DiscordCategory::Loop), Some("100000000000000003"));
        assert_eq!(
            channel(DiscordCategory::Decision),
            Some("100000000000000001")
        );
    }

    /// UM-5 and UM-6 (OV170-255): the file is backed up as it was, then stored once.
    #[test]
    fn um_6_the_settings_file_moves_once_after_a_backup() {
        for name in RELEASED_SETTINGS {
            let temporary = tempfile::tempdir().unwrap();
            let user = temporary.path().canonicalize().unwrap();
            let path = user.join(USER_SETUP_RELATIVE);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let before = stored_settings(name);
            fs::write(&path, &before).unwrap();
            let read_before = parse_and_validate_installed_config(&before).unwrap();

            let backup = store_current_usage_names(&user).unwrap().expect(name);
            let copy = user.join(&backup).join("files").join(USER_SETUP_RELATIVE);
            assert_eq!(fs::read(&copy).unwrap(), before, "{name}");
            let after = fs::read(&path).unwrap();
            let text = String::from_utf8(after.clone()).unwrap();
            assert!(text.starts_with("schema_version: 3\n"), "{name}");
            for old in ["guard", "enforce"] {
                assert!(!text.contains(old), "{name}: {old}");
            }
            assert_eq!(
                parse_and_validate_installed_config(&after).unwrap(),
                read_before,
                "{name}"
            );

            assert_eq!(store_current_usage_names(&user).unwrap(), None, "{name}");
            assert_eq!(fs::read(&path).unwrap(), after, "{name}");
        }
    }

    #[test]
    fn user_projection_preserves_a_modified_or_foreign_retired_name() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let config = valid_config();
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let answers = canonical_config(&config).expect("answers");
        let retired = PathBuf::from(".agents/skills/hive-knowledge-capture/SKILL.md");
        let full = temporary.path().join(&retired);
        fs::create_dir_all(full.parent().expect("retired parent")).expect("retired parent");
        let foreign = b"---\nname: hive-knowledge-capture\n---\n# User Skill\n";
        fs::write(&full, foreign).expect("foreign Skill");
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");

        let planned = plan_user_projection(&root, &config, &skills, &answers)
            .expect("foreign retired-name preview");
        assert!(!planned.changes.iter().any(|change| change.path == retired));
        assert_eq!(fs::read(full).expect("foreign Skill retained"), foreign);
    }

    #[test]
    fn legacy_user_projection_without_an_authenticated_base_stays_unchanged() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let path = PathBuf::from(".agents/skills/user-setup/SKILL.md");
        let full = temporary.path().join(&path);
        fs::create_dir_all(full.parent().expect("skill parent")).expect("skill parent");
        let local = b"local-only setup instructions\n".to_vec();
        fs::write(&full, &local).expect("local Skill");
        let manifest = UserProjectionManifest {
            schema_version: 1,
            product_version: "0.8.0".to_owned(),
            package_version: None,
            setup_digest: sha256_digest(b"fixture setup\n"),
            entries: vec![UserProjectionEntry {
                path: portable(&path),
                digest: sha256_digest(&local),
            }],
            base_entries: Vec::new(),
        };
        write_projection_manifest(temporary.path(), &manifest);
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        let config = valid_config();
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");

        let applied = apply_user_projection(
            &root,
            &config,
            &skills,
            &canonical_config(&config).expect("answers"),
        )
        .expect("an unknown original never stops the refresh");

        assert!(!applied.changes.iter().any(|change| change.path == path));
        assert_eq!(fs::read(full).expect("unchanged local Skill"), local);
    }

    #[test]
    fn test_three_global_projection_has_an_authenticated_vanilla_upgrade_base() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config.selected_hosts = vec![SelectedHost::Claude];
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("skill closure");
        let mut old_files = user_projection_files(&config, &skills).expect("old files");
        let path = PathBuf::from(".agents/skills/user-setup/SKILL.md");
        old_files.insert(
            path.clone(),
            include_bytes!("../../../harness/user-bases/0.9.0-test.3/skills/setup-hive/SKILL.md")
                .to_vec(),
        );
        for (relative, bytes) in &old_files {
            let full = temporary.path().join(relative);
            fs::create_dir_all(full.parent().expect("projection parent"))
                .expect("projection parent");
            fs::write(full, bytes).expect("old projection bytes");
        }
        let answers = canonical_config(&config).expect("answers");
        let answer_path = temporary.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(answer_path.parent().expect("answers parent")).expect("answers parent");
        fs::write(answer_path, &answers).expect("saved answers");
        let manifest = UserProjectionManifest {
            schema_version: 1,
            product_version: "0.9.0".to_owned(),
            package_version: None,
            setup_digest: sha256_digest(&answers),
            entries: old_files
                .iter()
                .map(|(relative, bytes)| UserProjectionEntry {
                    path: portable(relative),
                    digest: sha256_digest(bytes),
                })
                .collect(),
            base_entries: Vec::new(),
        };
        write_projection_manifest(temporary.path(), &manifest);
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");

        let planned = plan_user_projection(&root, &config, &skills, &answers)
            .expect("test.3 vanilla upgrade preview");
        let report = planned
            .reports
            .iter()
            .find(|report| report.path == portable(&path))
            .expect("user-setup report");

        assert_eq!(report.disposition, MergeDisposition::IncomingReplace);
        assert!(!report.local_priority);
    }

    /// Upgrade contract U4 (OV170-088): the active Skill list is derived state. Damage to it
    /// is copied aside and the list is written again; it never stops a setup or an update.
    #[test]
    fn a_damaged_active_skill_list_is_kept_aside_and_written_again() {
        let damages: [&[u8]; 3] = [b"{{{ damaged \x00\xff", b"not: [what, hive, wrote\n", b""];
        for damage in damages {
            let temporary = tempfile::tempdir().expect("temporary user root");
            let config = valid_config();
            let catalog = parse_and_validate_catalog().expect("catalog");
            let skills = resolve_skills(&config, &catalog).expect("skill closure");
            let answers = canonical_config(&config).expect("answers");
            let root = super::super::user_install::open_user_root_for_setup(temporary.path())
                .expect("root");
            apply_user_projection(&root, &config, &skills, &answers).expect("first projection");
            let list = temporary.path().join(ACTIVE_SKILLS);
            let written = fs::read(&list).expect("active Skill list");
            fs::write(&list, damage).expect("damage");

            let applied = apply_user_projection(&root, &config, &skills, &answers)
                .expect("damaged derived state must not stop the projection");

            assert_eq!(fs::read(&list).expect("list written again"), written);
            let reason = applied
                .reports
                .iter()
                .find(|report| report.path == ACTIVE_SKILLS)
                .and_then(|report| report.reason.clone())
                .expect("the report names the damaged file");
            let copy = reason.rsplit("copy ").next().expect("copy location");
            assert!(reason.starts_with(DAMAGED_DERIVED), "{reason}");
            assert_eq!(
                fs::read(temporary.path().join(copy)).expect("kept copy"),
                damage
            );
            let again = plan_user_projection(&root, &config, &skills, &answers).expect("again");
            assert!(again.changes.is_empty(), "a second run changes nothing");
        }
    }

    #[test]
    fn legacy_070_global_projection_has_an_authenticated_vanilla_upgrade_base() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config.selected_hosts = vec![SelectedHost::Claude];
        let (skills, answers, old_file_count) =
            seed_legacy_070_projection(temporary.path(), &config);
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");

        let planned = plan_user_projection(&root, &config, &skills, &answers)
            .expect("0.7.0 vanilla upgrade preview");
        let manifest = planned
            .changes
            .iter()
            .find(|change| change.path == Path::new(USER_PROJECTION_MANIFEST_RELATIVE))
            .and_then(|change| change.after.as_deref())
            .expect("schema-2 manifest update");
        let upgraded: UserProjectionManifest =
            serde_json::from_slice(manifest).expect("upgraded projection manifest");

        assert_eq!(upgraded.schema_version, 2);
        assert_eq!(upgraded.product_version, env!("CARGO_PKG_VERSION"));
        assert!(upgraded.package_version.is_some());
        let catalog = parse_and_validate_catalog().expect("catalog");
        let current_skills = resolve_skills(&config, &catalog).expect("skill closure");
        let current_files = user_projection_files(&config, &current_skills).expect("current files");
        assert!(current_files.len() > old_file_count);
        assert_eq!(upgraded.base_entries.len(), current_files.len());
        assert!(planned.changes.iter().any(|change| {
            change
                .path
                .to_string_lossy()
                .ends_with("/agents/openai.yaml")
                && change.before.is_none()
                && change.after.is_some()
        }));
    }

    /// OV170-344: a record of 0.7.0 or an early 0.9.0 test names digests only. It never stops an
    /// update, whatever changed since: the settings, the file list, or a file.
    #[test]
    fn an_older_record_that_no_longer_matches_never_stops_and_keeps_user_changes() {
        let note = b"\n<!-- local note -->\n";
        let old_rule = b"- An earlier Hive rule that this release replaced.\n";
        for host in [
            SelectedHost::Claude,
            SelectedHost::Codex,
            SelectedHost::Antigravity,
        ] {
            for version in ["0.7.0", "0.9.0"] {
                for change in ["settings", "no settings", "file list", "gone", "edited"] {
                    let label = format!("{host:?} {version} {change}");
                    let temporary = tempfile::tempdir().expect("temporary user root");
                    let home = temporary.path();
                    let mut config = valid_config();
                    config.selected_hosts = vec![host];
                    let (skills, answers, _) = seed_legacy_070_projection(home, &config);
                    let desired = user_projection_files(&config, &skills).expect("files");
                    let directive = PathBuf::from(".agents/directives/00-hive-user.md");
                    let skill = PathBuf::from(".agents/skills/user-setup/SKILL.md");
                    // The directive as that release wrote it, and its digest in the record.
                    let older = [desired[&directive].as_slice(), old_rule].concat();
                    fs::write(home.join(&directive), &older).expect("old directive");
                    let record = home.join(USER_PROJECTION_MANIFEST_RELATIVE);
                    let mut manifest: UserProjectionManifest =
                        serde_json::from_slice(&fs::read(&record).expect("record")).expect("JSON");
                    version.clone_into(&mut manifest.product_version);
                    for entry in &mut manifest.entries {
                        if entry.path == portable(&directive) {
                            entry.digest = sha256_digest(&older);
                        }
                    }
                    let mut edited = fs::read(home.join(&skill)).expect("Skill");
                    match change {
                        "settings" => manifest.setup_digest = sha256_digest(b"other settings"),
                        "no settings" => {
                            fs::remove_file(home.join(USER_SETUP_RELATIVE)).expect("settings");
                        }
                        "file list" => {
                            manifest.entries.pop();
                        }
                        "gone" => fs::remove_file(home.join(&skill)).expect("Skill"),
                        _ => {
                            edited.extend_from_slice(note);
                            fs::write(home.join(&skill), &edited).expect("edited Skill");
                            fs::write(home.join(&directive), [older.as_slice(), note].concat())
                                .expect("edited directive");
                        }
                    }
                    write_projection_manifest(home, &manifest);
                    let root =
                        super::super::user_install::open_user_root_for_setup(home).expect("root");

                    apply_user_projection(&root, &config, &skills, &answers).expect(&label);

                    let text = fs::read(home.join(&directive)).expect("directive");
                    if change == "edited" {
                        assert!(text.ends_with(note), "{label}");
                        assert_eq!(
                            fs::read(home.join(&skill)).expect("Skill"),
                            edited,
                            "{label}"
                        );
                    } else {
                        // Unchanged since that release: Hive's, so the new text replaces it.
                        assert_eq!(text, desired[&directive], "{label}");
                    }
                    if change == "gone" {
                        assert!(!home.join(&skill).exists(), "{label}");
                    }
                    let written: UserProjectionManifest =
                        serde_json::from_slice(&fs::read(&record).expect("record")).expect("JSON");
                    assert_eq!(written.schema_version, 2, "{label}");
                    let again = plan_user_projection(&root, &config, &skills, &answers)
                        .expect("second plan");
                    assert!(
                        again.changes.is_empty(),
                        "{label}: a second run changes nothing"
                    );
                }
            }
        }
    }

    #[test]
    fn embedded_user_setup_catalog_is_valid() {
        let catalog = parse_and_validate_catalog().expect("catalog");
        assert_eq!(catalog.schema_version, 1);
        assert_eq!(catalog.mandatory_skills, ["user-setup"]);
        assert_eq!(catalog.optional_third_party_skills.len(), 0);
    }

    #[test]
    fn all_skill_mode_resolves_every_implemented_builtin() {
        let mut config = valid_config();
        config.skills = SkillPreferences {
            mode: SkillSelectionMode::All,
            selected: Vec::new(),
        };
        let catalog = parse_and_validate_catalog().expect("catalog");
        let expected = embedded_catalog()
            .expect("built-in catalog")
            .skills
            .into_iter()
            .filter(|entry| {
                matches!(
                    entry.availability,
                    hive_projection::Availability::Implemented
                )
            })
            .map(|entry| entry.name)
            .collect::<BTreeSet<_>>();

        assert_eq!(
            resolve_skills(&config, &catalog)
                .expect("all built-ins")
                .into_iter()
                .collect::<BTreeSet<_>>(),
            expected
        );
    }

    #[test]
    fn legacy_recommended_selection_requires_saved_config_and_preserves_its_closure() {
        let legacy = br"
schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
profile:
  id: web-developer
persona:
  id: balanced
selected_hosts:
  - codex
skills:
  mode: recommended
  recommended_suite: web-developer
usage_monitor:
  threshold_remaining_percent: 20
";
        let error = parse_and_validate_config(legacy).expect_err("new quick-answer rejects suite");
        assert!(error.message().contains("no longer accepted"));

        let migrated =
            parse_and_validate_installed_config(legacy).expect("existing setting migration");
        assert_eq!(migrated.skills.mode, SkillSelectionMode::Individual);
        assert!(migrated
            .skills
            .selected
            .contains(&"usage-monitor".to_owned()));
        assert!(!migrated
            .skills
            .selected
            .contains(&"quick-answer".to_owned()));
        let canonical = String::from_utf8(canonical_config(&migrated).expect("new format"))
            .expect("UTF-8 config");
        assert!(canonical.contains("mode: individual"));
        assert!(!canonical.contains("recommended_suite"));
    }

    #[test]
    fn legacy_individual_skill_names_migrate_to_short_public_names() {
        let legacy = br"
schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
profile:
  id: web-developer
persona:
  id: balanced
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - setup-hive
    - hive-knowledge-capture
    - ai-slop-cleaner
usage_monitor:
  threshold_remaining_percent: 20
";
        let config = parse_and_validate_config(legacy).expect("legacy individual selection");

        assert_eq!(
            config.skills.selected,
            ["ai-slop-cleaner", "knowledge-capture", "user-setup"]
        );
        let canonical = String::from_utf8(canonical_config(&config).expect("canonical config"))
            .expect("UTF-8 canonical config");
        assert!(canonical.contains("- ai-slop-cleaner"));
        assert!(!canonical.contains("code-polish"));
    }

    #[test]
    fn legacy_single_profile_migrates_to_user_contexts_without_losing_description() {
        let migrated = parse_and_validate_config(
            r"
schema_version: 1
interface_language: ko
wiki:
  language: both
profile:
  id: custom
  custom_description: 웹과 게임을 함께 만듦
persona:
  id: balanced
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - user-setup
usage_monitor:
  threshold_remaining_percent: 20
"
            .as_bytes(),
        )
        .expect("legacy profile migration");

        assert_eq!(migrated.profile.contexts.len(), 0);
        assert_eq!(
            migrated.profile.description.as_deref(),
            Some("웹과 게임을 함께 만듦")
        );
        let canonical = String::from_utf8(canonical_config(&migrated).expect("canonical config"))
            .expect("UTF-8 config");
        assert!(canonical.contains("contexts: []"));
        assert!(canonical.contains("description: 웹과 게임을 함께 만듦"));
        assert!(!canonical.contains("custom_description"));
    }

    #[test]
    fn user_profile_accepts_multiple_contexts_without_affecting_skill_resolution() {
        let config = parse_and_validate_config(
            r"
schema_version: 1
interface_language: ko
wiki:
  language: ko
profile:
  contexts:
    - web-developer
    - game-developer
  description: 웹과 게임을 함께 만듦
persona:
  id: strict
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - quick-answer
usage_monitor:
  threshold_remaining_percent: 20
"
            .as_bytes(),
        )
        .expect("multiple contexts");
        let catalog = parse_and_validate_catalog().expect("catalog");

        assert_eq!(
            resolve_skills(&config, &catalog).expect("skill resolution"),
            ["quick-answer", "user-setup"]
        );
    }

    #[test]
    fn legacy_defaults_enable_wiki_and_keep_guard_native_first() {
        let config = parse_and_validate_installed_config(
            br"
schema_version: 1
interface_language: en
wiki:
  language: both
profile:
  id: non-developer
persona:
  id: friendly
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - user-setup
usage_monitor:
  threshold_remaining_percent: 20
",
        )
        .expect("defaults");

        assert!(config.wiki.enabled);
        assert!(!config.usage_monitor.enabled);
        assert_eq!(config.usage_monitor.threshold_remaining_percent, 20);
        assert!(!config.usage_monitor.codexbar_fallback_enabled);
        assert!(config.usage_monitor.quota_reset_enabled);
        assert!(!config.usage_monitor.discord.enabled);
        assert!(config.usage_monitor.discord.default_channel_id.is_none());
        assert_eq!(
            config.usage_monitor.discord.request_privacy,
            DiscordRequestPrivacy::Summary
        );
        assert_eq!(
            config.usage_monitor.discord.message_fields,
            default_discord_message_fields()
        );
    }

    #[test]
    fn new_setup_requires_a_user_selected_usage_threshold() {
        let error = parse_and_validate_config(
            br"
schema_version: 1
interface_language: en
wiki:
  language: both
profile:
  contexts:
    - non-developer
persona:
  id: friendly
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - user-setup
usage_monitor: {}
",
        )
        .expect_err("new setup rejects an omitted threshold");

        assert!(error.message().contains("threshold_remaining_percent"));
    }

    #[test]
    fn progress_preserves_only_nonsecret_answers_and_the_next_step() {
        let user_root = tempfile::tempdir().expect("temporary user root");
        let answers = user_root.path().join("answers.yml");
        std::fs::write(
            &answers,
            "interface_language: ko\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 37\n",
        )
        .expect("write answers");
        let save = parse_progress(&[
            "save".to_owned(),
            "--scope".to_owned(),
            "user".to_owned(),
            "--step".to_owned(),
            "discord-test".to_owned(),
            "--answers".to_owned(),
            answers.display().to_string(),
            "--user-root".to_owned(),
            user_root.path().display().to_string(),
            "--output".to_owned(),
            "json".to_owned(),
        ])
        .expect("progress save arguments");
        let saved = execute_progress(save).expect("progress save");
        assert_eq!(saved.code, "hive.user-setup-progress-saved");

        let status = parse_progress(&[
            "status".to_owned(),
            "--scope".to_owned(),
            "user".to_owned(),
            "--user-root".to_owned(),
            user_root.path().display().to_string(),
            "--output".to_owned(),
            "json".to_owned(),
        ])
        .expect("progress status arguments");
        let inspected = execute_progress(status).expect("progress status");
        assert_eq!(inspected.code, "hive.user-setup-progress-status");
        assert_eq!(inspected.data.expect("status data")["step"], "discord-test");

        std::fs::write(
            &answers,
            "usage_monitor:\n  webhook_url: https://discord.example/webhook\n",
        )
        .expect("write forbidden answers");
        let rejected = parse_progress(&[
            "save".to_owned(),
            "--scope".to_owned(),
            "user".to_owned(),
            "--step".to_owned(),
            "discord-test".to_owned(),
            "--answers".to_owned(),
            answers.display().to_string(),
            "--user-root".to_owned(),
            user_root.path().display().to_string(),
            "--output".to_owned(),
            "json".to_owned(),
        ])
        .and_then(execute_progress);
        let Err(rejected) = rejected else {
            panic!("progress accepts a webhook URL");
        };
        assert!(rejected.message().contains("webhook URL"));
    }

    #[test]
    fn project_progress_preserves_public_skill_sources_without_allowing_secret_urls() {
        use hive_core::preferences::PreferenceScope;
        let mut answers = serde_json::json!({"approved_optional_skills":[{
            "source":"https://example.invalid/fixture-readonly"
        }]});
        validate_progress_answers_for_scope(&answers, PreferenceScope::Project).unwrap();
        assert!(validate_progress_answers_for_scope(&answers, PreferenceScope::User).is_err());
        for source in [
            "https://user:password@example.invalid/skill",
            "https://example.invalid/skill?token=hidden",
            "https://example.invalid/skill#hidden",
            "https://discord.example/api/webhooks/hidden",
        ] {
            answers["approved_optional_skills"][0]["source"] = source.into();
            assert!(
                validate_progress_answers_for_scope(&answers, PreferenceScope::Project).is_err()
            );
        }
        answers["approved_optional_skills"][0]["source"] =
            "https://example.invalid/fixture-readonly".into();
        answers["approved_optional_skills"][0]["token"] = "hidden".into();
        assert!(validate_progress_answers_for_scope(&answers, PreferenceScope::Project).is_err());
        assert!(progress_contains_secret(&serde_json::json!({
            "source":"https://example.invalid/fixture-readonly"
        })));
    }

    #[test]
    fn project_progress_requires_the_target_and_reports_its_scope() {
        let root = crate::test_tempdir();
        let project = crate::test_tempdir();
        let mut arguments = vec![
            "status".to_owned(),
            "--scope".to_owned(),
            "project".to_owned(),
            "--user-root".to_owned(),
            root.path().display().to_string(),
            "--output".to_owned(),
            "json".to_owned(),
        ];
        assert!(parse_progress(&arguments).is_err());
        arguments.extend(["--target".to_owned(), project.path().display().to_string()]);
        let result = execute_progress(parse_progress(&arguments).unwrap()).unwrap();
        assert_eq!(result.code, "hive.project-setup-progress-status");
        hive_core::validate_json_schema(
            include_str!("../../../schemas/action-result.schema.json"),
            &serde_json::to_value(&result).unwrap(),
            "project progress result",
        )
        .unwrap();
        assert_eq!(result.data.unwrap()["binding"]["scope"], "project");
        assert!(!root.path().join(".hive").exists());
    }

    #[test]
    fn project_override_requires_a_registered_project_identity() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config
            .usage_monitor
            .project_overrides
            .insert("not-registered".to_owned(), 30);

        let error = validate_registered_project_overrides(&config, temporary.path())
            .expect_err("unregistered project override");

        assert!(error
            .message()
            .contains("not a registered project identity"));
    }

    #[test]
    fn discord_usage_notification_requires_guard_and_a_plain_channel_id() {
        let mut config = valid_config();
        config.usage_monitor.enabled = true;
        config.usage_monitor.discord.enabled = true;
        config.usage_monitor.discord.default_channel_id = None;
        validate_config_semantics(&config).expect("enabled without a channel is not-configured");
        config.usage_monitor.discord.default_channel_id = Some("123456789012345678".to_owned());
        config.usage_monitor.discord.request_privacy = DiscordRequestPrivacy::RawPrompt;
        validate_config_semantics(&config).expect("enabled Discord notification");

        config.usage_monitor.discord.default_channel_id =
            Some("HIVE_DISCORD_WEBHOOK_URL".to_owned());
        let error = validate_config_semantics(&config).expect_err("invalid channel ID rejected");
        assert!(error.message().contains("channel_id"));

        config.usage_monitor.discord.default_channel_id = Some("123456789012345678".to_owned());
        config.usage_monitor.enabled = false;
        let error = validate_config_semantics(&config).expect_err("monitor dependency rejected");
        assert!(error.message().contains("usage monitor"));

        config.usage_monitor.enabled = true;
        config.usage_monitor.discord.message_fields = vec![
            DiscordMessageField::Project,
            DiscordMessageField::RemainingUsage,
        ];
        validate_config_semantics(&config).expect("ordered Discord fields accepted");
        let canonical = String::from_utf8(canonical_config(&config).expect("canonical config"))
            .expect("UTF-8 config");
        assert!(canonical.contains("message_fields:\n    - project\n    - remaining-usage"));

        config.usage_monitor.discord.message_fields.clear();
        let error = validate_config_semantics(&config).expect_err("empty fields rejected");
        assert!(error.message().contains("message_fields"));
    }

    #[test]
    fn notion_wiki_is_rejected_by_the_v0_9_user_setup_schema() {
        let error = parse_and_validate_config(
            br"
schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
  backend: notion
  notion:
    workspace_id: workspace-a
    scope_id: scope-a
    local_index_consent: true
profile:
  id: non-developer
persona:
  id: balanced
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - user-setup
usage_monitor:
  threshold_remaining_percent: 20
",
        )
        .expect_err("v0.9 must not accept a Notion user setup");
        assert!(error.message().contains("/wiki/backend"));
    }

    #[test]
    fn disabled_wiki_removes_knowledge_skills_from_operational_projection() {
        let config = parse_and_validate_config(
            br"
schema_version: 1
interface_language: ko
wiki:
  enabled: false
  language: ko
profile:
  id: web-developer
persona:
  id: strict
selected_hosts:
  - codex
skills:
  mode: individual
  selected:
    - knowledge-capture
    - knowledge-manage
usage_monitor:
  enabled: true
  threshold_remaining_percent: 20
",
        )
        .expect("config");
        let catalog = parse_and_validate_catalog().expect("catalog");

        assert_eq!(
            resolve_skills(&config, &catalog).expect("closure"),
            ["usage-monitor", "user-setup"]
        );
    }

    #[test]
    fn enabled_wiki_resolves_knowledge_skill_dependency_closure() {
        let mut config = valid_config();
        config.skills.selected = vec!["knowledge-capture".to_owned()];
        let catalog = parse_and_validate_catalog().expect("catalog");

        assert_eq!(
            resolve_skills(&config, &catalog).expect("closure"),
            ["knowledge-capture", "knowledge-recall", "user-setup",]
        );
    }

    #[test]
    fn enabled_wiki_skill_resolves_the_complete_reused_knowledge_stack() {
        let mut config = valid_config();
        config.skills.selected = vec!["knowledge-manage".to_owned()];
        let catalog = parse_and_validate_catalog().expect("catalog");

        assert_eq!(
            resolve_skills(&config, &catalog).expect("closure"),
            [
                "knowledge-capture",
                "knowledge-manage",
                "knowledge-recall",
                "user-setup",
            ]
        );
    }

    #[test]
    fn disabled_usage_monitor_preserves_an_explicitly_selected_control_skill() {
        let mut config = valid_config();
        config.skills.selected = vec!["usage-monitor".to_owned()];
        let catalog = parse_and_validate_catalog().expect("catalog");

        assert_eq!(
            resolve_skills(&config, &catalog).expect("closure"),
            ["usage-monitor", "user-setup"]
        );
    }

    #[test]
    fn reconfigure_identifies_only_the_deselected_hosts_for_confirmed_deactivation() {
        let installed = valid_config();
        let installed_bytes = canonical_config(&installed).expect("installed bytes");
        let mut desired = installed;
        desired.selected_hosts = vec![SelectedHost::Codex];

        assert_eq!(
            host_deselections(Some(&installed_bytes), &desired).unwrap(),
            vec![SelectedHost::Claude]
        );
    }

    #[test]
    fn reconfigure_allows_host_addition_without_deselection() {
        let mut installed = valid_config();
        installed.selected_hosts = vec![SelectedHost::Codex];
        let installed_bytes = canonical_config(&installed).expect("installed bytes");
        let mut desired = installed;
        desired.selected_hosts = vec![SelectedHost::Codex, SelectedHost::Claude];

        assert_eq!(
            host_deselections(Some(&installed_bytes), &desired).unwrap(),
            Vec::<SelectedHost>::new()
        );
    }

    #[test]
    fn disabled_usage_monitor_rejects_codexbar_fallback() {
        let mut config = valid_config();
        config.usage_monitor.codexbar_fallback_enabled = true;

        let error =
            validate_config_semantics(&config).expect_err("disabled monitor cannot use fallback");

        assert_eq!(
            error.message(),
            "codexbar_fallback_enabled must be false when the usage monitor is disabled"
        );
    }

    #[test]
    fn user_profile_description_limit_counts_unicode_scalars() {
        let accepted = CatalogSelection {
            id: "custom".to_owned(),
            custom_description: Some("한".repeat(500)),
        };
        validate_custom_selection(&accepted, "persona").expect("500 Unicode scalars");

        let rejected = CatalogSelection {
            id: "custom".to_owned(),
            custom_description: Some("한".repeat(501)),
        };
        let error =
            validate_custom_selection(&rejected, "persona").expect_err("501 Unicode scalars");
        assert_eq!(
            error.message(),
            "custom persona custom_description must not exceed 500 Unicode scalar values"
        );
    }

    #[test]
    fn generic_user_directive_safely_includes_custom_descriptions() {
        let mut config = valid_config();
        config.profile = UserProfile {
            contexts: vec!["game-developer".to_owned(), "web-developer".to_owned()],
            description: Some("웹과 게임".to_owned()),
        };
        config.persona = CatalogSelection {
            id: "custom".to_owned(),
            custom_description: Some("friendly `but strict`".to_owned()),
        };

        let rendered =
            String::from_utf8(render_user_directive(&config, &["user-setup".to_owned()]))
                .expect("UTF-8 guidance");

        assert!(
            rendered.contains("- User contexts: `game-developer`, `web-developer` — `웹과 게임`")
        );
        assert!(rendered.contains("- Agent persona: `custom` — `` friendly `but strict` ``"));
    }

    #[test]
    fn user_directive_uses_the_selected_interface_language() {
        let mut config = valid_config();
        let english = String::from_utf8(render_user_directive(&config, &["user-setup".to_owned()]))
            .expect("English guidance");
        assert!(english.contains("# Aigent Hive user preferences"));
        assert!(english.contains(
            "Use English for every question and response unless the user explicitly requests another language for the current response"
        ));
        assert!(english.contains(
            "A message written in another language does not by itself change this preference"
        ));
        assert!(english.contains(
            "Unless the user explicitly requests another language for the current prompt, write the prompt in English"
        ));
        assert!(english.contains("For every passed, failed, skipped, deferred"));
        assert!(english.contains("a progress report is not closure"));
        assert!(!english.contains("optional refine suggestion"));
        assert!(
            english.contains(crate::user_directives::decision_rules_block(
                crate::user_directives::UserDirectiveLanguage::En
            ))
        );
        assert!(english.contains(crate::user_directives::guard_rules_block(
            crate::user_directives::UserDirectiveLanguage::En
        )));
        assert!(english.contains(crate::user_directives::migration_block(
            crate::user_directives::UserDirectiveLanguage::En
        )));
        assert!(!english.contains("# Aigent Hive 사용자 설정"));

        config.interface_language = InterfaceLanguage::Ko;
        let korean = String::from_utf8(render_user_directive(&config, &["user-setup".to_owned()]))
            .expect("Korean guidance");
        assert!(korean.contains("# Aigent Hive 사용자 설정"));
        assert!(korean.contains("명시적 요청이 없는 한 모든 질문과 응답에 한국어 사용"));
        assert!(korean.contains("다른 언어로 작성된 메시지만으로 이 선호를 변경하지 않음"));
        assert!(korean
            .contains("현재 프롬프트 언어를 사용자가 명시하지 않은 경우 프롬프트는 영어로 작성"));
        assert!(korean.contains("통과·실패·건너뜀·연기·미검증·미지원"));
        assert!(korean.contains("진행 보고를 closure로 사용 금지"));
        assert!(!korean.contains("optional refine 제안"));
        assert!(
            korean.contains(crate::user_directives::decision_rules_block(
                crate::user_directives::UserDirectiveLanguage::Ko
            ))
        );
        assert!(korean.contains(crate::user_directives::guard_rules_block(
            crate::user_directives::UserDirectiveLanguage::Ko
        )));
        assert!(korean.contains(crate::user_directives::migration_block(
            crate::user_directives::UserDirectiveLanguage::Ko
        )));
        assert!(!korean.contains("# Aigent Hive user preferences"));
    }

    #[test]
    fn update_check_is_opt_in_and_projects_a_no_install_session_command() {
        let mut config = valid_config();
        assert!(!config.update_check.enabled);
        config.update_check.enabled = true;

        let rendered =
            String::from_utf8(render_user_directive(&config, &["user-setup".to_owned()]))
                .expect("English guidance");

        assert!(rendered.contains("- Daily update check: `enabled`"));
        assert!(rendered.contains("hive update --check --output json"));
        assert!(rendered.contains("must never install"));
    }

    #[test]
    fn vector_onboarding_guidance_is_localized_and_one_time() {
        let mut config = valid_config();
        let english = String::from_utf8(render_user_directive(&config, &["user-setup".to_owned()]))
            .expect("English guidance");
        assert!(english.contains("hive setup feature claim --id vector-search"));
        assert!(english.contains("Never treat no answer or cancellation as no"));
        assert!(vector_setup_prompt(
            InterfaceLanguage::En,
            &[USER_ROOT_COLLECTION_ID.to_owned()],
            "sha256:request",
        )
        .contains("fixed approved collection list"));

        config.interface_language = InterfaceLanguage::Ko;
        let korean = String::from_utf8(render_user_directive(&config, &["user-setup".to_owned()]))
            .expect("Korean guidance");
        assert!(korean.contains("무응답·취소를 아니요로 기록 금지"));
        assert!(vector_setup_prompt(
            InterfaceLanguage::Ko,
            &[USER_ROOT_COLLECTION_ID.to_owned()],
            "sha256:request",
        )
        .contains("고정 승인 모음"));
    }

    fn feature_arguments(root: &Path, action: FeatureAction) -> FeatureArguments {
        FeatureArguments {
            action,
            user_root: root.to_path_buf(),
            root_cap: super::super::user_install::open_user_root_for_setup(root)
                .expect("feature root"),
        }
    }

    #[test]
    fn vector_feature_claim_answer_and_prompt_preserve_the_one_time_contract() {
        let root = tempfile::tempdir().expect("feature fixture");
        let first_claim = execute_feature(&feature_arguments(root.path(), FeatureAction::Claim))
            .expect("first claim");
        assert_eq!(first_claim.code, "hive.user-feature-question-claimed");
        assert_eq!(first_claim.changed_paths, [USER_FEATURE_ANSWERS_RELATIVE]);
        let first_data = first_claim.data.expect("claim data");
        assert_eq!(first_data["question_required"], true);
        assert_eq!(first_data["question_pending"], true);

        let concurrent_claim =
            execute_feature(&feature_arguments(root.path(), FeatureAction::Claim))
                .expect("concurrent claim result");
        assert_eq!(
            concurrent_claim.code,
            "hive.user-feature-question-already-claimed"
        );
        assert_eq!(
            concurrent_claim.data.expect("concurrent data")["question_required"],
            false
        );

        let answer = execute_feature(&feature_arguments(
            root.path(),
            FeatureAction::Answer(VectorFeatureAnswer::Yes),
        ))
        .expect("yes answer");
        assert_eq!(answer.code, "hive.user-feature-answer-saved");
        let answer_data = answer.data.expect("answer data");
        assert_eq!(answer_data["answer"], "yes");
        assert!(answer_data["answered_at_unix"].as_u64().is_some());
        assert_eq!(answer_data["question_claim_active"], false);

        let prompt = execute_feature(&feature_arguments(root.path(), FeatureAction::Prompt))
            .expect("prompt");
        let prompt_data = prompt.data.expect("prompt data");
        assert_eq!(prompt_data["scope_collection_ids"], json!(["user-root"]));
        let digest = prompt_data["setup_request_digest"]
            .as_str()
            .expect("request digest");
        assert!(digest.starts_with("sha256:"));
        assert!(prompt_data["prompt"]
            .as_str()
            .expect("prompt text")
            .contains(digest));

        let no = execute_feature(&feature_arguments(
            root.path(),
            FeatureAction::Answer(VectorFeatureAnswer::No),
        ))
        .expect("explicit answer update");
        assert_eq!(no.data.expect("no data")["answer"], "no");
        let (_, saved) = load_feature_answers(
            &super::super::user_install::open_user_root_for_setup(root.path())
                .expect("saved feature root"),
        )
        .expect("saved answer");
        assert_eq!(saved.vector_search, Some(VectorFeatureAnswer::No));
        assert_eq!(
            saved.introduced_in.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert!(saved.answered_at_unix.is_some());
        assert_eq!(saved.question_claimed_at_unix, None);
    }

    #[test]
    fn vector_feature_claim_expires_without_identifying_a_host_session() {
        assert!(feature_claim_is_active(
            Some(100),
            100 + FEATURE_QUESTION_CLAIM_SECONDS - 1
        ));
        assert!(!feature_claim_is_active(
            Some(100),
            100 + FEATURE_QUESTION_CLAIM_SECONDS
        ));
        assert!(!feature_claim_is_active(Some(101), 100));
    }

    #[test]
    fn vector_feature_concurrent_claim_compare_and_swap_keeps_one_question_owner() {
        let root = tempfile::tempdir().expect("concurrent claim fixture");
        let capability = super::super::user_install::open_user_root_for_setup(root.path())
            .expect("feature root");
        let (before, original) = load_feature_answers(&capability).expect("initial answers");
        let mut first = original.clone();
        let mut second = original;
        first.question_claimed_at_unix = Some(100);
        second.question_claimed_at_unix = Some(101);

        save_feature_answers(&capability, before.as_deref(), &first).expect("first claim write");
        let error = save_feature_answers(&capability, before.as_deref(), &second)
            .expect_err("second stale claim must not overwrite first claim");
        assert_eq!(error.status(), "conflict");
        let (_, saved) = load_feature_answers(&capability).expect("saved claim");
        assert_eq!(saved.question_claimed_at_unix, Some(100));
    }

    #[test]
    fn transfer_preference_errors_do_not_echo_invalid_values() {
        let root = tempfile::tempdir().expect("preference fixture");
        let config = root.path().join(".hive/config");
        fs::create_dir_all(&config).expect("config directory");
        let bytes = b"schema_version: 1\nvector_search: sensitive-value-fixture\n";
        fs::write(config.join("user-feature-answers.yml"), bytes).expect("invalid fixture");
        let error = vector_search_enabled(root.path()).expect_err("invalid preference");
        assert!(!error.contains("sensitive-value-fixture"));
        assert_eq!(
            fs::read(config.join("user-feature-answers.yml")).unwrap(),
            bytes
        );
    }

    #[test]
    fn user_directive_gates_task_fact_autocapture_on_wiki_enablement() {
        let mut config = valid_config();
        let enabled = String::from_utf8(render_user_directive(
            &config,
            &["knowledge-capture".to_owned()],
        ))
        .expect("enabled guidance");
        assert!(enabled.contains("Recording is off by default. Before the final response, record a fact only when every condition holds"));
        // Hive knowledge replaces the host's own memory: project first, global only when general.
        assert!(enabled.contains("Hive knowledge is the memory"));
        assert!(enabled.contains("never keep a second copy in host memory"));
        assert!(enabled
            .contains("global user-root knowledge only when the fact applies beyond one project"));
        assert!(enabled.contains("only then may host memory keep it"));
        assert!(enabled.contains("without suggesting `.hive/` setup unless the user asks"));
        assert!(!enabled.contains("suggest `hive setup --target <project folder>`"));
        assert!(enabled.contains(
            "hive source-wiki query --target <source-root> --language en|ko --text <query>"
        ));
        assert!(enabled
            .contains("applies immediately after installation in every selected-host folder"));
        assert!(
            enabled.contains("An unregistered target falls back to user-root and shared knowledge")
        );
        assert!(enabled.contains("--scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key>"));
        assert!(enabled.contains("canonical Markdown and derived-index receipt"));
        assert!(enabled
            .contains("hive knowledge lint --target <home> --user-root <home> --output json"));
        assert!(enabled.contains("Missing project setup never skips lint"));
        assert!(enabled.contains("raw transcript"));

        config.interface_language = InterfaceLanguage::Ko;
        let korean = String::from_utf8(render_user_directive(
            &config,
            &["knowledge-capture".to_owned()],
        ))
        .expect("Korean enabled guidance");
        assert!(
            korean.contains("기록 안 함이 기본. 최종 응답 전 다음 조건을 모두 채운 사실만 기록")
        );
        assert!(korean.contains("Hive 지식이 기억 저장소"));
        assert!(korean.contains("앱 기억에 중복 저장 금지"));
        assert!(korean.contains("한 프로젝트를 넘어 적용되는 사실만 전역 user-root 지식에 기록"));
        assert!(korean.contains("`.hive/` 설정을 권유하지 않고"));
        assert!(!korean.contains("`hive setup --target <project folder>`를 제안"));
        assert!(korean.contains(
            "hive source-wiki query --target <source-root> --language en|ko --text <query>"
        ));
        assert!(korean.contains("설치 직후 선택 호스트의 모든 폴더에 적용"));
        assert!(korean.contains(
            "미등록 target은 project-private 지식을 제외한 user-root·shared 지식으로 폴백"
        ));
        assert!(korean.contains("--scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key>"));
        assert!(korean.contains("canonical Markdown과 derived-index receipt"));
        assert!(
            korean.contains("hive knowledge lint --target <home> --user-root <home> --output json")
        );
        assert!(korean.contains("프로젝트 설정이 없어도 lint 실행"));

        config.interface_language = InterfaceLanguage::En;
        config.wiki.enabled = false;
        let disabled = String::from_utf8(render_user_directive(
            &config,
            &["knowledge-capture".to_owned()],
        ))
        .expect("disabled guidance");
        assert!(!disabled.contains("hive knowledge remember --user-root"));
        assert!(disabled.contains("Global Wiki is disabled: do not write or refresh knowledge"));
    }

    #[test]
    fn project_preferences_bridge_preserves_codexbar_fallback_consent() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config.usage_monitor.enabled = true;
        config.usage_monitor.codexbar_fallback_enabled = true;
        let relative = temporary.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(relative.parent().expect("config parent")).expect("config directory");
        fs::write(&relative, canonical_config(&config).expect("config bytes"))
            .expect("operational config");

        let preferences = project_preferences(temporary.path()).expect("project preferences");

        assert!(preferences.usage_monitor_enabled);
        assert!(preferences.codexbar_fallback_enabled);
    }

    #[test]
    fn global_usage_threshold_update_keeps_projection_binding_current() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let mut config = valid_config();
        config.usage_monitor.enabled = true;
        config.usage_monitor.threshold_remaining_percent = 20;
        let bytes = canonical_config(&config).expect("config bytes");
        let config_path = temporary.path().join(USER_SETUP_RELATIVE);
        fs::create_dir_all(config_path.parent().expect("config parent")).expect("config directory");
        fs::write(&config_path, &bytes).expect("operational config");
        let root = super::super::user_install::open_user_root_for_setup(temporary.path())
            .expect("user root");
        let catalog = parse_and_validate_catalog().expect("catalog");
        let skills = resolve_skills(&config, &catalog).expect("resolved skills");
        apply_user_projection(&root, &config, &skills, &bytes).expect("initial projection");

        let update =
            set_operational_usage_threshold(temporary.path(), 5).expect("global threshold update");

        assert_eq!(update.previous, 20);
        assert_eq!(update.current, 5);
        assert!(update
            .changed_paths
            .iter()
            .any(|path| path == USER_SETUP_RELATIVE));
        let installed = load_operational_config(&root)
            .expect("load updated config")
            .expect("updated config");
        assert_eq!(installed.usage_monitor.threshold_remaining_percent, 5);
        validate_user_projection(&root, &installed, &skills, &update.config_bytes)
            .expect("updated projection binding");
    }

    #[test]
    fn global_threshold_with_valid_provenance_updates_atomically() {
        use hive_core::preferences::{
            DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
        };
        for origin in [DecisionOrigin::Explicit, DecisionOrigin::LegacyUnknown] {
            let temporary = tempfile::tempdir().expect("temporary user root");
            let mut config = valid_config();
            config.usage_monitor.enabled = true;
            config.usage_monitor.threshold_remaining_percent = 20;
            let decided_at = (origin == DecisionOrigin::Explicit).then_some(100);
            let threshold = PreferenceDecision::new(
                &json!(20),
                origin,
                PreferenceInput::Terminal,
                PreferenceScope::User,
                "0.14.0",
                decided_at,
            )
            .expect("threshold decision");
            let unrelated = PreferenceDecision::new(
                &serde_json::to_value(config.wiki.enabled).expect("wiki declaration"),
                DecisionOrigin::Explicit,
                PreferenceInput::Terminal,
                PreferenceScope::User,
                "0.14.0",
                Some(100),
            )
            .expect("unrelated decision");
            config.preference_decisions.insert(
                "/usage_monitor/threshold_remaining_percent".to_owned(),
                threshold,
            );
            config
                .preference_decisions
                .insert("/wiki/enabled".to_owned(), unrelated.clone());
            let bytes = canonical_config(&config).expect("config bytes");
            let config_path = temporary.path().join(USER_SETUP_RELATIVE);
            fs::create_dir_all(config_path.parent().expect("config parent"))
                .expect("config directory");
            fs::write(&config_path, &bytes).expect("operational config");
            let root = super::super::user_install::open_user_root_for_setup(temporary.path())
                .expect("user root");
            let catalog = parse_and_validate_catalog().expect("catalog");
            let skills = resolve_skills(&config, &catalog).expect("resolved skills");
            apply_user_projection(&root, &config, &skills, &bytes).expect("initial projection");

            let same = set_operational_usage_threshold(temporary.path(), 20).expect("same value");
            assert_eq!(same.changed_paths, Vec::<String>::new());
            assert_eq!(fs::read(&config_path).expect("unchanged config"), bytes);

            for target in [25_u8, 0, 99, 10] {
                let update = set_operational_usage_threshold(temporary.path(), target)
                    .expect("threshold update with valid provenance");
                assert_eq!(update.current, target);
                let installed = load_operational_config(&root)
                    .expect("load updated config")
                    .expect("updated config");
                assert_eq!(installed.usage_monitor.threshold_remaining_percent, target);
                let record =
                    &installed.preference_decisions["/usage_monitor/threshold_remaining_percent"];
                assert_eq!(record.origin, DecisionOrigin::ExternalChange);
                assert_eq!(record.decided_at, None);
                assert!(record.matches_declaration(&json!(target)).expect("digest"));
                assert_eq!(installed.preference_decisions["/wiki/enabled"], unrelated);
                assert_eq!(fs::read(&config_path).expect("config"), update.config_bytes);
                assert_eq!(
                    parse_and_validate_installed_config(&update.config_bytes)
                        .expect("reload published bytes"),
                    installed
                );
                validate_user_projection(&root, &installed, &skills, &update.config_bytes)
                    .expect("updated projection binding");
            }
        }
    }

    #[test]
    fn completed_legacy_setup_review_is_removed_only_on_exact_bytes() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let review = temporary.path().join(LEGACY_USER_SETUP_REVIEW_RELATIVE);
        fs::create_dir_all(review.parent().expect("review parent")).expect("review directory");
        fs::write(&review, LEGACY_USER_SETUP_REVIEW).expect("canonical legacy review");
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");

        assert!(remove_completed_legacy_setup_review(&root).expect("exact cleanup"));
        assert!(!review.exists());

        fs::write(&review, b"maintainer review notes\n").expect("foreign review bytes");
        assert!(!remove_completed_legacy_setup_review(&root).expect("preserve foreign"));
        assert_eq!(
            fs::read(&review).expect("preserved review"),
            b"maintainer review notes\n"
        );
    }

    #[test]
    fn post_commit_failures_restore_prior_config_and_projection() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let config = temporary.path().join(USER_SETUP_RELATIVE);
        let projection_path = PathBuf::from(".agents/directives/00-hive-user.md");
        let projection_file = temporary.path().join(&projection_path);
        fs::create_dir_all(config.parent().expect("config parent")).expect("config directory");
        fs::create_dir_all(projection_file.parent().expect("projection parent"))
            .expect("projection directory");
        let prior_config = b"prior config\n";
        let desired_config = b"desired config\n";
        let prior_projection = b"prior projection\n";
        let desired_projection = b"desired projection\n";
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        let projection = AppliedProjection {
            changes: vec![ProjectionChange {
                path: projection_path,
                before: Some(prior_projection.to_vec()),
                after: Some(desired_projection.to_vec()),
            }],
            changed_paths: Vec::new(),
            reports: Vec::new(),
        };
        let failures = [
            SetupError::Verification("injected operational config load failure".to_owned()),
            SetupError::Verification("applied user setup failed byte validation".to_owned()),
            SetupError::Conflict("injected legacy setup review removal failure".to_owned()),
        ];

        for primary in failures {
            fs::write(&config, desired_config).expect("committed config");
            fs::write(&projection_file, desired_projection).expect("activated projection");
            let expected_message = primary.message().to_owned();

            let error = finish_applied_setup(
                &root,
                temporary.path(),
                Some(prior_config),
                desired_config,
                true,
                &[],
                &projection,
                || Err(primary),
            )
            .expect_err("post-commit failure");

            assert_eq!(error.message(), expected_message);
            assert_eq!(fs::read(&config).expect("restored config"), prior_config);
            assert_eq!(
                fs::read(&projection_file).expect("restored projection"),
                prior_projection
            );
        }
    }

    #[test]
    fn post_commit_rollback_reports_all_independent_failures() {
        let temporary = tempfile::tempdir().expect("temporary user root");
        let config = temporary.path().join(USER_SETUP_RELATIVE);
        let projection_path = PathBuf::from(".agents/directives/00-hive-user.md");
        let projection_file = temporary.path().join(&projection_path);
        fs::create_dir_all(config.parent().expect("config parent")).expect("config directory");
        fs::create_dir_all(projection_file.parent().expect("projection parent"))
            .expect("projection directory");
        fs::write(&config, b"racing config\n").expect("racing config");
        fs::write(&projection_file, b"racing projection\n").expect("racing projection");
        let root =
            super::super::user_install::open_user_root_for_setup(temporary.path()).expect("root");
        let projection = AppliedProjection {
            changes: vec![ProjectionChange {
                path: projection_path,
                before: Some(b"prior projection\n".to_vec()),
                after: Some(b"desired projection\n".to_vec()),
            }],
            changed_paths: Vec::new(),
            reports: Vec::new(),
        };

        let error = finish_applied_setup(
            &root,
            temporary.path(),
            Some(b"prior config\n"),
            b"desired config\n",
            true,
            &[],
            &projection,
            || {
                Err(SetupError::Verification(
                    "injected validation failure".to_owned(),
                ))
            },
        )
        .expect_err("rollback must report every failure");

        assert_eq!(error.status(), "conflict");
        assert!(error.message().contains("user setup config:"));
        assert!(error.message().contains("user projection:"));
        assert_eq!(
            fs::read(&config).expect("preserved racing config"),
            b"racing config\n"
        );
        assert_eq!(
            fs::read(&projection_file).expect("preserved racing projection"),
            b"racing projection\n"
        );
    }

    fn seed_codex_delivery_fixture(root: &Path) -> (UserSetupConfig, Vec<String>, Vec<u8>) {
        let config = valid_config();
        let skills = resolve_skills(&config, &parse_and_validate_catalog().unwrap()).unwrap();
        let answers = canonical_config(&config).unwrap();
        let files = user_projection_files_with_local_skills(&config, &skills, true).unwrap();
        for (path, bytes) in &files {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), bytes).unwrap();
        }
        fs::write(root.join(USER_SETUP_RELATIVE), &answers).unwrap();
        let bytes = render_projection_manifest(&answers, &files).unwrap();
        // The fixture uses current embedded resources, not historical release bytes.
        let ledger: UserProjectionManifest = serde_json::from_slice(&bytes).unwrap();
        write_projection_manifest(root, &ledger);
        (config, skills, answers)
    }

    #[test]
    fn codex_user_projection_retires_all_exact_resources_and_is_idempotent() {
        let temporary = crate::test_tempdir();
        let (config, skills, answers) = seed_codex_delivery_fixture(temporary.path());
        let root = super::super::user_install::open_user_root_for_setup(temporary.path()).unwrap();
        let applied = apply_user_projection(&root, &config, &skills, &answers).unwrap();
        assert!(!temporary.path().join(".agents/skills/user-setup").exists());
        assert!(applied
            .changes
            .iter()
            .any(
                |change| change.path.ends_with("references/workflow.md") && change.after.is_none()
            ));
        assert_eq!(
            apply_user_projection(&root, &config, &skills, &answers)
                .unwrap()
                .changed_paths
                .len(),
            0
        );
        validate_user_projection(&root, &config, &skills, &answers).unwrap();
    }

    #[test]
    fn codex_user_projection_preserves_the_entire_modified_or_extended_skill() {
        for suffix in ["SKILL.md", "references/workflow.md", "custom.txt"] {
            let temporary = crate::test_tempdir();
            let (config, skills, answers) = seed_codex_delivery_fixture(temporary.path());
            let changed = temporary
                .path()
                .join(".agents/skills/user-setup")
                .join(suffix);
            fs::write(&changed, b"user-owned customization\n").unwrap();
            let root =
                super::super::user_install::open_user_root_for_setup(temporary.path()).unwrap();
            apply_user_projection(&root, &config, &skills, &answers).unwrap();
            assert_eq!(fs::read(changed).unwrap(), b"user-owned customization\n");
            assert!(temporary
                .path()
                .join(".agents/skills/user-setup/SKILL.md")
                .is_file());
            assert!(temporary
                .path()
                .join(".agents/skills/user-setup/references/workflow.md")
                .is_file());
            assert_eq!(
                apply_user_projection(&root, &config, &skills, &answers)
                    .unwrap()
                    .changed_paths
                    .len(),
                0
            );
            validate_user_projection(&root, &config, &skills, &answers).unwrap();
        }
    }

    #[test]
    fn codex_user_projection_rejects_a_change_after_the_cleanup_preview() {
        let temporary = crate::test_tempdir();
        let (config, skills, answers) = seed_codex_delivery_fixture(temporary.path());
        let root = super::super::user_install::open_user_root_for_setup(temporary.path()).unwrap();
        let preview = plan_user_projection(&root, &config, &skills, &answers).unwrap();
        let changed = temporary.path().join(".agents/skills/user-setup/SKILL.md");
        fs::write(&changed, b"racing custom bytes\n").unwrap();
        assert!(apply_planned_user_projection(&root, &preview).is_err());
        assert_eq!(fs::read(changed).unwrap(), b"racing custom bytes\n");
        assert!(temporary
            .path()
            .join(".agents/skills/user-setup/references/workflow.md")
            .is_file());
    }

    #[test]
    fn codex_cleanup_does_not_trust_a_self_consistent_forged_original() {
        let temporary = crate::test_tempdir();
        let (config, skills, answers) = seed_codex_delivery_fixture(temporary.path());
        let path = ".agents/skills/user-setup/SKILL.md";
        let custom = b"User-created Skill content\n";
        fs::write(temporary.path().join(path), custom).unwrap();
        let manifest_path = temporary.path().join(USER_PROJECTION_MANIFEST_RELATIVE);
        let mut manifest: UserProjectionManifest =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest
            .entries
            .iter_mut()
            .find(|entry| entry.path == path)
            .unwrap()
            .digest = sha256_digest(custom);
        let original = manifest
            .base_entries
            .iter_mut()
            .find(|entry| entry.path == path)
            .unwrap();
        original.content = String::from_utf8(custom.to_vec()).unwrap();
        original.digest = sha256_digest(custom);
        write_projection_manifest(temporary.path(), &manifest);
        let root = super::super::user_install::open_user_root_for_setup(temporary.path()).unwrap();
        let result = apply_user_projection(&root, &config, &skills, &answers).unwrap();
        assert_eq!(fs::read(temporary.path().join(path)).unwrap(), custom);
        assert!(result
            .reports
            .iter()
            .any(|report| report.reason.as_deref() == Some("unverified-original")));
        let upgraded: UserProjectionManifest =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        assert!(!upgraded
            .entries
            .iter()
            .any(|entry| entry.path.starts_with(".agents/skills/user-setup/")));
        assert_eq!(
            apply_user_projection(&root, &config, &skills, &answers)
                .unwrap()
                .changed_paths
                .len(),
            0
        );
    }

    #[test]
    fn user_projection_manifest_refuses_a_foreign_home_path() {
        let manifest = schema_two_manifest(Path::new("notes.md"), b"foreign notes\n");
        assert!(parse_projection_manifest(&serde_json::to_vec(&manifest).unwrap()).is_err());
    }
}
