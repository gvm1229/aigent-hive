pub(crate) mod backup;
pub(crate) mod deactivation;
mod host_state;
pub(crate) use host_state::file_locked_or_busy;
mod claim_recovery;
mod index_removal;
pub(crate) mod knowledge_files;
mod monitor_claim_retirement;
pub(crate) mod pending_host;
mod plugin_shape;
pub(crate) mod record_recovery;
pub(crate) mod setup_lock;
mod uninstall;
pub(crate) mod user_edits;
pub(crate) mod verdict;
use super::{emit_action_result, ActionResult, Evidence};
use crate::usage::{CommandOutput, CommandRunner, QualifiedExecutable, SystemCommandRunner};
use cap_fs_ext::{DirExt, OpenOptionsFollowExt};
use cap_primitives::fs::FollowSymlinks;
#[cfg(unix)]
use cap_primitives::fs::PermissionsExt as CapPermissionsExt;
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use claim_recovery::step;
use hive_core::file_ops::publish_exclusive;
use hive_core::held_lock::{open_lock_file, HeldLock};
use hive_core::host_requirements::{ceiling, install_range, minimum, Host, HostFeature, Surface};
use hive_core::sha256_digest;
use hive_projection::{
    compile_user_projection_localized, DescriptorLanguage, Host as ProjectionHost,
};
use host_state::{
    codex_compensation_command, compensate_host_mutations, dangling_claude_marketplace_path,
    expected_antigravity_plugin_state, expected_claude_marketplace_path,
    expected_codex_marketplace_root, expected_codex_plugin_source_path,
    is_recoverable_dangling_codex_marketplace, known_antigravity_plugin_state, normalize_host_path,
    probe_antigravity_state, probe_antigravity_state_if_required, probe_claude_state,
    probe_claude_state_if_required, probe_codex_state, probe_codex_state_if_required,
    realign_claude_plugin_version, remove_dangling_claude_marketplace,
    resolve_pending_host_transition, restore_missing_codex_marketplace_manifest,
    sanitized_command_diagnostic, validate_antigravity_activation, validate_antigravity_prestate,
    validate_claude_activation, validate_claude_prestate, validate_codex_activation,
    validate_codex_prestate, validate_installed_host,
};
#[cfg(test)]
use host_state::{
    parse_antigravity_plugin_state, parse_claude_marketplace_state, parse_claude_plugin_state,
    parse_codex_marketplace_state, parse_codex_plugin_state,
};
pub(crate) use monitor_claim_retirement::{
    retire_monitor_config_claim, retire_monitor_state_claim,
};
pub(crate) use plugin_shape::ADDED as ADDED_FILES_FOLDER;
use serde::{Deserialize, Serialize};
use serde_json::json;
pub(crate) use setup_lock::lock as lock_user_setup;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
#[cfg(test)]
use std::fs;
#[cfg(test)]
use std::io::Write;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
pub(crate) use uninstall::QUARANTINED as REMOVAL_FOLDER;

include!(concat!(env!("OUT_DIR"), "/historical_user_plugins.rs"));

const USER_MARKER_START: &[u8] = b"<!-- AIGENT-HIVE:USER:START -->";
const USER_MARKER_END: &[u8] = b"<!-- AIGENT-HIVE:USER:END -->";
const MAX_USER_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DERIVED_INDEX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ANTIGRAVITY_STAGE_FILES: usize = 4_096;
const MAX_ANTIGRAVITY_STAGE_DIRECTORIES: usize = 4_096;
const MAX_ANTIGRAVITY_STAGE_DEPTH: usize = 64;
const MAX_ANTIGRAVITY_STAGE_BYTES: u64 = 64 * 1024 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_mins(2);
const COMMAND_OUTPUT_LIMIT: usize = 1024 * 1024;
const ROOT_INDEX_RELATIVE: &str = ".hive/index/hive.sqlite3";
const ANTIGRAVITY_SOURCE_RELATIVE: &str = ".hive/marketplaces/antigravity/plugins/aigent-hive";
const ANTIGRAVITY_STAGE_RELATIVE: &str = ".gemini/config/plugins/aigent-hive";
const LEGACY_ANTIGRAVITY_070_SOURCE_DIGEST: &str =
    "sha256:0f39dbdccd2a50e49ea3a123a9ca2cd99823485b8c8e5eada8becf8495b7238c";
const LEGACY_ANTIGRAVITY_070_MANIFEST_DIGEST: &str =
    "sha256:2eeb1a2cb0d4f2c616443e1b5844b1e10551457f78f1cb96ff76afb223495e86";
const USER_070_CODEX_PLUGIN_DIGEST: &str =
    "sha256:4ecb63663a94ffd939aacb9e5179660c46cb72ee9ee379d7bea04279eae35e9e";
const USER_070_CLAUDE_PLUGIN_DIGEST: &str =
    "sha256:5590976481b90ab7c11c4109f2abca3282f641d9e86aa4155ce40ad140c38242";
const USER_070_CLAUDE_CAPTURE_DIGEST: &str =
    "sha256:d347a2eff52a7908b16d048e50f69abc0696699ad7b02b0d4a1bedb425a5c93b";
const USER_070_CODEX_MARKETPLACE_DIGEST: &str =
    "sha256:5fc994474640b82960f5c015c6fdcb50a01df010441b065c991a114e96f84620";
const USER_070_CLAUDE_MARKETPLACE_DIGEST: &str =
    "sha256:52681102bb7c8c9c0bb2ce332602e8b4cb418ebfbe0fe1fd0d0cc34ee3aa5af9";
/// Frozen bytes of published releases. Never derive these from the live template: editing the
/// template would then break update authentication for every one of these installations.
const PUBLISHED_CLAUDE_MARKETPLACE_DIGESTS: &[(&str, &str)] = &[
    (
        "0.9.0",
        "sha256:53508be2f4767a9fa0a3a17b72ea6041b870fd2f38cb2b72d035740c694c2a41",
    ),
    (
        "0.9.1",
        "sha256:dd8f552872a487874f7a258dbc818e0309af38596203399be0786b7a0291293c",
    ),
    (
        "0.9.2",
        "sha256:9524bb252d7caeefee7baeddded17c6197adbdb4f616a867eb5f8b38c5b79e96",
    ),
    (
        "0.9.3",
        "sha256:4af00981ea7edb6fc66fc06e4406bd9690ff32fe25c435c421f673538cdb7b41",
    ),
    (
        "0.9.4",
        "sha256:5b7f51c086fc3d4d12a1d60a2395cced77ee0c0c62200e7815001b5c3fed8224",
    ),
    (
        "0.9.5",
        "sha256:1b7eb42b7aed13d65e8752127625d697357116056e9e4940e2f4e3fecb9b59b2",
    ),
    (
        "0.10.0",
        "sha256:9db3c537000259c821bcbf3956b3ae8d9fdc97694275b8f34ab98cec4d126253",
    ),
    (
        "0.10.1",
        "sha256:feaf85aa7c0ab7724a6b0f45d16315f93548438dc5d727e1773c723a8f90734b",
    ),
    (
        "0.10.2",
        "sha256:03b3362da9113f7ae5d870de6c20d69e4039e3acb5ef56ff0dbff41ca971eb1e",
    ),
    (
        "0.10.3",
        "sha256:ee609ca48cc13d612af67890ebbac7ac984d080e2bf8e5278e858e5ad7055956",
    ),
    (
        "0.11.0",
        "sha256:e9612681b9b93d3897c8941ddd40e0fbba9760abf749b39c200e9510a34f91b9",
    ),
    (
        "0.11.1",
        "sha256:9bfe6e3888bece43c291b075d0a6ca18ef0b6fa13846aaf6ba4fcdc763b8e650",
    ),
    (
        "0.12.0",
        "sha256:c6020657289dfa9d9258d13f632c3c7b591225cc209bcce542c210d782a4cf8e",
    ),
    (
        "0.13.0",
        "sha256:56dcd70995dcef4b44bbb01d2cd48d2c4f2a8cb3774d481ac90963dbab539d55",
    ),
    (
        "0.13.1",
        "sha256:0773c1e777ccfa14273ce93d4d4e80ed5a7b98557bb08c61f55f42c5e0abba6c",
    ),
    (
        "0.14.0",
        "sha256:2f5ae72deffdcb0e59e643a1b265f12c4fe19cbbbcc12413d0fd1982979015dc",
    ),
    (
        "0.14.1",
        "sha256:6e2065f220ec47514bc7bc7a12ce7f394a4d978c107f96a71e18053614c13f6f",
    ),
    (
        "0.14.2",
        "sha256:4f6ac07f12b77631c310d5af4b3ff8d43f3c1df6578b6f8465a4148814293918",
    ),
    (
        "0.15.0",
        "sha256:9d039c1a88f693436c143a31435619c12722812bbe4c1c8e8e789f434dbdccbf",
    ),
    (
        "0.15.1",
        "sha256:d6cf535e085c3b4e0054f67bc848fa6b4772358747c4625efe755edf62a7a553",
    ),
    (
        "0.15.2",
        "sha256:d8ade24e87c05f8d527e75098a9e4ed3ffe3fc8ba328aaf0c2ba19308ca2d1ea",
    ),
    (
        "0.15.3",
        "sha256:1d6d0940307f9d379a25a12d1ff8f7e94e8e10563044cc0b0dadd471552b7d69",
    ),
    (
        "0.16.0",
        "sha256:75e98af52458a52eb2868ad1e2cdc9cde4663ae3f2613e466e13c2a50976b82c",
    ),
    (
        "0.16.1",
        "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
    ),
];
const PRE_SCOPE_ROUTING_SETUP_HIVE_DIGEST: &str =
    "sha256:891b6af921dfdbe390df51a6ee69874bc16ca29adc5b483b18b7cb4d5bb66a57";
const PRE_SCOPE_ROUTING_SETUP_HARNESS_DIGEST: &str =
    "sha256:8e0d1e2bc964eefbfedc24b462d657552250fb976c18f534c6601328c0b7451c";
const TEST3_SETUP_HIVE_DIGEST: &str =
    "sha256:5a729db9b80c9e3c008ecc5b24d927219015ba44dd72a60564afba4476c07bb4";
const USER_070_CODEX_ONBOARDING_SOURCE_DIGEST: &str =
    "sha256:b9e0364aedca5b56a7a8a189570c054ceeb00c5ec4f58361901ce513a85fa371";
const USER_070_CODEX_ONBOARDING_GUIDANCE_DIGEST: &str =
    "sha256:b36972eeb3905d23421fb6d604b48369300c93be9a63cdeb19bf347b2628f430";
const USER_070_CODEX_ONBOARDING_RAW_README_DIGEST: &str =
    "sha256:eb57ad2af4196916dd0bb9e899723fe822b618b08e920f74b8f3f1110cd2eb82";
const USER_070_CODEX_ONBOARDING_SCHEMA_DIGEST: &str =
    "sha256:411b45789a64cef406b4fe0de87e85f8fb03649bcce62a0f647774c3ffebf396";
const USER_070_CODEX_ONBOARDING_WIKI_INDEX_DIGEST: &str =
    "sha256:4982a7080053b989bf26ef87076c818b89c7b9b65591ae30af1e51296b9489b6";
const USER_070_CODEX_ONBOARDING_WIKI_LOG_DIGEST: &str =
    "sha256:73f63a7979e80ef74aa5181f214e22ca173b56300b1b5af5b2cd2eb716a27031";
const USER_070_CODEX_ONBOARDING_SUPPRESSION_DIGEST: &str =
    "sha256:4511250f4407bf8e3d4c66deaea468602e8faf5734b4f9b5a57d93bf54ab68cc";
const USER_070_CODEX_ONBOARDING_AUTO_SETUP_DIGEST: &str =
    "sha256:3336c86d6cf338e84f2440c4434d06b7d517714a07a0ac9c0c5163f695148b7e";
const USER_070_CODEX_ONBOARDING_KNOWLEDGE_CAPTURE_DIGEST: &str =
    "sha256:dd05e3e1065cf1fbf0ca04f0ef6f9acfcfdcdf91fd8362071665ac28542a4f1b";
const USER_070_CODEX_ONBOARDING_KNOWLEDGE_MAINTENANCE_DIGEST: &str =
    "sha256:de7484f35d262c2c44d52a60f2c6d698f1ccb5d278f10930f412a4b1ad8be90e";
const USER_070_CODEX_ONBOARDING_KNOWLEDGE_QUERY_DIGEST: &str =
    "sha256:3e0354c7b90bf5cc06ce4bce55d604d007ebd4f4fe03581d48e0cdefbf206b60";
const USER_070_CODEX_ONBOARDING_SETUP_HARNESS_DIGEST: &str =
    "sha256:2cd7d8f9318a8acd96a709dd98e9cb8c0d9ff15fb02383097959d45463645a61";
const USER_070_CODEX_ONBOARDING_SETUP_HIVE_DIGEST: &str =
    "sha256:4ee3a621dd2149a3fde6aa1df8c36cef3ab249404ac4d00934197596340e39e6";
const LEGACY_ANTIGRAVITY_070_SKILLS: &[(&str, &str)] = &[
    (
        "hive-judge-package",
        "sha256:a87f46c6a21f94944fc465d85b74bf5e8aef308bfbc1b7a08df56e6078f3890c",
    ),
    (
        "hive-knowledge-capture",
        "sha256:bff118dd34504091478c636470c4ae113e6eef0ef488eac406c1f2dd79970d91",
    ),
    (
        "hive-knowledge-maintenance",
        "sha256:eb196fd8c66722928ba4f691543e199e09947241face5a51eb6b329c391fdd3f",
    ),
    (
        "hive-knowledge-promote",
        "sha256:3239382ad2461e31b99a89d32ee69b6bb6fd26faf1a91e50f52aaa9ed21b5159",
    ),
    (
        "hive-knowledge-query",
        "sha256:57544a98a992cab44cf81b5a2badf1efd6bba68f6a1785e678b44bf099a4353e",
    ),
    (
        "hive-migrate",
        "sha256:a48df71fcc1d5eb901487f86e807f6acdebf62e0250a564d99fa734f9512ea32",
    ),
    (
        "hive-project-upgrade",
        "sha256:c673f3fca88085c25d044944bd17e692eafa0105d0eaf31ac53f14737a15ace4",
    ),
    (
        "hive-prompt-refine",
        "sha256:167fe625b59f020f200f167ac380875b77e79aac111dfa03163f94718834eb42",
    ),
    (
        "hive-role-handoff",
        "sha256:d59b0866ed27c85bd16f8a8cb9fb8a278df0d4cd5f9ca9262b676f4b513b2eaa",
    ),
    (
        "hive-run-checkpoint",
        "sha256:e44b6b4456bc02996c44cdab64c25fd4335f360509685f592248e2c342401383",
    ),
    (
        "hive-run-resume",
        "sha256:fbec4961baef77e9e33a73f2f6caa47d46f093133fe142005067dde8143389b7",
    ),
    (
        "hive-simple-question",
        "sha256:716be2df49d27e0cbaf28bbd428b01b0a716e1baf6ebca7fab2fd26e91b3fa9a",
    ),
    (
        "hive-update",
        "sha256:e390663900b8e362ca64d066c35ac7c63ce8a6c88398c35210825e8056d212df",
    ),
    (
        "hive-usage-guard",
        "sha256:7e18146d1bb6becce19c1bed6d86d6ece488cffc7793d3bfb4a591d5a3ce7a3c",
    ),
    (
        "setup-harness",
        "sha256:11316ba100022cbf18713712eaf6d50325ea489dc410a6a4c1a9b8fa2e1a7f0e",
    ),
];
const CODEX_PLUGIN_MANIFEST: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/.codex-plugin/plugin.json");
const CODEX_PLUGIN_LOGO: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/assets/hive-logo-plugin.png");
const CLAUDE_PLUGIN_MANIFEST: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/.claude-plugin/plugin.json");
const ANTIGRAVITY_PLUGIN_MANIFEST: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/plugin.json");
const ANTIGRAVITY_PLUGIN_HOOKS: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/hooks.json");
const ANTIGRAVITY_USAGE_CAPTURE: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/bin/hive-antigravity-usage-capture");
const CLAUDE_USAGE_CAPTURE: &[u8] =
    include_bytes!("../../../harness/plugins/aigent-hive/bin/hive-claude-usage-capture");
/// Claude mod: draws sub-function notices as a themed box in the desktop app (OV170-069) and hands
/// the plan usage Claude Code measures to the local `hive` command (OV170-245).
const CLAUDE_MOD: [(&str, &[u8]); 4] = [
    (
        "hooks/hooks.json",
        include_bytes!("../../../harness/plugins/aigent-hive/hooks/hooks.json"),
    ),
    (
        "hooks/notices.tsx",
        include_bytes!("../../../harness/plugins/aigent-hive/hooks/notices.tsx"),
    ),
    (
        "hooks/register.ts",
        include_bytes!("../../../harness/plugins/aigent-hive/hooks/register.ts"),
    ),
    (
        "hooks/usage.ts",
        include_bytes!("../../../harness/plugins/aigent-hive/hooks/usage.ts"),
    ),
];
const USER_080_CODEX_PLUGIN_MANIFEST: &[u8] = include_bytes!(
    "../../../harness/user-bases/0.8.0/plugins/aigent-hive/.codex-plugin/plugin.json"
);
const USER_080_CLAUDE_PLUGIN_MANIFEST: &[u8] = include_bytes!(
    "../../../harness/user-bases/0.8.0/plugins/aigent-hive/.claude-plugin/plugin.json"
);
const USER_080_ANTIGRAVITY_PLUGIN_MANIFEST: &[u8] =
    include_bytes!("../../../harness/user-bases/0.8.0/plugins/aigent-hive/plugin.json");
const USER_080_CLAUDE_USAGE_CAPTURE: &[u8] = include_bytes!(
    "../../../harness/user-bases/0.8.0/plugins/aigent-hive/bin/hive-claude-usage-capture"
);
const USER_080_CODEX_MARKETPLACE: &[u8] =
    include_bytes!("../../../harness/user-bases/0.8.0/adapters/codex-marketplace.json");
const USER_080_CLAUDE_MARKETPLACE: &[u8] =
    include_bytes!("../../../harness/user-bases/0.8.0/adapters/claude-marketplace.json");

macro_rules! frozen_user_skill_0_8 {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!(
                "../../../harness/user-bases/0.8.0/plugins/aigent-hive/skills/",
                $name,
                "/SKILL.md"
            ))
            .as_slice(),
            include_bytes!(concat!(
                "../../../harness/user-bases/0.8.0/plugins/aigent-hive/skills/",
                $name,
                "/agents/openai.yaml"
            ))
            .as_slice(),
        )
    };
}

const USER_080_SKILLS: [(&str, &[u8], &[u8]); 17] = [
    frozen_user_skill_0_8!("auto-setup-harness"),
    frozen_user_skill_0_8!("hive-judge-package"),
    frozen_user_skill_0_8!("hive-knowledge-capture"),
    frozen_user_skill_0_8!("hive-knowledge-maintenance"),
    frozen_user_skill_0_8!("hive-knowledge-promote"),
    frozen_user_skill_0_8!("hive-knowledge-query"),
    frozen_user_skill_0_8!("hive-migrate"),
    frozen_user_skill_0_8!("hive-project-upgrade"),
    frozen_user_skill_0_8!("hive-prompt-refine"),
    frozen_user_skill_0_8!("hive-role-handoff"),
    frozen_user_skill_0_8!("hive-run-checkpoint"),
    frozen_user_skill_0_8!("hive-run-resume"),
    frozen_user_skill_0_8!("hive-simple-question"),
    frozen_user_skill_0_8!("hive-update"),
    frozen_user_skill_0_8!("hive-usage-guard"),
    frozen_user_skill_0_8!("setup-harness"),
    frozen_user_skill_0_8!("setup-hive"),
];
const ROOT_RAW_README: &[u8] =
    include_bytes!("../../../harness/template/.hive/knowledge/Raw/README.md");
const ROOT_SCHEMA: &[u8] =
    include_bytes!("../../../harness/template/.hive/knowledge/Schema/schema.md");
const ROOT_WIKI_INDEX: &[u8] =
    include_bytes!("../../../harness/template/.hive/knowledge/Wiki/index.md");
const ROOT_WIKI_LOG: &[u8] =
    include_bytes!("../../../harness/template/.hive/knowledge/Wiki/log.md");
const ROOT_SUPPRESSION: &[u8] =
    include_bytes!("../../../harness/template/.hive/knowledge/suppression.yml");
const ROOT_DISCORD_USAGE_GUIDE: &[u8] =
    include_bytes!("../../../harness/template/.hive/guides/discord-usage-notifications.html");
/// Digests of every published edition of the Discord guide, oldest first; the last one is the
/// current page (OV170-308). An update replaces a guide only when its bytes are one of these, so
/// a guide the user edited stays. Append the new digest when the page changes; never remove one.
const PUBLISHED_DISCORD_USAGE_GUIDE_DIGESTS: &[&str] = &[
    // 0.9.0-test.7 to 0.17.0-test.4, 0.16.1 included.
    "sha256:31084e4708f5e6fd47f9148ce0333fd137b1b66a37bfaa665996b4a8f84b51e5",
    // 0.17.0-test.5
    "sha256:8c84a130e3d1e480ba2e0b151439cf3795f08580b9d4880a0bc836fcddc543c0",
    // 0.17.0-test.10
    "sha256:bb1b1b3e1f56b41ab95ec72b845b19207c789cd148dd5c7f75a681bf23e8b0b3",
    // 0.17.0-test.11
    "sha256:b7fc4cc7198720dafa4ff66a1a66301d76bc891b24e20cc72c3350eae97496ce",
    // 0.17.0-test.19
    "sha256:17ccb1f2f09d0e622102ff63d976058488788d5c337f8356848ba4698222c30a",
    // 0.17.0-test.21
    "sha256:2638edc790fbe53f39e8a68779599e1ee021d9664153539aba2691a8c346f25c",
    // 0.17.0-test.29
    "sha256:3c896ba5e4b273ac4bc924dd6bb93bcf081f302149c298cf39147536bb8cbdf0",
    // 0.17.0-test.39
    "sha256:c2b3de2cabc55103ac9bd29e2cc28ed9ba1afac5f07f093f5d4efcdb575ef3c9",
    // 0.17.0-test.40
    "sha256:8400380f1fd09b435caadb9ba9be1ee2cc06fab2eb639559ea175341205cff03",
];
const USER_070_SETUP_REVIEW: &[u8] = b"schema_version: 1\nsource_version: 0.7.0\nsetup_required: true\nwiki_markdown_preserved: true\nlegacy_skill_projection: all-built-ins\n";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum UserHost {
    Codex,
    Claude,
    Antigravity,
}

impl UserHost {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }

    const fn projection_host(self) -> ProjectionHost {
        match self {
            Self::Codex => ProjectionHost::Codex,
            Self::Claude => ProjectionHost::Claude,
            Self::Antigravity => ProjectionHost::Antigravity,
        }
    }

    const fn version_range(self) -> &'static str {
        match self {
            Self::Codex => install_range(Host::Codex),
            Self::Claude => install_range(Host::Claude),
            Self::Antigravity => install_range(Host::Antigravity),
        }
    }

    /// The range products before 0.15.2 recorded in user ownership manifests; historical
    /// manifests stay authentic under it.
    const fn pre_0_15_2_version_range(self) -> &'static str {
        match self {
            Self::Antigravity => ">=1.1.7 <1.2.0",
            Self::Codex | Self::Claude => self.version_range(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UserMode {
    DryRun,
    Apply,
    Validate,
    Recover,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UserOperation {
    Install,
    Update,
}

struct UserArguments {
    host: UserHost,
    mode: UserMode,
    user_root: PathBuf,
    root_cap: Dir,
    setup_override: Option<(crate::user_setup::UserSetupConfig, Vec<String>)>,
}

#[derive(Debug)]
struct UserCommandArguments {
    hosts: Vec<UserHost>,
    mode: UserMode,
    user_root: PathBuf,
}

#[derive(Debug)]
pub(crate) enum InstallError {
    Input(String),
    Conflict(String),
    Unsupported(String),
    Verification(String),
    Internal(String),
}

impl InstallError {
    const fn status(&self) -> &'static str {
        match self {
            Self::Input(_) | Self::Internal(_) => "error",
            Self::Conflict(_) => "conflict",
            Self::Unsupported(_) => "unsupported",
            Self::Verification(_) => "verification-failed",
        }
    }

    const fn exit_code(&self) -> u8 {
        match self {
            Self::Input(_) => 2,
            Self::Conflict(_) => 3,
            Self::Unsupported(_) => 4,
            Self::Verification(_) => 5,
            Self::Internal(_) => 10,
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Input(message)
            | Self::Conflict(message)
            | Self::Unsupported(message)
            | Self::Verification(message)
            | Self::Internal(message) => message,
        }
    }

    fn with_suffix(self, suffix: &str) -> Self {
        match self {
            Self::Input(message) => Self::Input(message + suffix),
            Self::Conflict(message) => Self::Conflict(message + suffix),
            Self::Unsupported(message) => Self::Unsupported(message + suffix),
            Self::Verification(message) => Self::Verification(message + suffix),
            Self::Internal(message) => Self::Internal(message + suffix),
        }
    }
}

#[derive(Clone)]
struct PlannedFile {
    bytes: Vec<u8>,
    executable: bool,
    ownership: &'static str,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct RegularTree {
    directories: BTreeSet<PathBuf>,
    files: BTreeMap<PathBuf, Vec<u8>>,
}

struct UserPlan {
    user_edits: Vec<user_edits::Observed>,
    deferred_projection: crate::user_setup::AppliedProjection,
    files: BTreeMap<PathBuf, PlannedFile>,
    retired_files: BTreeMap<PathBuf, RetiredFile>,
    changed_paths: Vec<String>,
    plan_digest: String,
    manifest_relative: PathBuf,
    marketplace_root: Option<PathBuf>,
    expected_before: BTreeMap<PathBuf, Option<Vec<u8>>>,
    expected_permissions: BTreeMap<PathBuf, Option<FilePermissions>>,
    qualified_host_version: Option<String>,
    prior_antigravity_activation_source: bool,
    expected_antigravity_stage: Option<RegularTree>,
    /// Set when this plan adopts an earlier record that no release table authenticates.
    adoption: Option<AdoptionSummary>,
    /// Product version of the install record this plan replaces, if any (OV170-052).
    prior_product_version: Option<String>,
}

/// What an adoption took over from an earlier install record (OV170-026).
#[derive(Clone, Debug)]
struct AdoptionSummary {
    prior_version: String,
    adopted: usize,
    left_in_place: Vec<String>,
}

/// Prefix of every refusal of the adoption check; the caller then keeps the earlier
/// preserving reinstall path.
const NOT_ADOPTABLE: &str = "earlier Hive installation cannot be adopted";

#[derive(Clone)]
struct RetiredFile {
    bytes: Vec<u8>,
    #[cfg(unix)]
    permissions: FilePermissions,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserOwnershipManifest {
    schema_version: u32,
    product_version: String,
    host: UserHost,
    host_version_range: String,
    source_release_digest: String,
    plan_digest: String,
    last_backup: Option<String>,
    guidance_path: String,
    entries: Vec<UserOwnershipEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserOwnershipEntry {
    path: String,
    digest: String,
    executable: bool,
    #[serde(default)]
    unix_mode: Option<u32>,
    ownership: String,
}

#[derive(Clone)]
struct AuthenticatedUserInventory {
    product_version: String,
    host: UserHost,
    host_version_range: String,
    source_release_digest: String,
    guidance_path: String,
    entries: Vec<UserOwnershipEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserBackupManifest {
    schema_version: u32,
    host: UserHost,
    plan_digest: String,
    #[serde(default)]
    host_mutations: Vec<HostMutation>,
    #[serde(default)]
    index_existed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    index_removal: Option<index_removal::RemovalBackup>,
    #[serde(default)]
    codex_state_before: Option<CodexHostState>,
    #[serde(default)]
    claude_state_before: Option<ClaudeHostState>,
    #[serde(default)]
    antigravity_state_before: Option<AntigravityHostState>,
    #[serde(default)]
    host_owned_state: Option<HostStateSnapshot>,
    #[serde(default)]
    pending_host_transition: Option<PendingHostTransition>,
    #[serde(default)]
    codex_plugin_was_latent_before_marketplace_add: bool,
    entries: Vec<UserBackupEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserBackupEntry {
    path: String,
    existed: bool,
    digest: Option<String>,
    #[serde(default)]
    installed_digest: Option<String>,
    #[serde(default)]
    installed_executable: Option<bool>,
    #[serde(default)]
    installed_unix_mode: Option<u32>,
    #[serde(default)]
    executable: bool,
    #[serde(default)]
    unix_mode: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct FilePermissions {
    executable: bool,
    unix_mode: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum HostMutation {
    CodexMarketplaceAdded,
    CodexPluginAdded,
    CodexPluginRefreshed,
    ClaudeMarketplaceAdded,
    ClaudePluginInstalled,
    ClaudeMarketplaceRefreshed,
    ClaudePluginRefreshed,
    AntigravityPluginInstalled,
    AntigravityPluginRefreshed,
}

type ActivationCommand<'a> = (Vec<&'a str>, Option<HostMutation>);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "host", content = "state", rename_all = "lowercase")]
enum HostStateSnapshot {
    Codex(CodexHostState),
    Claude(ClaudeHostState),
    Antigravity(AntigravityHostState),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum HostTransitionPhase {
    Forward,
    Compensation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct PendingHostTransition {
    mutation: HostMutation,
    phase: HostTransitionPhase,
    before: HostStateSnapshot,
    after: HostStateSnapshot,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct CodexHostState {
    marketplace: Option<CodexMarketplaceState>,
    plugin: Option<CodexPluginState>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct CodexMarketplaceState {
    root: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct CodexPluginState {
    version: String,
    enabled: bool,
    source_path: String,
    marketplace_source: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ClaudeHostState {
    marketplace: Option<ClaudeMarketplaceState>,
    plugin: Option<ClaudePluginState>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ClaudeMarketplaceState {
    source: String,
    path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ClaudePluginState {
    version: String,
    enabled: bool,
    scope: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct AntigravityHostState {
    plugin: Option<AntigravityPluginState>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AntigravityPluginState {
    source: String,
    components: Vec<String>,
    /// Antigravity 1.5 lets the user turn a plugin off; an update keeps that choice.
    /// Older manifests and the 2.0 `imports` list carry no flag and mean enabled.
    #[serde(
        default = "antigravity_plugin_enabled_default",
        skip_serializing_if = "is_true"
    )]
    enabled: bool,
    /// Whether the answer itself said so. The `imports` list of an older `agy` has no flag, so
    /// `enabled` is then only assumed (OV170-389).
    #[serde(skip)]
    switch_reported: bool,
}

fn antigravity_plugin_enabled_default() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_true(value: &bool) -> bool {
    *value
}

/// Whether a registered host plugin hands its Skills out (OV170-389).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PluginSwitch {
    On,
    /// The user turned it off: registered, but it delivers nothing.
    Off,
    /// The host does not say. The plugin counts as delivering, as before, but no copy is removed.
    Unreported,
}

/// Names a [`PluginSwitch`] other than `On` in the data of a check.
const PLUGIN_SWITCH: &str = "plugin_switch";
const PLUGIN_SWITCH_OFF: &str = "off";
const PLUGIN_SWITCH_UNREPORTED: &str = "unreported";

/// Codex and Claude refuse a plugin that is turned off while their state is checked. The
/// Antigravity check accepts it, because an update keeps that choice; whoever needs a plugin that
/// works asks here (OV170-389).
fn ensure_plugin_is_on(checked: &ActionResult) -> Result<(), InstallError> {
    let switch = checked.data.as_ref().map(|data| &data[PLUGIN_SWITCH]);
    if switch.is_some_and(|switch| switch == PLUGIN_SWITCH_OFF) {
        return Err(InstallError::Verification(
            "Antigravity aigent-hive plugin is turned off; run `agy plugin enable aigent-hive` to use it"
                .to_owned(),
        ));
    }
    Ok(())
}

impl AntigravityPluginState {
    /// Components as a set: Antigravity does not promise an order.
    fn component_set(&self) -> std::collections::BTreeSet<&str> {
        self.components.iter().map(String::as_str).collect()
    }

    /// Same source and components, whatever the enabled flag.
    fn same_shape(&self, other: &Self) -> bool {
        self.source == other.source && self.component_set() == other.component_set()
    }
}

impl PartialEq for AntigravityPluginState {
    fn eq(&self, other: &Self) -> bool {
        self.same_shape(other) && self.enabled == other.enabled
    }
}

impl Eq for AntigravityPluginState {}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HostCompensationSurface {
    CodexStructuredJson,
    ClaudeStructuredJson,
    AntigravityStructuredOutput,
}

#[cfg(test)]
fn compensation_surface(mutation: HostMutation) -> HostCompensationSurface {
    match mutation {
        HostMutation::CodexMarketplaceAdded
        | HostMutation::CodexPluginAdded
        | HostMutation::CodexPluginRefreshed => HostCompensationSurface::CodexStructuredJson,
        HostMutation::ClaudeMarketplaceAdded
        | HostMutation::ClaudePluginInstalled
        | HostMutation::ClaudeMarketplaceRefreshed
        | HostMutation::ClaudePluginRefreshed => HostCompensationSurface::ClaudeStructuredJson,
        HostMutation::AntigravityPluginInstalled | HostMutation::AntigravityPluginRefreshed => {
            HostCompensationSurface::AntigravityStructuredOutput
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserTransactionJournal {
    schema_version: u32,
    host: UserHost,
    plan_digest: String,
    backup: String,
}

struct UserTransaction {
    backup_relative: PathBuf,
    journal_relative: PathBuf,
    backup: UserBackupManifest,
}

type PlannedSnapshot = (PathBuf, Option<Vec<u8>>, FilePermissions);

pub(crate) fn run_install(arguments: &[String]) -> ExitCode {
    run(UserOperation::Install, arguments)
}

pub(crate) fn run_update(arguments: &[String]) -> ExitCode {
    run(UserOperation::Update, arguments)
}

/// U7: whether a historical handoff's `install|update --scope user ...` arguments still parse.
#[cfg(test)]
pub(crate) fn accepts_handoff(arguments: &[String]) -> Result<(), String> {
    parse(arguments)
        .map(|_| ())
        .map_err(|error| error.message().to_owned())
}

pub(crate) const USER_UNINSTALL_USAGE: &str = "\
Remove the user-scope Aigent Hive installation while preserving saved preferences and knowledge.

USAGE:
    hive uninstall [--user-root <absolute-dir>] [--dry-run | --confirm] [--output json]
    hive uninstall --user-root <absolute-dir> --resume <operation-id> [--output json]

RESULT:
    Preview removal and preservation before confirmation. JSON and redirected input do not grant consent.
    Preserve saved preferences, knowledge, lifecycle history, and project source files.
";

struct UserUninstallArguments {
    user_root: PathBuf,
    root_cap: Dir,
}

pub(crate) fn run_uninstall(arguments: &[String]) -> ExitCode {
    if arguments.len() == 1 && arguments[0] == "--help" {
        out!("{USER_UNINSTALL_USAGE}");
        return ExitCode::SUCCESS;
    }
    uninstall::run(arguments)
}

pub(crate) use uninstall::{
    remaining_lines as removal_leftovers, unfinished_notice as unfinished_removal_notice,
};

pub(crate) fn run_uninstall_completion(arguments: &[String]) -> ExitCode {
    uninstall::complete_helper(arguments)
}

fn parse_uninstall(arguments: &[String]) -> Result<UserUninstallArguments, InstallError> {
    let mut user_root = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--output" => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| InstallError::Input("missing value for --output".to_owned()))?;
                if value != "json" {
                    return Err(InstallError::Input(
                        "uninstall --output must be json".to_owned(),
                    ));
                }
                index += 2;
            }
            "--user-root" => {
                let value = arguments.get(index + 1).ok_or_else(|| {
                    InstallError::Input("missing value for --user-root".to_owned())
                })?;
                if user_root.replace(value.clone()).is_some() {
                    return Err(InstallError::Input(
                        "duplicate option: --user-root".to_owned(),
                    ));
                }
                index += 2;
            }
            option => return Err(InstallError::Input(format!("unknown option: {option}"))),
        }
    }
    let requested_user_root =
        user_root.map_or_else(resolve_user_root, |value| Ok(PathBuf::from(value)))?;
    let (user_root, root_cap) = open_canonical_user_root(&requested_user_root)?;
    Ok(UserUninstallArguments {
        user_root,
        root_cap,
    })
}

const UNINSTALL_TREES: &[&str] = &[
    ".hive/install",
    ".hive/install-transactions",
    ".hive/marketplaces",
    ".hive/plugins",
    ".hive/index",
    ".hive/runtime",
    ".hive/claims",
    ".hive/guides",
];
const UNINSTALL_FILES: &[&str] = &[
    ROOT_INDEX_RELATIVE,
    ".hive/config/user-active-skills.yml",
    ".hive/config/user-setup-progress.yml",
    ".hive/config/user-setup-review.yml",
    ".hive/config/projects.yml",
];
/// The preserving reinstall may delete only regenerable Hive trees and files. User data
/// (`projects.yml`, runtime state, backups, claims) is never removed on this path.
const REINSTALL_REMOVABLE_TREES: &[&str] = &[
    ".hive/install",
    ".hive/install-transactions",
    ".hive/marketplaces",
    ".hive/plugins",
    ".hive/index",
    ".hive/guides",
];
const REINSTALL_REMOVABLE_FILES: &[&str] = &[
    ROOT_INDEX_RELATIVE,
    ".hive/config/user-active-skills.yml",
    ".hive/config/user-setup-progress.yml",
    ".hive/config/user-setup-review.yml",
];

fn execute_uninstall(
    arguments: &UserUninstallArguments,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    refuse_enabled_usage_monitor(&arguments.root_cap)?;
    execute_uninstall_after_checks(arguments, runner)
}

/// The usage monitor's scheduled task must be disabled before Hive files are removed.
fn refuse_enabled_usage_monitor(root_cap: &Dir) -> Result<(), InstallError> {
    if let Some(bytes) = read_optional_regular(
        root_cap,
        Path::new(".hive/runtime/usage-monitor/config.json"),
        65_536,
    )? {
        let configuration: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| InstallError::Conflict("usage monitor configuration is damaged; disable its owned scheduled task before uninstall".into()))?;
        if configuration["enabled"] != false {
            return Err(InstallError::Conflict("disable the usage monitor before uninstall so its scheduled task cannot become orphaned".into()));
        }
    }
    Ok(())
}

fn execute_uninstall_after_checks(
    arguments: &UserUninstallArguments,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let mut changed_paths = Vec::new();
    let mut removed_hosts = Vec::new();
    let mut installed = Vec::new();
    for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
        let manifest_relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
        let manifest = read_installed_manifest(&arguments.root_cap, &manifest_relative, host)?;
        let host_evidence = manifest.is_some()
            || owned_path_exists(&arguments.root_cap, host_uninstall_root(host))?;
        installed.push((host, manifest_relative, manifest, host_evidence));
    }
    // Remove every host activation before deleting any Hive file, so a host that refuses
    // deactivation leaves all projections and ownership manifests in place for a re-apply.
    for (host, _, _, host_evidence) in &installed {
        if *host_evidence {
            // The host drops its own plugin copy, with every file the user added there.
            user_edits::saved::save_added(&arguments.root_cap, *host)?;
            remove_host_activation(*host, runner).map_err(|error| {
                let restore = if removed_hosts.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; Hive files were kept; restore the deactivated hosts with hive install --scope user --hosts {} --apply",
                        removed_hosts.join(",")
                    )
                };
                error.with_suffix(&restore)
            })?;
            removed_hosts.push(host.as_str());
        }
    }
    // Host settings Hive added (OV170-043) stay: this path serves the preserving reinstall,
    // and the real `hive uninstall` reverts them in its own resumable phase.
    for (_, manifest_relative, manifest, _) in installed {
        if let Some(manifest) = manifest {
            for entry in manifest.entries {
                let path = PathBuf::from(entry.path);
                if path.starts_with(".hive/knowledge") {
                    continue;
                }
                if entry.ownership == "shared-marker" {
                    remove_hive_guidance_marker(&arguments.root_cap, &path, &mut changed_paths)?;
                } else {
                    remove_owned_regular(&arguments.root_cap, &path, &mut changed_paths)?;
                }
            }
        }
        remove_owned_regular(&arguments.root_cap, &manifest_relative, &mut changed_paths)?;
    }
    for path in crate::user_setup::uninstall_projection_paths(&arguments.root_cap)
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?
    {
        remove_owned_regular(&arguments.root_cap, &path, &mut changed_paths)?;
    }
    for relative in REINSTALL_REMOVABLE_TREES {
        remove_owned_tree(&arguments.root_cap, Path::new(relative), &mut changed_paths)?;
    }
    for relative in REINSTALL_REMOVABLE_FILES {
        remove_owned_regular(&arguments.root_cap, Path::new(relative), &mut changed_paths)?;
    }
    for relative in [
        ".hive/config",
        ".hive",
        ".agents/skills",
        ".agents/directives",
        ".agents",
    ] {
        remove_owned_empty_dir(&arguments.root_cap, Path::new(relative))?;
    }
    changed_paths.sort();
    changed_paths.dedup();
    Ok(ActionResult {
        schema_version: 1,
        action: "UninstallHiveUser",
        status: "success",
        exit_code: 0,
        code: "hive.user-uninstall-complete",
        message: "user-scope Hive installation removed; saved preferences and knowledge preserved"
            .to_owned(),
        changed_paths,
        evidence: Vec::new(),
        next_action: Some(
            "run hive install --scope user --host <saved-host> --apply --output json; saved preferences are reused without setup questions".to_owned(),
        ),
        data: Some(json!({
            "removed_hosts": removed_hosts,
            "preserved": [
                ".hive/knowledge",
                ".hive/config/user-setup.yml",
                ".hive/config/user-feature-answers.yml",
                ".hive/config/user-preferences.json"
            ],
        })),
    })
}

fn host_uninstall_root(host: UserHost) -> &'static Path {
    match host {
        UserHost::Codex => Path::new(".hive/marketplaces/codex"),
        UserHost::Claude => Path::new(".hive/marketplaces/claude"),
        UserHost::Antigravity => Path::new(ANTIGRAVITY_SOURCE_RELATIVE),
    }
}

fn owned_path_exists(root: &Dir, relative: &Path) -> Result<bool, InstallError> {
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(false);
    };
    match parent.symlink_metadata(&name) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(InstallError::Conflict(format!(
            "Hive-owned uninstall path is a symlink: {}",
            relative.display()
        ))),
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_internal("inspect uninstall path", relative, error)),
    }
}

fn remove_host_activation(host: UserHost, runner: &impl CommandRunner) -> Result<(), InstallError> {
    let program = match host {
        UserHost::Codex => "codex",
        UserHost::Claude => "claude",
        UserHost::Antigravity => "agy",
    };
    let executable = runner.qualify(program).map_err(|_| {
        InstallError::Unsupported(format!(
            "{program} executable is unavailable; Hive host activation was not removed"
        ))
    })?;
    probe_supported_host_version(host, &executable, runner)?;
    let commands: &[&[&str]] = match host {
        UserHost::Codex => &[
            &["plugin", "remove", "aigent-hive@aigent-hive", "--json"],
            &["plugin", "marketplace", "remove", "aigent-hive", "--json"],
        ],
        UserHost::Claude => &[
            &[
                "plugin",
                "uninstall",
                "aigent-hive@aigent-hive",
                "--scope",
                "user",
            ],
            &["plugin", "marketplace", "remove", "aigent-hive"],
        ],
        UserHost::Antigravity => &[&["plugin", "uninstall", "aigent-hive"]],
    };
    for command in commands {
        let _ = runner.run(&executable, command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT);
    }
    let state = probe_host_snapshot(host, &executable, runner)?;
    let absent = match state {
        HostStateSnapshot::Codex(state) => state.marketplace.is_none() && state.plugin.is_none(),
        HostStateSnapshot::Claude(state) => state.marketplace.is_none() && state.plugin.is_none(),
        HostStateSnapshot::Antigravity(state) => state.plugin.is_none(),
    };
    if absent {
        Ok(())
    } else {
        Err(InstallError::Verification(format!(
            "{} still reports a Hive-owned activation after uninstall",
            host.as_str()
        )))
    }
}

fn remove_hive_guidance_marker(
    root: &Dir,
    relative: &Path,
    changed_paths: &mut Vec<String>,
) -> Result<(), InstallError> {
    let Some(existing) = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)? else {
        return Ok(());
    };
    let starts = find_all(&existing, USER_MARKER_START);
    let ends = find_all(&existing, USER_MARKER_END);
    let replacement = match (starts.as_slice(), ends.as_slice()) {
        ([], []) => return Ok(()),
        ([start], [end]) if start < end => {
            let mut end = end + USER_MARKER_END.len();
            if existing.get(end) == Some(&b'\n') {
                end += 1;
            }
            let mut bytes = Vec::with_capacity(existing.len());
            bytes.extend_from_slice(&existing[..*start]);
            bytes.extend_from_slice(&existing[end..]);
            bytes
        }
        _ => {
            return Err(InstallError::Conflict(format!(
                "Hive guidance marker is malformed: {}",
                relative.display()
            )))
        }
    };
    let permissions = file_permissions(root, relative)?;
    if replacement.is_empty() {
        remove_regular_if_exists(root, relative, Some(&existing), Some(permissions))?;
    } else {
        write_atomic(
            root,
            relative,
            &replacement,
            false,
            Some(&existing),
            Some(permissions),
        )?;
    }
    changed_paths.push(portable(relative));
    Ok(())
}

fn remove_owned_regular(
    root: &Dir,
    relative: &Path,
    changed_paths: &mut Vec<String>,
) -> Result<(), InstallError> {
    let Some(existing) = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)? else {
        prune_empty_owned_ancestors(root, std::iter::once(relative))?;
        return Ok(());
    };
    let permissions = file_permissions(root, relative)?;
    remove_regular_if_exists(root, relative, Some(&existing), Some(permissions))?;
    changed_paths.push(portable(relative));
    prune_empty_owned_ancestors(root, std::iter::once(relative))?;
    Ok(())
}

fn owned_prune_boundary(relative: &Path) -> Option<&'static Path> {
    [
        Path::new(".hive"),
        Path::new(".agents"),
        Path::new(".codex"),
        Path::new(".claude"),
        Path::new(".gemini/config"),
    ]
    .into_iter()
    .find(|boundary| relative.starts_with(boundary))
}

fn prune_empty_owned_ancestors<'a>(
    root: &Dir,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), InstallError> {
    let mut directories = BTreeSet::new();
    for path in paths {
        let Some(boundary) = owned_prune_boundary(path) else {
            continue;
        };
        let mut parent = path.parent();
        while let Some(directory) = parent.filter(|directory| *directory != boundary) {
            if !directory.starts_with(boundary) {
                break;
            }
            directories.insert(directory.to_path_buf());
            parent = directory.parent();
        }
    }
    let mut directories = directories.into_iter().collect::<Vec<_>>();
    directories.sort_by(|left, right| {
        right
            .components()
            .count()
            .cmp(&left.components().count())
            .then_with(|| right.cmp(left))
    });
    for directory in directories {
        remove_owned_empty_dir(root, &directory)?;
    }
    Ok(())
}

fn remove_owned_tree(
    root: &Dir,
    relative: &Path,
    changed_paths: &mut Vec<String>,
) -> Result<(), InstallError> {
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(());
    };
    let metadata = match parent.symlink_metadata(&name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_internal("inspect uninstall tree", relative, error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(InstallError::Conflict(format!(
            "Hive-owned uninstall path is not a no-follow directory: {}",
            relative.display()
        )));
    }
    let directory = parent.open_dir_nofollow(&name).map_err(|error| {
        InstallError::Conflict(format!(
            "cannot pin Hive-owned uninstall directory {}: {error}",
            relative.display()
        ))
    })?;
    remove_owned_dir_contents(&directory, relative, changed_paths)?;
    drop(directory);
    remove_emptied_dir(&parent, name.as_ref())
        .map_err(|error| io_internal("remove uninstall directory", relative, error))?;
    Ok(())
}

fn remove_owned_dir_contents(
    directory: &Dir,
    prefix: &Path,
    changed_paths: &mut Vec<String>,
) -> Result<(), InstallError> {
    let entries = directory.entries().map_err(|error| {
        InstallError::Internal(format!(
            "cannot enumerate Hive-owned uninstall directory: {error}"
        ))
    })?;
    for entry in entries {
        let name = entry
            .map_err(|error| {
                InstallError::Internal(format!("cannot read uninstall entry: {error}"))
            })?
            .file_name();
        let relative = prefix.join(&name);
        let metadata = directory
            .symlink_metadata(&name)
            .map_err(|error| io_internal("inspect uninstall entry", &relative, error))?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            let child = directory.open_dir_nofollow(&name).map_err(|error| {
                InstallError::Conflict(format!(
                    "cannot pin Hive-owned uninstall directory {}: {error}",
                    relative.display()
                ))
            })?;
            remove_owned_dir_contents(&child, &relative, changed_paths)?;
            drop(child);
            directory
                .remove_dir(&name)
                .map_err(|error| io_internal("remove uninstall directory", &relative, error))?;
        } else if metadata.is_file() && !metadata.file_type().is_symlink() {
            directory
                .remove_file(&name)
                .map_err(|error| io_internal("remove uninstall file", &relative, error))?;
            changed_paths.push(portable(&relative));
        } else {
            return Err(InstallError::Conflict(format!(
                "Hive-owned uninstall directory contains a non-regular entry: {}",
                relative.display()
            )));
        }
    }
    Ok(())
}

/// Removes a folder Hive just emptied. On Windows a folder cannot be removed while another process
/// lists it, and `--validate`, `--dry-run` or an antivirus may do that for a moment without the
/// setup lock, so a refused removal is tried again for a short time (OV170-336).
pub(crate) fn remove_emptied_dir(parent: &Dir, name: &OsStr) -> io::Result<()> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    let started = std::time::Instant::now();
    loop {
        match parent.remove_dir(name) {
            Err(error)
                if cfg!(windows)
                    && matches!(
                        error.raw_os_error(),
                        Some(ACCESS_DENIED | SHARING_VIOLATION)
                    )
                    && started.elapsed() < Duration::from_secs(2) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

fn remove_owned_empty_dir(root: &Dir, relative: &Path) -> Result<(), InstallError> {
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(());
    };
    let directory = match parent.open_dir_nofollow(&name) {
        Ok(directory) => directory,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_internal("open uninstall directory", relative, error)),
    };
    if directory
        .entries()
        .map_err(|error| io_internal("enumerate uninstall directory", relative, error))?
        .next()
        .is_none()
    {
        drop(directory);
        remove_emptied_dir(&parent, name.as_ref())
            .map_err(|error| io_internal("remove empty uninstall directory", relative, error))?;
    }
    Ok(())
}

/// Why one host could not be installed. It reads as its message and keeps whether the installer
/// called it a conflict, so the setup result names the same kind (OV170-357).
#[derive(Debug)]
pub(crate) struct HostFailure {
    message: String,
    pub(crate) conflict: bool,
}

impl std::ops::Deref for HostFailure {
    type Target = str;

    fn deref(&self) -> &str {
        &self.message
    }
}

impl From<InstallError> for HostFailure {
    fn from(error: InstallError) -> Self {
        Self {
            message: error.message().to_owned(),
            conflict: matches!(error, InstallError::Conflict(_)),
        }
    }
}

impl From<HostFailure> for String {
    fn from(failure: HostFailure) -> Self {
        failure.message
    }
}

pub(crate) fn apply_configured_host(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
    config: &crate::user_setup::UserSetupConfig,
    resolved_skills: &[String],
) -> Result<ActionResult, HostFailure> {
    configured_host(
        user_root,
        selected_host,
        config,
        resolved_skills,
        UserMode::Apply,
        &SystemCommandRunner,
    )
}

pub(crate) fn preview_configured_host(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
    config: &crate::user_setup::UserSetupConfig,
    resolved_skills: &[String],
) -> Result<ActionResult, String> {
    configured_host(
        user_root,
        selected_host,
        config,
        resolved_skills,
        UserMode::DryRun,
        &SystemCommandRunner,
    )
    .map_err(String::from)
}

pub(crate) fn validate_configured_host(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
    config: &crate::user_setup::UserSetupConfig,
    resolved_skills: &[String],
) -> Result<ActionResult, String> {
    configured_host(
        user_root,
        selected_host,
        config,
        resolved_skills,
        UserMode::Validate,
        &SystemCommandRunner,
    )
    .map_err(String::from)
}

/// True when a host CLI never answered one of Hive's read-only probes.
///
/// The caller must also confirm with [`configured_host_has_open_transaction`]
/// that no host transaction remains, so skipping the host leaves it unchanged.
/// A selected host whose program is gone (the user removed the host app): nothing of the
/// user installation was changed, and the update finishes without that host.
pub(crate) fn is_missing_host_executable(message: &str) -> bool {
    message.contains(" executable is unavailable; user installation was not changed")
}

pub(crate) fn is_unresponsive_host_probe(message: &str) -> bool {
    let timed_out = message.ends_with(": usage sensor timed out")
        && (message.contains(" structured state probe `")
            || message.contains(" fixed-argv version probe failed"));
    // A host CLI whose read-only state listing changed shape (Antigravity 1.5 `plugin list`)
    // is unreadable rather than drifted: skip it like a silent host (OV170-067).
    let unreadable = message.contains(" plugin state probe returned malformed ")
        || message.contains(" plugin state probe returned non-UTF-8 output");
    timed_out || unreadable
}

pub(crate) fn configured_host_has_open_transaction(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
) -> Result<bool, String> {
    let host = match selected_host {
        crate::user_setup::SelectedHost::Codex => UserHost::Codex,
        crate::user_setup::SelectedHost::Claude => UserHost::Claude,
        crate::user_setup::SelectedHost::Antigravity => UserHost::Antigravity,
    };
    let (user_root, root_cap) =
        open_canonical_user_root(user_root).map_err(|error| error.message().to_owned())?;
    has_open_transaction(&UserArguments {
        host,
        mode: UserMode::Validate,
        user_root,
        root_cap,
        setup_override: None,
    })
    .map_err(|error| error.message().to_owned())
}

/// Read no host cache or configuration. Native structured registration and the
/// authenticated installed source inventory must both verify before delivery.
pub(crate) fn validated_codex_plugin_files(
    user_root: &Path,
) -> Result<hive_render::skill_delivery::VerifiedPlugins, String> {
    let codex = crate::user_setup::SelectedHost::Codex;
    validated_plugin_files_for_host(user_root, codex, &SystemCommandRunner)
        .map(|(files, _)| hive_render::skill_delivery::VerifiedPlugins::for_host("codex", files))
}

pub(crate) fn validated_project_plugin_files(
    user_root: &Path,
) -> Result<hive_render::skill_delivery::VerifiedPlugins, String> {
    project_plugin_files_seen_by(user_root, &SystemCommandRunner)
}

fn project_plugin_files_seen_by(
    user_root: &Path,
    runner: &impl CommandRunner,
) -> Result<hive_render::skill_delivery::VerifiedPlugins, String> {
    let mut files = hive_render::skill_delivery::VerifiedPlugins::default();
    for (host, selected) in [
        ("codex", crate::user_setup::SelectedHost::Codex),
        ("claude", crate::user_setup::SelectedHost::Claude),
        ("antigravity", crate::user_setup::SelectedHost::Antigravity),
    ] {
        if let Ok((projection, switch)) =
            validated_plugin_files_for_host(user_root, selected, runner)
        {
            files.hosts.insert(host.to_owned());
            if switch == PluginSwitch::Unreported {
                files.unconfirmed.insert(host.to_owned());
            }
            files.files.insert(host.to_owned(), projection);
        }
    }
    if files.is_empty() {
        return Err("no supported user plugin is verified".into());
    }
    Ok(files)
}

fn validated_plugin_files_for_host(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
    runner: &impl CommandRunner,
) -> Result<(hive_render::skill_delivery::PluginSkillFiles, PluginSwitch), String> {
    let root = open_user_root_for_setup(user_root)?;
    let (config, skills) = crate::user_setup::resolved_operational_skills(&root)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| "global Hive setup is missing".to_owned())?;
    if !config.selected_hosts.contains(&selected_host) {
        return Err("plugin host is not selected".to_owned());
    }
    let checked = configured_host(
        user_root,
        selected_host,
        &config,
        &skills,
        UserMode::Validate,
        runner,
    )
    .map_err(String::from)?;
    ensure_plugin_is_on(&checked).map_err(|error| error.message().to_owned())?;
    let switch = match checked.data.as_ref().map(|data| &data[PLUGIN_SWITCH]) {
        Some(switch) if switch == PLUGIN_SWITCH_UNREPORTED => PluginSwitch::Unreported,
        _ => PluginSwitch::On,
    };
    let language = match config.interface_language {
        crate::user_setup::InterfaceLanguage::Ko => DescriptorLanguage::Ko,
        crate::user_setup::InterfaceLanguage::En => DescriptorLanguage::En,
    };
    let projection = compile_user_projection_localized(
        match selected_host {
            crate::user_setup::SelectedHost::Codex => ProjectionHost::Codex,
            crate::user_setup::SelectedHost::Claude => ProjectionHost::Claude,
            crate::user_setup::SelectedHost::Antigravity => ProjectionHost::Antigravity,
        },
        &skills,
        &[],
        language,
    )
    .map_err(|error| error.to_string())?;
    let files = projection
        .files
        .into_iter()
        .filter(|(path, _)| {
            path.starts_with(".agents/skills/") || path.starts_with(".claude/skills/")
        })
        .collect();
    Ok((files, switch))
}

/// Every place where a released Hive wrote a Skill file for the user.
pub(crate) fn historical_user_skill_paths() -> impl Iterator<Item = PathBuf> {
    HISTORICAL_USER_SKILL_CONTENTS
        .iter()
        .flat_map(|(_, files)| files.iter())
        .map(|(artifact, _)| Path::new(".agents").join(artifact))
}

pub(crate) fn authentic_historical_user_skill(
    version: &str,
    relative: &Path,
    bytes: &[u8],
) -> bool {
    let path = relative.to_string_lossy().replace('\\', "/");
    let Some(rest) = path.strip_prefix(".agents/skills/") else {
        return false;
    };
    let Some((name, suffix)) = rest.split_once('/') else {
        return false;
    };
    let artifact = format!("skills/{rest}");
    if version == env!("CARGO_PKG_VERSION")
        && [DescriptorLanguage::En, DescriptorLanguage::Ko]
            .into_iter()
            .any(|language| {
                compile_user_projection_localized(
                    ProjectionHost::Codex,
                    &[name.to_owned()],
                    &[],
                    language,
                )
                .is_ok_and(|projection| {
                    projection
                        .files
                        .get(&path)
                        .is_some_and(|expected| expected == bytes)
                })
            })
    {
        return true;
    }
    HISTORICAL_USER_SKILL_CONTENTS
        .iter()
        .filter(|(release, _)| *release == version || version == env!("CARGO_PKG_VERSION"))
        .filter_map(|(_, files)| {
            files
                .iter()
                .find(|(path, _)| *path == artifact)
                .map(|(_, bytes)| *bytes)
        })
        .any(|source| {
            source == bytes
                || (Path::new(suffix)
                    .extension()
                    .and_then(OsStr::to_str)
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ps1"))
                    && String::from_utf8_lossy(source)
                        .replace("\r\n", "\n")
                        .replace('\n', "\r\n")
                        .as_bytes()
                        == bytes)
                || [DescriptorLanguage::En, DescriptorLanguage::Ko]
                    .into_iter()
                    .any(|language| {
                        hive_projection::historical_localized_builtin_artifacts(
                            name, suffix, source, language,
                        )
                        .iter()
                        .any(|expected| expected == bytes)
                    })
        })
}

fn configured_host(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
    config: &crate::user_setup::UserSetupConfig,
    resolved_skills: &[String],
    mode: UserMode,
    runner: &impl CommandRunner,
) -> Result<ActionResult, HostFailure> {
    let host = match selected_host {
        crate::user_setup::SelectedHost::Codex => UserHost::Codex,
        crate::user_setup::SelectedHost::Claude => UserHost::Claude,
        crate::user_setup::SelectedHost::Antigravity => UserHost::Antigravity,
    };
    let (user_root, root_cap) = open_canonical_user_root(user_root)?;
    let arguments = UserArguments {
        host,
        mode,
        user_root,
        root_cap,
        setup_override: Some((config.clone(), resolved_skills.to_vec())),
    };
    if mode == UserMode::DryRun && has_recoverable_dangling_codex_marketplace(&arguments)? {
        let plan = build_plan(&arguments)?;
        let mut result = success_result(
            UserOperation::Install,
            &arguments,
            &plan,
            "hive.user-install-dry-run-recovery-planned",
            "user installation dry run completed with Hive-owned recovery planned",
            None,
        );
        result.next_action = Some(format!(
            "run with --host {} --apply; Hive will recover its incomplete marketplace activation before setup",
            arguments.host.as_str()
        ));
        return Ok(result);
    }
    if mode == UserMode::Apply {
        user_edits::note_missing(&arguments.user_root);
    }
    // An apply ends an open transaction itself and then goes on (OV170-337).
    let result = execute(UserOperation::Install, &arguments, runner)?;
    // The setup result keeps only the changed paths of a host, so a repair is told here.
    if result.data.as_ref().is_some_and(|data| {
        [
            "record_recovery",
            "user_edit_list_recovery",
            INTERRUPTED_TRANSACTION,
        ]
        .iter()
        .any(|field| data.get(field).is_some())
    }) {
        errln!("{}", result.message);
    }
    Ok(result)
}

pub(crate) fn recover_configured_host(
    user_root: &Path,
    selected_host: crate::user_setup::SelectedHost,
) -> Result<ActionResult, String> {
    let host = match selected_host {
        crate::user_setup::SelectedHost::Codex => UserHost::Codex,
        crate::user_setup::SelectedHost::Claude => UserHost::Claude,
        crate::user_setup::SelectedHost::Antigravity => UserHost::Antigravity,
    };
    let (user_root, root_cap) =
        open_canonical_user_root(user_root).map_err(|error| error.message().to_owned())?;
    let arguments = UserArguments {
        host,
        mode: UserMode::Recover,
        user_root,
        root_cap,
        setup_override: None,
    };
    execute(UserOperation::Install, &arguments, &SystemCommandRunner)
        .map_err(|error| error.message().to_owned())
}

/// A host whose set-aside plugin copy is back in place gets what every other host got before the
/// update: an interrupted install is ended, a damaged record rebuilt and changed files listed.
pub(crate) fn settle_restored_host(
    user_root: &Path,
    selected: crate::user_setup::SelectedHost,
) -> Result<(), String> {
    let root = open_user_root_for_setup(user_root)?;
    let hosts = user_edits::HOSTS
        .into_iter()
        .filter(|host| host.as_str() == selected.as_str())
        .collect::<Vec<_>>();
    let settled = user_edits::settle_hosts(user_root, &root, &hosts)
        .map_err(|error| error.message().to_owned())?;
    if settled.held.is_empty() {
        Ok(())
    } else {
        Err(crate::user_setup::HOST_FOLDER_LOCKED.to_owned())
    }
}

/// Keeps two commands from writing one host at the same time (OV170-328, OV170-336). Every
/// install and recovery takes the lock, whatever started it: no released updater (0.9.5 to
/// 0.16.1) holds it while it runs the new program, so a parent process is no reason to go on
/// without it.
fn lock_direct_install(
    user_root: &Path,
    wait: std::time::Duration,
) -> Result<setup_lock::SetupLease, InstallError> {
    let root = open_user_root(user_root)?;
    setup_lock::lock_within(&root, wait).map_err(|error| {
        // Waiting does not open a closed lock file (OV170-446).
        InstallError::Conflict(if setup_lock::is_busy(&error) {
            format!("{error}; nothing was changed, run this command again when it has finished")
        } else {
            error
        })
    })
}

fn run(operation: UserOperation, arguments: &[String]) -> ExitCode {
    let action = action_name(operation, UserMode::Apply);
    let result = match parse(arguments) {
        Ok(arguments) => execute_command(operation, &arguments, &SystemCommandRunner),
        Err(error) => failure(action, &error),
    };
    emit_action_result(&result)
}

fn execute_command(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
) -> ActionResult {
    if command.mode == UserMode::Apply {
        let hosts: Vec<_> = command
            .hosts
            .iter()
            .map(|host| host.as_str().to_owned())
            .collect();
        let bridge = crate::update_bridge::maybe_setup(&command.user_root, &hosts);
        return apply_bridged(operation, command, runner, bridge);
    }
    if command.mode == UserMode::Validate {
        let result = verdict::validate_hosts(operation, command, runner);
        // An older updater accepts the update only when this check succeeds, so a host its own
        // update left pending keeps the result every earlier release gave it (contract U7).
        if verdict::is_unverified(&result) && crate::update_bridge::called_by_updater() {
            return validate_for_older_updater(operation, command, runner);
        }
        return result;
    }
    let _lease = if command.mode == UserMode::Recover {
        match lock_direct_install(&command.user_root, setup_lock::WAIT) {
            Ok(lease) => Some(lease),
            Err(error) => return failure(action_name(operation, command.mode), &error),
        }
    } else {
        None
    };
    let language = crate::human_output::language();
    let planned = if command.mode == UserMode::DryRun {
        open_user_root(&command.user_root).map_or_else(
            |_| Vec::new(),
            |root| user_edits::saved::planned(&root, &command.hosts),
        )
    } else {
        Vec::new()
    };
    let mut result = finish_command(operation, command, runner, &[]);
    if command.mode == UserMode::Recover {
        user_edits::attach(&command.user_root, language, &mut result);
    } else if result.exit_code == 0 {
        let korean = language == crate::user_setup::InterfaceLanguage::Ko;
        user_edits::saved::name_planned(&planned, korean, &mut result);
    }
    result
}

/// An install or update after the parent check. What the check found changes the report, never
/// the lock (OV170-336).
fn apply_bridged(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
    bridge: crate::update_bridge::Bridge,
) -> ActionResult {
    let mut result = if let Some(mut result) = bridge.result {
        result.action = action_name(operation, command.mode);
        result
    } else {
        match lock_direct_install(&command.user_root, setup_lock::WAIT) {
            Ok(_lease) => finish_settled(operation, command, runner),
            Err(error) => failure(action_name(operation, command.mode), &error),
        }
    };
    report_parent_check(&mut result, bridge.parent_check);
    if operation == UserOperation::Update || bridge.parent_check.is_some() {
        settle_handoff(&command.user_root, &mut result, bridge.parent_check);
    }
    result
}

/// An apply first rebuilds a damaged install record (OV170-314) and lists the files the user
/// changed (OV170-309), as the update completion does, so neither stops it. A host an update
/// skipped gets its set-aside copy back before that, and one whose app holds its files open is
/// skipped (OV170-340).
fn finish_settled(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
) -> ActionResult {
    let waiting = pending_host::pending(&command.user_root)
        .into_iter()
        .filter(|(host, _)| {
            command
                .hosts
                .iter()
                .any(|known| selected_host(*known) == *host)
        })
        .collect::<Vec<_>>();
    let settled = open_user_root(&command.user_root).and_then(|root| {
        for (host, _) in &waiting {
            pending_host::restore(&command.user_root, *host).map_err(InstallError::Conflict)?;
        }
        user_edits::settle_hosts(&command.user_root, &root, &command.hosts)
    });
    let settled = match settled {
        Ok(settled) => settled,
        Err(error) => {
            // What was saved before the failure is named all the same.
            let mut result = failure(action_name(operation, command.mode), &error);
            let language = crate::human_output::language();
            user_edits::attach(&command.user_root, language, &mut result);
            return result;
        }
    };
    let mut result = finish_command(operation, command, runner, &settled.held);
    if result.exit_code != 0 {
        // An older copy that was put back above does not stay live without its refresh.
        for (host, reason) in &waiting {
            let hint = crate::user_setup::retry_hint(&[(*host, reason.clone())], host.as_str());
            let _ = pending_host::park(&command.user_root, *host, reason, &hint);
        }
    }
    let language = crate::human_output::language();
    record_recovery::attach(&settled.recovered, language, &mut result);
    knowledge_files::attach(
        language == crate::user_setup::InterfaceLanguage::Ko,
        &mut result,
    );
    backup::skipped::attach_closed_guide(&command.user_root, language, &mut result);
    user_edits::attach(&command.user_root, language, &mut result);
    result
}

/// OV170-117: a host an update skipped (its program missing, or it held its own files open) has
/// its refresh pending, and for Antigravity its older Hive copy is set aside until the host is
/// usable again. Checking that host would name the set-aside files as missing. The older updater
/// that runs `--validate` right after its update gets `success` with that host unverified; every
/// other caller gets [`verdict::validate_hosts`], which is not a success (OV170-330).
fn validate_for_older_updater(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
) -> ActionResult {
    let skipped = pending_host::pending(&command.user_root)
        .into_iter()
        .filter(|(pending, _)| {
            command
                .hosts
                .iter()
                .any(|host| host.as_str() == pending.as_str())
        })
        .collect::<Vec<_>>();
    if skipped.is_empty() {
        return finish_command(operation, command, runner, &[]);
    }
    let rest = command
        .hosts
        .iter()
        .copied()
        .filter(|host| {
            !skipped
                .iter()
                .any(|(pending, _)| pending.as_str() == host.as_str())
        })
        .collect::<Vec<_>>();
    let mut result = if rest.is_empty() {
        ActionResult {
            schema_version: 1,
            action: action_name(operation, command.mode),
            status: "success",
            exit_code: 0,
            code: multi_host_success_code(operation, command.mode),
            message: "user installation checked".to_owned(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({
                "hosts": command.hosts.iter().map(|host| host.as_str()).collect::<Vec<_>>(),
                "scope": "user",
                "results": []
            })),
        }
    } else {
        finish_command(
            operation,
            &UserCommandArguments {
                hosts: rest,
                mode: command.mode,
                user_root: command.user_root.clone(),
            },
            runner,
            &[],
        )
    };
    if result.exit_code == 0 {
        crate::user_setup::mark_unverified_hosts(&mut result, &skipped);
        if let Some(data) = result.data.as_mut() {
            data["hosts"] = json!(command
                .hosts
                .iter()
                .map(|host| host.as_str())
                .collect::<Vec<_>>());
        }
    }
    result
}

/// OV170-103: an older Hive updater (a proven or an unproved Hive parent) shows little or none
/// of this result, so its failure carries the help link in the message and is recorded for the
/// next run. Any other caller gets the link without a record.
fn settle_handoff(user_root: &Path, result: &mut ActionResult, parent_check: Option<&'static str>) {
    let delivery = if matches!(parent_check, Some("proven" | "hive-parent-unproved")) {
        crate::update_help::Delivery::Unshown
    } else {
        crate::update_help::Delivery::Message
    };
    crate::update_help::settle(user_root, result, None, delivery);
}

/// Names how the older-updater parent check ended; no field when no check ran.
fn report_parent_check(result: &mut ActionResult, parent_check: Option<&'static str>) {
    let Some(parent_check) = parent_check else {
        return;
    };
    let data = result.data.get_or_insert_with(|| json!({}));
    if let Some(data) = data.as_object_mut() {
        data.insert("parent_check".into(), json!(parent_check));
    }
}

/// `held`: hosts whose app already refused a file. They are skipped like a host whose program is
/// gone, and so is one whose app refuses a file only now (OV170-340).
fn finish_command(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
    held: &[crate::user_setup::SelectedHost],
) -> ActionResult {
    let locked = |host| (host, crate::user_setup::HOST_FOLDER_LOCKED.to_owned());
    let mut skipped = removed_hosts(command, runner);
    for host in held {
        if !skipped.iter().any(|(known, _)| known == host) {
            skipped.push(locked(*host));
        }
    }
    let mut changed_before = Vec::new();
    let mut result = loop {
        let rest = UserCommandArguments {
            hosts: command
                .hosts
                .iter()
                .copied()
                .filter(|host| {
                    !skipped
                        .iter()
                        .any(|(gone, _)| *gone == selected_host(*host))
                })
                .collect(),
            mode: command.mode,
            user_root: command.user_root.clone(),
        };
        if rest.hosts.is_empty() {
            break no_usable_host(operation, command.mode, &skipped);
        }
        let result = execute_hosts(operation, &rest, runner);
        let Some(host) = refused_by_app(&rest, &result) else {
            break result;
        };
        if command.mode == UserMode::Apply {
            // A failed apply undoes itself; one that could not is finished by the later refresh.
            let _ = host_arguments(command, host, UserMode::Recover).and_then(|arguments| {
                if has_open_transaction(&arguments)? {
                    execute(operation, &arguments, runner)?;
                }
                Ok(())
            });
        }
        changed_before.extend(result.changed_paths);
        skipped.push(locked(selected_host(host)));
    };
    if !changed_before.is_empty() {
        result.changed_paths.extend(changed_before);
        result.changed_paths.sort();
        result.changed_paths.dedup();
    }
    if result.exit_code == 0
        && operation == UserOperation::Update
        && command.mode == UserMode::Apply
    {
        // Any selected host: an installed monitor copy follows the program (OV170-053).
        match crate::usage_monitor::upgrade_existing(&command.user_root) {
            Ok(Some(upgrade)) => {
                if let Some(paths) = upgrade["changed_paths"].as_array() {
                    result.changed_paths.extend(
                        paths
                            .iter()
                            .filter_map(|path| path.as_str().map(str::to_owned)),
                    );
                }
                if let Some(data) = result.data.as_mut() {
                    data["monitor_upgrade"] = upgrade;
                }
            }
            Ok(None) => {}
            Err(error) => {
                // OV170-345: the files are in place, so the monitor is a notice, not a failure.
                result.message = format!(
                    "{}; the usage monitor is not confirmed ({}). Check: `hive usage monitor status`; retry: `hive update`",
                    result.message,
                    error.message()
                );
                result.data.get_or_insert_with(|| json!({}))["monitor_upgrade"] =
                    json!({"runtime_verification":"unverified","reason":error.message()});
                result
                    .next_action
                    .get_or_insert_with(|| "hive update".into());
            }
        }
    }
    if result.exit_code == 0 && command.mode == UserMode::Apply {
        for host in &command.hosts {
            if !skipped
                .iter()
                .any(|(gone, _)| *gone == selected_host(*host))
            {
                pending_host::refreshed(&command.user_root, selected_host(*host));
            }
        }
    }
    if result.exit_code == 0 && !skipped.is_empty() {
        park_skipped_hosts(operation, command, &mut result, &skipped);
    }
    result
}

/// The host whose app holds its files open, when that is why an apply or a recovery failed.
fn refused_by_app(command: &UserCommandArguments, result: &ActionResult) -> Option<UserHost> {
    if result.exit_code == 0 || !matches!(command.mode, UserMode::Apply | UserMode::Recover) {
        return None;
    }
    let host = match command.hosts.as_slice() {
        [only] => *only,
        hosts => {
            let failed = result.data.as_ref()?["failed_host"].as_str()?;
            hosts.iter().copied().find(|host| host.as_str() == failed)?
        }
    };
    pending_host::held_by_app(&command.user_root, selected_host(host), &result.message)
        .then_some(host)
}

fn no_usable_host(
    operation: UserOperation,
    mode: UserMode,
    skipped: &[(crate::user_setup::SelectedHost, String)],
) -> ActionResult {
    let locked = skipped
        .iter()
        .any(|(_, reason)| reason == crate::user_setup::HOST_FOLDER_LOCKED);
    ActionResult {
        schema_version: 1,
        action: action_name(operation, mode),
        status: "success",
        exit_code: 0,
        code: multi_host_success_code(operation, mode),
        message: if locked {
            "nothing was installed now; every selected host waits for its refresh"
        } else {
            "user installation updated; no selected host program was found"
        }
        .to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(json!({"hosts": [], "scope": "user", "results": []})),
    }
}

/// OV170-089: selected hosts whose program is gone although Hive installed for them before.
///
/// An older updater on Linux and macOS, whose parent image the update bridge does not prove,
/// refreshes the user projection itself after its binary update: 0.11.0 and later run
/// `update --scope user --hosts ... --apply`, and 0.10.1 runs `install --scope user --hosts
/// ... --apply` (the test.22 matrix still failed there). Like the setup path
/// (`is_missing_host_executable`), either command finishes without such a host: nothing of it
/// changes here, and `park_skipped_hosts` records its refresh as pending. A host Hive never
/// installed and without a program is not removed and still fails.
fn removed_hosts(
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
) -> Vec<(crate::user_setup::SelectedHost, String)> {
    if command.mode != UserMode::Apply {
        return Vec::new();
    }
    command
        .hosts
        .iter()
        .copied()
        .filter(|host| runner.qualify(host_program(*host)).is_err())
        .filter(|host| pending_host::was_installed(&command.user_root, selected_host(*host)))
        .map(|host| {
            let reason = format!(
                "{} executable is unavailable; user installation was not changed",
                host_program(host)
            );
            (selected_host(host), reason)
        })
        .collect()
}

const fn host_program(host: UserHost) -> &'static str {
    match host {
        UserHost::Codex => "codex",
        UserHost::Claude => "claude",
        UserHost::Antigravity => "agy",
    }
}

const fn selected_host(host: UserHost) -> crate::user_setup::SelectedHost {
    match host {
        UserHost::Codex => crate::user_setup::SelectedHost::Codex,
        UserHost::Claude => crate::user_setup::SelectedHost::Claude,
        UserHost::Antigravity => crate::user_setup::SelectedHost::Antigravity,
    }
}

/// Record each skipped host as pending with its reason and next step, set Antigravity's older
/// Hive copy aside (`pending_host::park`), and report the host unverified. A marker that cannot
/// be written fails the update: Hive never leaves an older copy stale without saying so.
fn park_skipped_hosts(
    operation: UserOperation,
    command: &UserCommandArguments,
    result: &mut ActionResult,
    unverified: &[(crate::user_setup::SelectedHost, String)],
) {
    let names = unverified
        .iter()
        .map(|(host, _)| host.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let hint = crate::user_setup::retry_hint(unverified, &names);
    let mut pending = serde_json::Map::new();
    for (selected, reason) in unverified {
        match pending_host::park(&command.user_root, *selected, reason, &hint) {
            Ok(_) => {
                pending.extend(
                    pending_host::report(&command.user_root).remove_entry(selected.as_str()),
                );
            }
            Err(error) => {
                *result = failure(
                    action_name(operation, command.mode),
                    &InstallError::Verification(format!(
                        "{} refresh could not be recorded as pending: {error}",
                        selected.as_str()
                    )),
                );
                return;
            }
        }
    }
    crate::user_setup::mark_unverified_hosts(result, unverified);
    let data = result.data.get_or_insert_with(|| json!({}));
    data["hosts"] = json!(command
        .hosts
        .iter()
        .map(|host| host.as_str())
        .collect::<Vec<_>>());
    data["pending_host_refresh"] = serde_json::Value::Object(pending);
}

fn execute_hosts(
    operation: UserOperation,
    command: &UserCommandArguments,
    runner: &impl CommandRunner,
) -> ActionResult {
    if command.hosts.len() == 1 {
        return host_arguments(command, command.hosts[0], command.mode)
            .and_then(|arguments| execute(operation, &arguments, runner))
            .unwrap_or_else(|error| failure(action_name(operation, command.mode), &error));
    }

    let requested_hosts = command
        .hosts
        .iter()
        .map(|host| host.as_str())
        .collect::<Vec<_>>();
    if command.mode == UserMode::Apply {
        for host in &command.hosts {
            let result = host_arguments(command, *host, UserMode::DryRun)
                .and_then(|arguments| execute(operation, &arguments, runner));
            if let Err(error) = result {
                return multi_host_failure(
                    operation,
                    command.mode,
                    &error,
                    &requested_hosts,
                    &[],
                    *host,
                    true,
                    Vec::new(),
                    Vec::new(),
                );
            }
        }
    }

    let mut completed = Vec::new();
    for host in &command.hosts {
        let result = host_arguments(command, *host, command.mode)
            .and_then(|arguments| execute(operation, &arguments, runner));
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                return stopped_at_host(
                    operation,
                    command.mode,
                    &error,
                    &requested_hosts,
                    completed,
                    *host,
                );
            }
        };
        completed.push((*host, result));
    }
    aggregate_hosts(operation, command.mode, &requested_hosts, completed)
}

/// The failure of one host after the `completed` ones.
fn stopped_at_host(
    operation: UserOperation,
    mode: UserMode,
    error: &InstallError,
    requested_hosts: &[&str],
    completed: Vec<(UserHost, ActionResult)>,
    failed_host: UserHost,
) -> ActionResult {
    let mut completed_hosts = Vec::new();
    let mut changed_paths = Vec::new();
    let mut evidence = Vec::new();
    for (host, result) in completed {
        completed_hosts.push(host.as_str());
        changed_paths.extend(result.changed_paths);
        evidence.extend(result.evidence);
    }
    multi_host_failure(
        operation,
        mode,
        error,
        requested_hosts,
        &completed_hosts,
        failed_host,
        false,
        changed_paths,
        evidence,
    )
}

/// One success result for several hosts.
fn aggregate_hosts(
    operation: UserOperation,
    mode: UserMode,
    requested_hosts: &[&str],
    completed: Vec<(UserHost, ActionResult)>,
) -> ActionResult {
    let mut changed_paths = Vec::new();
    let mut evidence = Vec::new();
    let mut host_results = Vec::new();
    let mut message = multi_host_success_message(operation, mode).to_owned();
    for (host, result) in completed {
        // A preview also says here what the apply settles first (OV170-392).
        let settles = result
            .data
            .as_ref()
            .is_some_and(|data| data["recovery"].is_string());
        if let Some(plan) = result
            .message
            .strip_prefix(DRY_RUN_DONE)
            .filter(|_| settles)
        {
            message = format!("{message}; {}: {}", host.as_str(), &plan["; ".len()..]);
        }
        changed_paths.extend(result.changed_paths);
        evidence.extend(result.evidence);
        host_results.push(json!({
            "host": host.as_str(),
            "code": result.code,
            "data": result.data
        }));
    }
    changed_paths.sort();
    changed_paths.dedup();
    // One pointer for the whole run: every host shares the same guide (OV170-052).
    let migration_guide = host_results
        .iter()
        .find_map(|result| result["data"].get("migration_guide").cloned());
    let mut result = ActionResult {
        schema_version: 1,
        action: action_name(operation, mode),
        status: "success",
        exit_code: 0,
        code: multi_host_success_code(operation, mode),
        message,
        changed_paths,
        evidence,
        next_action: (mode == UserMode::DryRun).then(|| {
            format!(
                "run with --hosts {} --apply to activate these exact user installation plans",
                requested_hosts.join(",")
            )
        }),
        data: Some(json!({
            "hosts": requested_hosts,
            "scope": "user",
            "results": host_results,
            "preflight_completed": mode == UserMode::Apply
        })),
    };
    if let Some(pointer) = migration_guide {
        if mode == UserMode::Apply {
            result.next_action = Some(crate::migration::pointer_sentence(&pointer));
        }
        if let Some(data) = result.data.as_mut() {
            data["migration_guide"] = pointer;
        }
    }
    result
}

fn host_arguments(
    command: &UserCommandArguments,
    host: UserHost,
    mode: UserMode,
) -> Result<UserArguments, InstallError> {
    let (user_root, root_cap) = open_canonical_user_root(&command.user_root)?;
    Ok(UserArguments {
        host,
        mode,
        user_root,
        root_cap,
        setup_override: None,
    })
}

/// The action every update handoff reports (OV170-103 3.1 item 3): `install`/`update --apply`
/// from an older updater, `__complete-user-update` and the first run. Older updaters accept a
/// result only with this name, so it is spelled in this one place.
pub(crate) const HANDOFF_ACTION: &str = action_name(UserOperation::Update, UserMode::Apply);

const fn action_name(operation: UserOperation, mode: UserMode) -> &'static str {
    if matches!(mode, UserMode::Validate) {
        "ValidateHiveUser"
    } else {
        match operation {
            UserOperation::Install => "InstallHiveUser",
            UserOperation::Update => "UpdateHiveUser",
        }
    }
}

fn multi_host_success_code(operation: UserOperation, mode: UserMode) -> &'static str {
    match (operation, mode) {
        (UserOperation::Install, UserMode::DryRun) => {
            "hive.user-install-multi-host-dry-run-complete"
        }
        (UserOperation::Install, UserMode::Apply) => "hive.user-install-multi-host-complete",
        (UserOperation::Install, UserMode::Validate) => "hive.user-install-multi-host-valid",
        (UserOperation::Install, UserMode::Recover) => "hive.user-install-multi-host-recovered",
        (UserOperation::Update, UserMode::DryRun) => "hive.user-update-multi-host-dry-run-complete",
        (UserOperation::Update, UserMode::Apply) => "hive.user-update-multi-host-complete",
        (UserOperation::Update, UserMode::Validate) => "hive.user-update-multi-host-valid",
        (UserOperation::Update, UserMode::Recover) => "hive.user-update-multi-host-recovered",
    }
}

fn multi_host_success_message(operation: UserOperation, mode: UserMode) -> &'static str {
    match (operation, mode) {
        (UserOperation::Install, UserMode::DryRun) => {
            "multi-host user installation dry run completed"
        }
        (UserOperation::Install, UserMode::Apply) => "multi-host user installation completed",
        (UserOperation::Install, UserMode::Validate) => "multi-host user installation is valid",
        (UserOperation::Install, UserMode::Recover) => {
            "multi-host user installation recovery completed"
        }
        (UserOperation::Update, UserMode::DryRun) => "multi-host user update dry run completed",
        (UserOperation::Update, UserMode::Apply) => "multi-host user update completed",
        (UserOperation::Update, UserMode::Validate) => "multi-host user update is valid",
        (UserOperation::Update, UserMode::Recover) => "multi-host user update recovery completed",
    }
}

#[allow(clippy::too_many_arguments)]
fn multi_host_failure(
    operation: UserOperation,
    mode: UserMode,
    error: &InstallError,
    requested_hosts: &[&str],
    completed_hosts: &[&str],
    failed_host: UserHost,
    preflight: bool,
    mut changed_paths: Vec<String>,
    evidence: Vec<Evidence>,
) -> ActionResult {
    changed_paths.sort();
    changed_paths.dedup();
    let mut result = failure(action_name(operation, mode), error);
    result.message = if preflight {
        format!(
            "multi-host preflight failed for {} before mutation: {}",
            failed_host.as_str(),
            error.message()
        )
    } else {
        format!(
            "multi-host operation failed for {} after completed hosts [{}]: {}",
            failed_host.as_str(),
            completed_hosts.join(","),
            error.message()
        )
    };
    result.changed_paths = changed_paths;
    result.evidence = evidence;
    result.data = Some(json!({
        "requested_hosts": requested_hosts,
        "completed_hosts": completed_hosts,
        "failed_host": failed_host.as_str(),
        "preflight": preflight
    }));
    result
}

/// Whether the parser of `hive install` accepts the arguments. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    parse(arguments)
        .map(drop)
        .map_err(|error| error.message().to_owned())
}

fn parse(arguments: &[String]) -> Result<UserCommandArguments, InstallError> {
    let mut scope = None;
    let mut hosts = Vec::new();
    let mut hosts_option_seen = false;
    let mut mode = None;
    let mut output = None;
    let mut user_root = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--dry-run" if mode.is_none() => {
                mode = Some(UserMode::DryRun);
                index += 1;
            }
            "--apply" if mode.is_none() => {
                mode = Some(UserMode::Apply);
                index += 1;
            }
            "--validate" if mode.is_none() => {
                mode = Some(UserMode::Validate);
                index += 1;
            }
            "--recover" if mode.is_none() => {
                mode = Some(UserMode::Recover);
                index += 1;
            }
            "--dry-run" | "--apply" | "--validate" | "--recover" => {
                return Err(InstallError::Input(
                    "exactly one install/update mode is required".to_owned(),
                ));
            }
            "--host" => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| InstallError::Input("missing value for --host".to_owned()))?;
                push_user_host(&mut hosts, value, "--host")?;
                index += 2;
            }
            "--hosts" => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| InstallError::Input("missing value for --hosts".to_owned()))?;
                if hosts_option_seen {
                    return Err(InstallError::Input("duplicate option: --hosts".to_owned()));
                }
                hosts_option_seen = true;
                let values = value.split(',').collect::<Vec<_>>();
                if values.is_empty() || values.iter().any(|value| value.trim().is_empty()) {
                    return Err(InstallError::Input(
                        "--hosts must contain a comma-separated list without empty entries"
                            .to_owned(),
                    ));
                }
                for value in values {
                    push_user_host(&mut hosts, value.trim(), "--hosts")?;
                }
                index += 2;
            }
            option @ ("--scope" | "--output" | "--user-root") => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| InstallError::Input(format!("missing value for {option}")))?;
                let slot = match option {
                    "--scope" => &mut scope,
                    "--output" => &mut output,
                    "--user-root" => &mut user_root,
                    _ => unreachable!(),
                };
                if slot.replace(value.clone()).is_some() {
                    return Err(InstallError::Input(format!("duplicate option: {option}")));
                }
                index += 2;
            }
            option => return Err(InstallError::Input(format!("unknown option: {option}"))),
        }
    }
    if scope.as_deref() != Some("user") {
        return Err(InstallError::Input(
            "user installation requires --scope user".to_owned(),
        ));
    }
    if output.as_deref().is_some_and(|value| value != "json") {
        return Err(InstallError::Input(
            "user installation requires --output json".to_owned(),
        ));
    }
    if hosts.is_empty() {
        return Err(InstallError::Input(
            "missing required option --host or --hosts".to_owned(),
        ));
    }
    let mode = mode.ok_or_else(|| InstallError::Input("missing install/update mode".to_owned()))?;
    let requested_user_root =
        user_root.map_or_else(resolve_user_root, |value| Ok(PathBuf::from(value)))?;
    let (user_root, _root_cap) = open_canonical_user_root(&requested_user_root)?;
    Ok(UserCommandArguments {
        hosts,
        mode,
        user_root,
    })
}

fn push_user_host(
    hosts: &mut Vec<UserHost>,
    value: &str,
    option: &str,
) -> Result<(), InstallError> {
    let host = match value {
        "codex" => UserHost::Codex,
        "claude" => UserHost::Claude,
        "antigravity" => UserHost::Antigravity,
        _ => {
            return Err(InstallError::Input(format!(
                "{option} values must be codex, claude, or antigravity"
            )));
        }
    };
    if hosts.contains(&host) {
        return Err(InstallError::Input(format!(
            "duplicate host selection: {}",
            host.as_str()
        )));
    }
    hosts.push(host);
    Ok(())
}

/// The user folder Hive uses when no `--user-root` is given: `USERPROFILE` on Windows and
/// `HOME` elsewhere. Black-box tests point that one variable at a disposable folder.
#[cfg(not(test))]
fn resolve_user_root() -> Result<PathBuf, InstallError> {
    let value = if cfg!(windows) {
        env::var_os("USERPROFILE")
    } else {
        env::var_os("HOME")
    }
    .ok_or_else(|| InstallError::Input("cannot resolve the user home directory".to_owned()))?;
    Ok(PathBuf::from(value))
}

/// In-process unit tests never resolve the real user folder: every test without its own
/// `--user-root` gets a disposable folder for its test thread (OV170-091).
#[cfg(test)]
#[allow(clippy::unnecessary_wraps)] // same signature as the real lookup
fn resolve_user_root() -> Result<PathBuf, InstallError> {
    Ok(unit_test_user_root())
}

#[cfg(test)]
thread_local! {
    /// The test harness runs each test on its own thread, so this guard is dropped, and the
    /// folder deleted, when that test ends. A folder is made only when a test asks for it.
    static UNIT_TEST_USER_ROOT: tempfile::TempDir = tempfile::Builder::new()
        .prefix("hive-unit-test-home-")
        .tempdir()
        .expect("disposable unit-test user root");
}

#[cfg(test)]
pub(crate) fn unit_test_user_root() -> PathBuf {
    UNIT_TEST_USER_ROOT.with(|root| root.path().to_path_buf())
}

/// A `git` command. Under unit tests it never reads this machine's Git settings: an empty
/// global file inside the test's disposable user root, no system file, and a fixed author
/// and committer (OV170-091).
pub(crate) fn git_command() -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new("git");
    #[cfg(test)]
    {
        let global = unit_test_user_root().join(".gitconfig");
        if !global.exists() {
            fs::write(&global, b"").expect("empty unit-test Git settings");
        }
        command
            .env("GIT_CONFIG_GLOBAL", global)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env("GIT_AUTHOR_NAME", "Hive Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "Hive Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid");
    }
    command
}

pub(crate) fn resolve_user_root_path() -> Result<PathBuf, String> {
    resolve_user_root().map_err(|error| error.message().to_owned())
}

/// Return the configured hosts whose installed user projections are provably owned by the
/// currently running Hive product. This deliberately has no default-host behavior: a missing
/// host manifest produces no refresh scope. A malformed, forged, or drifted manifest leaves that
/// host out of the scope (OV170-085 B7: one broken host record must not stop the others); when
/// no host authenticates and at least one was rejected, the rejection is a hard error before an
/// updater can mutate anything.
pub(crate) fn authenticated_saved_projection_hosts(
    user_root: &Path,
) -> Result<Vec<String>, String> {
    let (hosts, rejected) = saved_projection_scope(user_root)?;
    if hosts.is_empty() && !rejected.is_empty() {
        return Err(rejected.join("; "));
    }
    for reason in &rejected {
        errln!(
            "warning: this host's saved Hive record failed its check and is left out of the update; the rest continue: {reason}"
        );
    }
    Ok(hosts)
}

/// The authenticated hosts and, per rejected host, `"<host>: <reason>"`.
pub(crate) fn saved_projection_scope(
    user_root: &Path,
) -> Result<(Vec<String>, Vec<String>), String> {
    let (canonical_root, root_cap) =
        open_canonical_user_root(user_root).map_err(|error| error.message().to_owned())?;
    let Some(operational) = crate::user_setup::resolved_operational_skills(&root_cap)
        .map_err(|error| error.message().to_owned())?
    else {
        return Ok((Vec::new(), Vec::new()));
    };

    let mut hosts = Vec::new();
    let mut rejected = Vec::new();
    let pending = pending_host::pending(user_root);
    for selected in &operational.0.selected_hosts {
        let host = match selected {
            crate::user_setup::SelectedHost::Codex => UserHost::Codex,
            crate::user_setup::SelectedHost::Claude => UserHost::Claude,
            crate::user_setup::SelectedHost::Antigravity => UserHost::Antigravity,
        };
        if pending
            .iter()
            .any(|(parked, _)| parked.as_str() == host.as_str())
        {
            // U1/U2 (#407 defect 1): an earlier update parked this host and may have set its
            // older Hive copy aside, so its saved bytes cannot be checked here. It stays in
            // scope as a waiting host, like `validate_around_pending_hosts`; the completion
            // after the handoff restores or refreshes it with the install path's own checks.
            hosts.push(host.as_str().to_owned());
            continue;
        }
        let manifest_relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
        // OV170-314: the update completion rebuilds a damaged record, so the host stays in scope.
        if record_recovery::damage(&root_cap, host).is_some() {
            hosts.push(host.as_str().to_owned());
            continue;
        }
        let manifest = match read_installed_manifest(&root_cap, &manifest_relative, host) {
            Ok(Some(manifest)) => manifest,
            Ok(None) => continue,
            Err(error) => {
                rejected.push(format!("{}: {}", host.as_str(), error.message()));
                continue;
            }
        };
        let (_, host_root_cap) = open_canonical_user_root(&canonical_root)
            .map_err(|error| error.message().to_owned())?;
        let arguments = UserArguments {
            host,
            mode: UserMode::Validate,
            user_root: canonical_root.clone(),
            root_cap: host_root_cap,
            setup_override: Some(operational.clone()),
        };
        match authenticate_saved_projection_host(&arguments, &manifest) {
            Ok(()) => hosts.push(host.as_str().to_owned()),
            // OV170-309: files the user changed are listed and kept by the update completion.
            Err(_) if user_edits::has_drift(&root_cap, &manifest) => {
                hosts.push(host.as_str().to_owned());
            }
            // OV170-340: the update completion skips a host whose app holds its files open.
            Err(error) if pending_host::held_by_app(user_root, *selected, error.message()) => {
                hosts.push(host.as_str().to_owned());
            }
            Err(error) => rejected.push(format!("{}: {}", host.as_str(), error.message())),
        }
    }
    Ok((hosts, rejected))
}

/// Authenticate a projection written by an earlier Hive release with the same release inventory
/// and installed-byte checks the install path applies before it replaces prior ownership.
fn authenticate_prior_release_projection_host(
    arguments: &UserArguments,
    manifest: &UserOwnershipManifest,
) -> Result<(), InstallError> {
    let recomputed = inventory_digest(
        manifest.host,
        &manifest.product_version,
        &manifest.host_version_range,
        Path::new(&manifest.guidance_path),
        &manifest.source_release_digest,
        &manifest.entries,
    );
    if manifest.host != arguments.host || manifest.plan_digest != recomputed {
        return Err(InstallError::Conflict(format!(
            "installed ownership manifest is not internally reproducible: {}",
            arguments.host.as_str()
        )));
    }
    let desired = build_desired_user_files(arguments, arguments.setup_override.as_ref())?;
    let current_entries = ownership_entries(&desired.files);
    let current_source_release_digest = source_release_digest(&desired.files);
    let authenticated = authenticated_user_inventory(
        manifest.host,
        &InventoryAuthentication {
            product_version: &manifest.product_version,
            installed_host_version_range: &manifest.host_version_range,
            source_release_digest: &manifest.source_release_digest,
            installed_entries: &manifest.entries,
            installed_guidance_path: Path::new(&manifest.guidance_path),
            current_guidance_path: &desired.guidance_relative,
            current_source_release_digest: &current_source_release_digest,
            current_entries: &current_entries,
            authenticated_prior: None,
        },
    )
    .ok_or_else(|| {
        InstallError::Conflict(format!(
            "installed ownership manifest does not match an authenticated Hive release: {}",
            arguments.host.as_str()
        ))
    })?;
    validate_manifest_against_authenticated_inventory(manifest, &authenticated)?;
    validate_authenticated_installed_bytes(&arguments.root_cap, &authenticated)
}

fn authenticate_saved_projection_host(
    arguments: &UserArguments,
    manifest: &UserOwnershipManifest,
) -> Result<(), InstallError> {
    if manifest.product_version != env!("CARGO_PKG_VERSION") {
        return authenticate_prior_release_projection_host(arguments, manifest);
    }
    authenticate_current_projection_host(arguments, manifest).or_else(|current_error| {
        authenticate_prior_release_projection_host(arguments, manifest).map_err(|_| current_error)
    })
}

fn authenticate_current_projection_host(
    arguments: &UserArguments,
    manifest: &UserOwnershipManifest,
) -> Result<(), InstallError> {
    if manifest.plan_digest
        != inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        )
    {
        return Err(InstallError::Conflict(format!(
            "installed ownership manifest is not internally reproducible: {}",
            arguments.host.as_str()
        )));
    }

    let desired = build_desired_user_files(arguments, arguments.setup_override.as_ref())?;
    let expected_entries = ownership_entries(&desired.files);
    if manifest.host != arguments.host
        || manifest.host_version_range != arguments.host.version_range()
        || manifest.guidance_path != portable(&desired.guidance_relative)
        || manifest.entries.len() != expected_entries.len()
    {
        return Err(InstallError::Conflict(format!(
            "installed ownership manifest differs from the running Hive product: {}",
            arguments.host.as_str()
        )));
    }

    for (installed, expected) in manifest.entries.iter().zip(&expected_entries) {
        if installed.path != expected.path
            || installed.executable != expected.executable
            || installed.unix_mode != expected.unix_mode
            || installed.ownership != expected.ownership
        {
            return Err(InstallError::Conflict(format!(
                "installed ownership entry differs from the running Hive product: {}",
                installed.path
            )));
        }
        let relative = Path::new(&installed.path);
        let actual = read_optional_regular(&arguments.root_cap, relative, MAX_USER_FILE_BYTES)?
            .ok_or_else(|| {
                InstallError::Conflict(format!(
                    "installed Hive projection is missing: {}",
                    installed.path
                ))
            })?;
        if matches!(installed.ownership.as_str(), "shared-marker") {
            // The exact Hive block is owned, but bytes outside the block are user-authored and
            // may legitimately differ. `build_desired_user_files` above verifies one well-formed
            // marker before this point.
            continue;
        }
        if matches!(
            installed.ownership.as_str(),
            "shared-migration-state" | "canonical-data-protected"
        ) {
            continue;
        }
        let expected_bytes = desired
            .files
            .get(relative)
            .expect("expected ownership entry has desired bytes");
        if installed.digest != expected.digest
            || sha256_digest(&actual) != expected.digest
            || !permissions_match_managed_mode(
                file_permissions(&arguments.root_cap, relative)?,
                installed.executable,
            )
        {
            return Err(InstallError::Conflict(format!(
                "installed Hive projection is not an authenticated current product file: {}",
                installed.path
            )));
        }
        if actual != expected_bytes.bytes {
            return Err(InstallError::Conflict(format!(
                "installed Hive projection differs from its authenticated current product file: {}",
                installed.path
            )));
        }
    }
    Ok(())
}

pub(crate) fn reject_dot_hive_user_root(root: &Path) -> Result<(), String> {
    let absolute = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("cannot resolve current directory: {error}"))?
            .join(root)
    };
    let normalized = hive_core::normalize_platform_root(&absolute);
    if normalized.file_name() == Some(std::ffi::OsStr::new(".hive"))
        && !normalized
            .join(".hive")
            .join("config")
            .join("user-setup.yml")
            .is_file()
        && normalized.join("config").join("user-setup.yml").is_file()
    {
        if let Some(parent) = normalized.parent() {
            return Err(format!(
                "--user-root must be the user's home directory (for example, {}), not the .hive directory itself ({})",
                parent.display(),
                normalized.display()
            ));
        }
    }
    Ok(())
}

fn open_user_root(root: &Path) -> Result<Dir, InstallError> {
    let absolute = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| {
                InstallError::Input(format!("cannot resolve current directory: {error}"))
            })?
            .join(root)
    };
    let root = hive_core::normalize_platform_root(&absolute);
    reject_dot_hive_user_root(&root).map_err(InstallError::Input)?;
    let parent = root
        .parent()
        .ok_or_else(|| InstallError::Input("user root has no parent directory".to_owned()))?;
    let name = root
        .file_name()
        .ok_or_else(|| InstallError::Input("user root has no directory name".to_owned()))?;
    let parent_cap =
        hive_core::dir_open::open_ambient_dir(parent, ambient_authority()).map_err(|error| {
            InstallError::Input(format!(
                "cannot open user root parent {}: {error}",
                parent.display()
            ))
        })?;
    hive_core::dir_open::open_dir_nofollow(&parent_cap, name).map_err(|error| {
        InstallError::Conflict(format!(
            "user root must be a no-follow directory {}: {error}",
            root.display()
        ))
    })
}

fn open_canonical_user_root(root: &Path) -> Result<(PathBuf, Dir), InstallError> {
    let root_cap = open_user_root(root)?;
    let canonical = root.canonicalize().map_err(|error| {
        InstallError::Conflict(format!(
            "cannot resolve user root {} after no-follow validation: {error}",
            root.display()
        ))
    })?;
    Ok((canonical, root_cap))
}

pub(crate) fn open_user_root_for_setup(root: &Path) -> Result<Dir, String> {
    open_user_root(root).map_err(|error| error.message().to_owned())
}

/// The folder that holds `relative` in Hive's folder and the file's name there, or nothing when
/// that folder does not exist. A link anywhere on the way is refused, like for every install.
pub(crate) fn no_follow_parent(
    user_root: &Path,
    relative: &Path,
    create: bool,
) -> Result<Option<(Dir, OsString)>, String> {
    open_user_root(user_root)
        .and_then(|root| capability_parent(&root, relative, create))
        .map_err(|error| error.message().to_owned())
}

pub(crate) fn open_canonical_user_root_for_setup(root: &Path) -> Result<(PathBuf, Dir), String> {
    open_canonical_user_root(root).map_err(|error| error.message().to_owned())
}

pub(crate) fn read_user_setup_file(
    root: &Dir,
    relative: &Path,
    maximum: u64,
) -> Result<Option<Vec<u8>>, String> {
    read_optional_regular(root, relative, maximum).map_err(|error| error.message().to_owned())
}

pub(crate) fn inspect_setup_host(host: crate::user_setup::SelectedHost) -> (bool, Option<String>) {
    let host = match host {
        crate::user_setup::SelectedHost::Codex => UserHost::Codex,
        crate::user_setup::SelectedHost::Claude => UserHost::Claude,
        crate::user_setup::SelectedHost::Antigravity => UserHost::Antigravity,
    };
    let runner = SystemCommandRunner;
    let program = if host == UserHost::Antigravity {
        "agy"
    } else {
        host.as_str()
    };
    let Ok(executable) = runner.qualify(program) else {
        return (false, None);
    };
    (
        true,
        probe_supported_host_version(host, &executable, &runner).ok(),
    )
}

pub(crate) fn lock_setup_state(root: &Dir, scope: &str) -> Result<HeldLock, String> {
    if scope.len() != 64 || !scope.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid setup state scope".into());
    }
    let relative = Path::new(".hive/config/setup-progress/locks").join(format!("{scope}.lock"));
    let (parent, name) = capability_parent(root, &relative, true)
        .map_err(|error| error.message().to_owned())?
        .ok_or("setup state lock parent is unavailable")?;
    let file = open_lock_file(&parent, &name).map_err(|_| "cannot open setup state lock")?;
    if !file
        .metadata()
        .map_err(|_| "cannot inspect setup state lock")?
        .is_file()
    {
        return Err("setup state lock is not a regular file".into());
    }
    HeldLock::try_exclusive(file).map_err(|_| "another setup state write is running".to_owned())
}

/// Set aside an interrupted write's claim objects (OV170-088, upgrade contract U4).
/// Each retained object is backed up and moved to `.hive/quarantine/`; the empty claim
/// folder is then removed. Callers must hold their scope lock. Only registered derived
/// paths are accepted, so user data is never moved.
pub(crate) fn quarantine_setup_write_claim(
    root: &Dir,
    relative: &Path,
    reason: &str,
) -> Result<Vec<backup::Quarantined>, String> {
    let Some((parent, _)) =
        capability_parent(root, relative, false).map_err(|error| error.message().to_owned())?
    else {
        return Ok(Vec::new());
    };
    let name = claim_name(relative);
    match parent.open_dir_nofollow(&name) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    }
    let folder = relative
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(&name);
    let mut moved = Vec::new();
    for object in ["claimed.bin", "replacement.bin"] {
        moved.extend(backup::quarantine(
            root,
            &folder.join(object),
            "interrupted_write",
            reason,
        )?);
    }
    remove_emptied_dir(&parent, name.as_ref())
        .map_err(|error| format!("cannot remove the emptied setup state claim: {error}"))?;
    Ok(moved)
}

/// Read retained objects only; callers must hold their scope lock before recovery.
pub(crate) struct SetupWriteClaim {
    pub before: Option<Vec<u8>>,
    pub before_mode: Option<u32>,
    pub staged: Option<Vec<u8>>,
}

pub(crate) fn inspect_setup_write_claim(
    root: &Dir,
    relative: &Path,
    limit: u64,
) -> Result<Option<SetupWriteClaim>, String> {
    let Some((parent, _)) =
        capability_parent(root, relative, false).map_err(|error| error.message().to_owned())?
    else {
        return Ok(None);
    };
    let claim = match parent.open_dir_nofollow(claim_name(relative)) {
        Ok(claim) => claim,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    for entry in claim.entries().map_err(|error| error.to_string())? {
        let name = entry.map_err(|error| error.to_string())?.file_name();
        if name != OsStr::new("claimed.bin") && name != OsStr::new("replacement.bin") {
            return Err("setup state claim contains an unrecognized object".into());
        }
    }
    let before = read_optional_regular(&claim, Path::new("claimed.bin"), limit)
        .map_err(|error| error.message().to_owned())?;
    let before_mode = if before.is_some() {
        host_policy_mode(&claim, Path::new("claimed.bin"))?
    } else {
        None
    };
    let staged = read_optional_regular(&claim, Path::new("replacement.bin"), limit)
        .map_err(|error| error.message().to_owned())?;
    if staged.is_some()
        && file_permissions(&claim, Path::new("replacement.bin"))
            .map_err(|error| error.message().to_owned())?
            != setup_file_permissions(relative)
    {
        return Err("setup state replacement permissions changed".into());
    }
    Ok(Some(SetupWriteClaim {
        before,
        before_mode,
        staged,
    }))
}

pub(crate) fn replace_user_setup_file(
    root: &Dir,
    relative: &Path,
    expected: Option<&[u8]>,
    desired: Option<&[u8]>,
) -> Result<(), String> {
    let expected_permissions = expected
        .map(|_| file_permissions(root, relative))
        .transpose()
        .map_err(|error| error.message().to_owned())?;
    cas_activate(
        root,
        relative,
        expected.map(|bytes| ExpectedFile {
            bytes,
            permissions: expected_permissions
                .expect("existing setup file requires a permission token"),
        }),
        desired,
        setup_file_permissions(relative),
    )
    .map_err(|error| error.message().to_owned())
}

/// Where a cut-off replacement of `relative` still holds the old file. Reads only: ending it
/// belongs to the commands that write.
pub(crate) fn interrupted_replacement(root: &Dir, relative: &Path) -> Option<String> {
    let (parent, _) = capability_parent(root, relative, false).ok()??;
    parent.symlink_metadata(claim_name(relative)).ok()?;
    Some(portable(&recovery_locator(relative)))
}

fn setup_file_permissions(relative: &Path) -> FilePermissions {
    let mut permissions = installed_file_permissions(false);
    if cfg!(unix)
        && (relative.starts_with(".hive/config/setup-progress")
            || relative.starts_with(".hive/history/lifecycle"))
    {
        permissions.unix_mode = Some(0o600);
    }
    permissions
}

pub(crate) fn setup_file_mode(relative: &Path) -> Option<u32> {
    setup_file_permissions(relative).unix_mode
}

/// Reuse the owned-file CAS while retaining the permissions of foreign host settings.
pub(crate) fn replace_host_policy_file(
    root: &Dir,
    relative: &Path,
    expected: Option<&[u8]>,
    desired: Option<&[u8]>,
    expected_mode: Option<u32>,
) -> Result<(), String> {
    let prior = expected
        .map(|_| file_permissions(root, relative))
        .transpose()
        .map_err(|error| error.message().to_owned())?;
    let permissions = prior.unwrap_or(FilePermissions {
        executable: false,
        unix_mode: Some(0o600),
    });
    if expected.is_some() && permissions.unix_mode != expected_mode {
        return Err("host setting permissions changed after the approved snapshot".to_owned());
    }
    cas_activate(
        root,
        relative,
        expected.map(|bytes| ExpectedFile { bytes, permissions }),
        desired,
        permissions,
    )
    .map_err(|error| error.message().to_owned())
}

/// Restore a journaled setup change with its original bytes and permissions.
pub(crate) fn restore_setup_file(
    root: &Dir,
    relative: &Path,
    published: Option<&[u8]>,
    original: Option<&[u8]>,
    original_mode: Option<u32>,
) -> Result<(), String> {
    let expected_mode = if original.is_some() {
        original_mode
    } else {
        setup_file_mode(relative)
    };
    let permissions = FilePermissions {
        executable: original_mode.map_or(!cfg!(unix), |mode| mode & 0o111 != 0),
        unix_mode: original_mode,
    };
    cas_activate(
        root,
        relative,
        published.map(|bytes| ExpectedFile {
            bytes,
            permissions: FilePermissions {
                executable: expected_mode.map_or(!cfg!(unix), |mode| mode & 0o111 != 0),
                unix_mode: expected_mode,
            },
        }),
        original,
        permissions,
    )
    .map_err(|error| error.message().to_owned())
}

pub(crate) fn host_policy_mode(root: &Dir, relative: &Path) -> Result<Option<u32>, String> {
    file_permissions(root, relative)
        .map(|value| value.unix_mode)
        .map_err(|error| error.message().to_owned())
}

/// Recover only bytes and modes bound by the already approved control intent.
pub(crate) fn recover_host_policy_file(
    root: &Dir,
    relative: &Path,
    before: &str,
    after: &str,
    mode: Option<u32>,
) -> Result<(), String> {
    let installed_mode = if cfg!(unix) {
        Some(mode.unwrap_or(0o600))
    } else {
        None
    };
    recover_bound_user_file(root, relative, before, after, mode, installed_mode)
}

pub(crate) fn recover_user_setup_file(
    root: &Dir,
    relative: &Path,
    before: &str,
    after: &str,
    mode: Option<u32>,
) -> Result<(), String> {
    if finish_setup_claim(root, relative, before, after, mode)
        .map_err(|error| error.message().to_owned())?
    {
        return Ok(());
    }
    recover_bound_user_file(
        root,
        relative,
        before,
        after,
        mode,
        setup_file_mode(relative),
    )
}

/// Restore an interrupted journal removal so its bound payload remains available for replay.
pub(crate) fn recover_user_setup_record(
    root: &Dir,
    relative: &Path,
    before: &str,
    after: &str,
    mode: Option<u32>,
) -> Result<(), String> {
    recover_bound_user_file(
        root,
        relative,
        before,
        after,
        mode,
        setup_file_mode(relative),
    )
}

fn finish_setup_claim(
    root: &Dir,
    relative: &Path,
    before: &str,
    after: &str,
    mode: Option<u32>,
) -> Result<bool, InstallError> {
    let current = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?;
    if current
        .as_deref()
        .map_or_else(|| "absent".into(), sha256_digest)
        != after
    {
        return Ok(false);
    }
    let Some((parent, _)) = capability_parent(root, relative, false)? else {
        return Ok(false);
    };
    let name = claim_name(relative);
    let claim = match parent.open_dir_nofollow(&name) {
        Ok(claim) => claim,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(io_internal("open setup recovery claim", relative, error)),
    };
    if current.is_some() && file_permissions(root, relative)? != setup_file_permissions(relative) {
        return Ok(false);
    }
    let names = claim
        .entries()
        .map_err(|error| io_internal("read setup recovery claim", relative, error))?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| io_internal("read setup recovery claim entry", relative, error))?;
    for name in &names {
        let (digest, permissions) = if name == OsStr::new("claimed.bin") {
            (
                Some(before),
                Some(FilePermissions {
                    executable: !cfg!(unix) || mode.is_some_and(|value| value & 0o111 != 0),
                    unix_mode: mode,
                }),
            )
        } else if name == OsStr::new("replacement.bin") {
            (
                (after != "absent").then_some(after),
                (after != "absent").then(|| setup_file_permissions(relative)),
            )
        } else {
            return Err(InstallError::Conflict(
                "setup recovery claim contains an unrecognized object".into(),
            ));
        };
        validate_retained_object(
            &claim,
            Path::new(name),
            digest,
            permissions,
            relative,
            "setup",
        )?;
    }
    for name in &names {
        claim
            .remove_file(name)
            .map_err(|error| io_internal("finish setup recovery object", relative, error))?;
    }
    drop(claim);
    remove_emptied_dir(&parent, name.as_ref())
        .map_err(|error| io_internal("finish setup recovery claim", relative, error))?;
    Ok(true)
}

pub(crate) fn retained_user_setup_original(
    root: &Dir,
    relative: &Path,
) -> Result<Option<Vec<u8>>, String> {
    let Some((parent, _)) =
        capability_parent(root, relative, false).map_err(|error| error.message().to_owned())?
    else {
        return Ok(None);
    };
    let claim = match parent.open_dir_nofollow(claim_name(relative)) {
        Ok(claim) => claim,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    read_optional_regular(&claim, Path::new("claimed.bin"), MAX_USER_FILE_BYTES)
        .map_err(|error| error.message().to_owned())
}

#[cfg(test)]
pub(crate) fn interrupt_setup_replace(
    root: &Dir,
    relative: &Path,
    before: &[u8],
    after: &[u8],
    published: bool,
) {
    let permissions = file_permissions(root, relative).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = cas_activate_with_barrier(
            root,
            relative,
            Some(ExpectedFile {
                bytes: before,
                permissions,
            }),
            Some(after),
            setup_file_permissions(relative),
            Some(&|parent, name, claim| {
                if published {
                    stage_file(
                        claim,
                        "replacement.bin",
                        after,
                        setup_file_permissions(relative),
                        relative,
                    )
                    .unwrap();
                    publish_exclusive(claim, OsStr::new("replacement.bin"), parent, name).unwrap();
                }
                panic!("injected setup replacement interruption");
            }),
        );
    }));
    assert!(result.is_err());
}

#[cfg(test)]
pub(crate) fn retained_setup_path_for_test(relative: &Path) -> PathBuf {
    recovery_locator(relative)
}

#[cfg(test)]
pub(crate) fn interrupt_setup_remove(root: &Dir, relative: &Path, before: &[u8]) {
    let permissions = file_permissions(root, relative).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = cas_activate_with_barrier(
            root,
            relative,
            Some(ExpectedFile {
                bytes: before,
                permissions,
            }),
            None,
            setup_file_permissions(relative),
            Some(&|_, _, _| panic!("injected removal interruption")),
        );
    }));
    assert!(result.is_err());
}

#[cfg(test)]
pub(crate) fn interrupt_setup_creation(
    root: &Dir,
    relative: &Path,
    desired: Option<&[u8]>,
    published: bool,
) {
    let (parent, name) = capability_parent(root, relative, true).unwrap().unwrap();
    let claim_name = claim_name(relative);
    parent.create_dir(&claim_name).unwrap();
    let claim = parent.open_dir_nofollow(&claim_name).unwrap();
    if let Some(bytes) = desired {
        stage_file(
            &claim,
            "replacement.bin",
            bytes,
            setup_file_permissions(relative),
            relative,
        )
        .unwrap();
        if published {
            publish_exclusive(&claim, OsStr::new("replacement.bin"), &parent, &name).unwrap();
        }
    }
}

fn recover_bound_user_file(
    root: &Dir,
    relative: &Path,
    before: &str,
    after: &str,
    mode: Option<u32>,
    installed_mode: Option<u32>,
) -> Result<(), String> {
    if let Some((parent, name)) =
        capability_parent(root, relative, false).map_err(|error| error.message().to_owned())?
    {
        let claim_name = claim_name(relative);
        match parent.open_dir_nofollow(&claim_name) {
            Ok(claim)
                if claim
                    .entries()
                    .map_err(|error| error.to_string())?
                    .next()
                    .is_none() =>
            {
                let bytes = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)
                    .map_err(|error| error.message().to_owned())?;
                let current = bytes
                    .as_deref()
                    .map_or_else(|| "absent".to_owned(), sha256_digest);
                if current != before && current != after {
                    return Err("empty recovery claim is beside changed host settings".to_owned());
                }
                if bytes.is_some() {
                    let actual = host_policy_mode(root, relative)?;
                    let expected = if current == before {
                        mode
                    } else {
                        installed_mode
                    };
                    if actual != expected {
                        return Err("host setting permissions changed during recovery".to_owned());
                    }
                }
                drop(claim);
                remove_emptied_dir(&parent, claim_name.as_ref())
                    .map_err(|error| error.to_string())?;
                let _ = name;
                return Ok(());
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.to_string()),
        }
    }
    let entry = UserBackupEntry {
        path: portable(relative),
        existed: before != "absent",
        digest: (before != "absent").then(|| before.to_owned()),
        installed_digest: (after != "absent").then(|| after.to_owned()),
        installed_executable: (after != "absent")
            .then(|| !cfg!(unix) || installed_mode.is_some_and(|value| value & 0o111 != 0)),
        installed_unix_mode: if after == "absent" {
            None
        } else {
            installed_mode
        },
        executable: !cfg!(unix) || mode.is_some_and(|value| value & 0o111 != 0),
        unix_mode: mode,
    };
    reconcile_retained_claim(root, relative, &entry).map_err(|error| error.message().to_owned())
}

pub(crate) fn prune_user_setup_empty_ancestors<'a>(
    root: &Dir,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), String> {
    prune_empty_owned_ancestors(root, paths).map_err(|error| error.message().to_owned())
}

fn execute(
    operation: UserOperation,
    arguments: &UserArguments,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let mut recovered = Vec::new();
    // OV170-337: a damaged list of the user's changes is rebuilt before anything trusts it.
    if matches!(arguments.mode, UserMode::Apply | UserMode::Recover) {
        recovered.extend(
            user_edits::list_repair::heal(&arguments.user_root, &arguments.root_cap)?
                .map(record_recovery::Recovered::EditList),
        );
    }
    if arguments.mode == UserMode::Recover {
        // Undoing an install registers or removes the host's own copy too.
        user_edits::saved::save_added(&arguments.root_cap, arguments.host)?;
        let mut result = recover(arguments, runner)?;
        record_recovery::attach(&recovered, crate::human_output::language(), &mut result);
        return Ok(result);
    }
    if arguments.mode == UserMode::Validate && has_open_transaction(arguments)? {
        return Err(InstallError::Conflict(
            "user installation has an unfinished transaction; recover it before validation".into(),
        ));
    }
    let mut archived = None;
    // OV170-328: an apply first ends whatever an earlier run left half done.
    if arguments.mode == UserMode::Apply {
        if settle_open_transaction(&arguments.root_cap, arguments.host)? {
            user_edits::saved::save_added(&arguments.root_cap, arguments.host)?;
            let ended = recover(arguments, runner)?;
            archived = (ended.code == TRANSACTION_ARCHIVED).then_some(ended.message);
        }
        recovered.extend(end_interrupted_replacement(arguments)?.1);
    }
    if arguments.mode == UserMode::DryRun {
        if let Some((planned, files)) = recovery_before_install(arguments)? {
            return recovery_dry_run(operation, arguments, runner, planned, &files);
        }
    }
    if record_recovery::damage(&arguments.root_cap, arguments.host).is_some() {
        match arguments.mode {
            UserMode::DryRun => {
                return recovery_dry_run(operation, arguments, runner, &DAMAGED_RECORD, &[])
            }
            UserMode::Apply => {
                // An older copy set aside for a skipped host belongs to the rebuilt record too.
                pending_host::restore(&arguments.user_root, selected_host(arguments.host))
                    .map_err(InstallError::Conflict)?;
                recovered.extend(record_recovery::heal(&arguments.user_root, arguments.host)?);
            }
            UserMode::Validate | UserMode::Recover => {}
        }
    }
    if arguments.mode == UserMode::Apply {
        // The host drops its own plugin copy below, with any change the user made there. Only
        // now are the files and the record in step, also after an interrupted install.
        user_edits::host_copies::keep(&arguments.root_cap, arguments.host)?;
    }
    let mut planned = build_plan(arguments);
    // OV170-357: the user's own file where this Hive ships a new one never stops the install.
    if matches!(&planned, Err(InstallError::Conflict(reason)) if reason.starts_with(OCCUPIED)) {
        match arguments.mode {
            UserMode::DryRun if user_edits::new_files::waiting(arguments)? => {
                return recovery_dry_run(operation, arguments, runner, &OWN_FILES, &[])
            }
            UserMode::Apply if user_edits::new_files::make_room(arguments)? => {
                planned = build_plan(arguments);
            }
            _ => {}
        }
    }
    let mut plan = match planned {
        Ok(plan) => plan,
        Err(error)
            if operation == UserOperation::Install && requires_preserving_reinstall(&error) =>
        {
            // OV170-026: adopt the earlier install in place when its Hive-only files still hold
            // their recorded bytes; otherwise keep the backed-up preserving reinstall.
            let adopted = match arguments.mode {
                UserMode::DryRun | UserMode::Apply => build_plan_with(arguments, true).ok(),
                UserMode::Validate | UserMode::Recover => None,
            };
            match (adopted, arguments.mode) {
                (Some(plan), _) => plan,
                (None, UserMode::DryRun) => {
                    return Ok(preserving_reinstall_dry_run(operation, arguments))
                }
                (None, UserMode::Apply) => {
                    return execute_preserving_reinstall(operation, arguments, runner);
                }
                (None, UserMode::Validate) => return Err(error),
                (None, UserMode::Recover) => {
                    unreachable!("recovery returns before plan construction")
                }
            }
        }
        Err(error) => return Err(error),
    };
    let adoption = plan.adoption.clone();
    let result = execute_planned(operation, arguments, runner, &mut plan)?;
    let mut result = match adoption {
        Some(summary) => adoption_result(result, &summary, arguments.mode),
        None => result,
    };
    let language = crate::human_output::language();
    record_recovery::attach(&recovered, language, &mut result);
    if let Some(message) = archived {
        result.message = format!("{}. {message}", result.message.trim_end_matches('.'));
        result.data.get_or_insert_with(|| json!({}))[INTERRUPTED_TRANSACTION] = json!(message);
    }
    Ok(result)
}

/// The code of a recovery that set a transaction aside instead of undoing it.
const TRANSACTION_ARCHIVED: &str = "hive.user-install-transaction-archived";
/// The result field that says so after the install went on (OV170-337).
const INTERRUPTED_TRANSACTION: &str = "interrupted_transaction";

const DRY_RUN_DONE: &str = "user installation dry run completed";

/// A repair that an apply makes before it plans the install.
struct PlannedRecovery {
    code: &'static str,
    name: &'static str,
    does: &'static str,
    detail: &'static str,
}

const DAMAGED_RECORD: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-record-recovery-planned",
    name: "install-record",
    does: "rebuilds the damaged install record",
    detail: "Hive keeps the damaged record in a backup, records only files that hold exactly what it shipped and keeps the content of every other file",
};

const INTERRUPTED_INSTALL: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-interrupted-recovery-planned",
    name: "interrupted-install",
    does: "first finishes an install that was cut off",
    detail: "Hive puts back the files the interrupted install moved aside, keeps every file you changed and then installs",
};

const BLOCKED_KNOWLEDGE: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-knowledge-place-planned",
    name: "knowledge-place",
    does: "first moves an item of yours out of the place of a Hive knowledge file",
    detail: "the item goes unchanged to .hive/backups/knowledge-notes/, and the result names it",
};

const APP_COPY: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-app-copy-planned",
    name: "app-copy",
    does: "first settles files changed in the plugin copy the app loads",
    detail: "Hive keeps your version of each changed file in place and lists it, and puts deleted files back",
};

const PLUGIN_FILES: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-plugin-files-planned",
    name: "plugin-files",
    does: "first settles files changed in Hive's plugin folder",
    detail: "Hive keeps your version of each changed file, in place or in .hive/backups/user-edits/ where the app needs Hive's own file, and puts deleted files back",
};

const ADDED_FILES: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-added-files-planned",
    name: "added-files",
    does: "first moves items Hive did not install out of the plugin folder, because Antigravity replaces that folder as a whole",
    detail: "the items go unread to .hive/quarantine/, the result names them, and every Hive file you changed keeps your version",
};

const OWN_FILES: PlannedRecovery = PlannedRecovery {
    code: "hive.user-install-dry-run-own-files-planned",
    name: "own-files",
    does: "saves files you made where new Hive files belong",
    detail: "Hive copies those files to its backup folder, installs its own files there and lists yours as waiting to be merged",
};

/// What an apply settles before it looks at the install itself, and the files it settles. Reads
/// only.
fn recovery_before_install(
    arguments: &UserArguments,
) -> Result<Option<(&'static PlannedRecovery, Vec<String>)>, InstallError> {
    let (root, host) = (&arguments.root_cap, arguments.host);
    if has_open_transaction(arguments)? || claim_recovery::waiting(root, host) {
        return Ok(Some((&INTERRUPTED_INSTALL, Vec::new())));
    }
    if knowledge_files::waiting(arguments) {
        return Ok(Some((&BLOCKED_KNOWLEDGE, Vec::new())));
    }
    if record_recovery::damage(root, host).is_some()
        || pending_host::copy_is_away(root, selected_host(host))
    {
        return Ok(None);
    }
    let added = plugin_shape::waiting(&arguments.user_root, root, host)?;
    let mut changed = plugin_shape::blocked(root, host);
    changed.extend(user_edits::drifted_paths(root, host));
    // OV170-388: the user changed only the copy Antigravity loads. A copy that cannot be compared
    // keeps the installer's own refusal.
    let app_copy =
        host == UserHost::Antigravity && host_state::stage_differs(root).unwrap_or(false);
    let planned = if !added.is_empty() {
        (&ADDED_FILES, added)
    } else if !changed.is_empty() {
        (&PLUGIN_FILES, changed)
    } else if app_copy {
        (&APP_COPY, Vec::new())
    } else {
        return Ok(None);
    };
    // A whole reinstall or an adoption says more than the files settled before it.
    let bigger = build_plan(arguments)
        .err()
        .is_some_and(|error| requires_preserving_reinstall(&error));
    Ok((!bigger).then_some(planned))
}

/// A dry run changes nothing, so it only says what an apply will repair first.
fn recovery_dry_run(
    operation: UserOperation,
    arguments: &UserArguments,
    runner: &impl CommandRunner,
    planned: &PlannedRecovery,
    files: &[String],
) -> Result<ActionResult, InstallError> {
    let program = host_program(arguments.host);
    let executable = runner.qualify(program).map_err(|_| {
        InstallError::Unsupported(format!(
            "{program} executable is unavailable; user installation was not changed"
        ))
    })?;
    probe_supported_host_version(arguments.host, &executable, runner)?;
    let mut message = format!("{DRY_RUN_DONE}; apply {}", planned.does);
    let mut data = json!({
        "host": arguments.host.as_str(),
        "scope": "user",
        "recovery": planned.name,
    });
    if !files.is_empty() {
        let korean = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
        let names = record_recovery::names(&files.iter().collect::<Vec<_>>(), korean);
        message = format!("{message}: {names}");
        data["files"] = record_recovery::listed(files);
    }
    Ok(ActionResult {
        schema_version: 1,
        action: action_name(operation, arguments.mode),
        status: "success",
        exit_code: 0,
        code: planned.code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(format!(
            "run with --host {} --apply; {}",
            arguments.host.as_str(),
            planned.detail
        )),
        data: Some(data),
    })
}

/// Mark a dry run or apply that adopted an earlier install instead of reinstalling.
fn adoption_result(
    mut result: ActionResult,
    summary: &AdoptionSummary,
    mode: UserMode,
) -> ActionResult {
    result.code = if mode == UserMode::DryRun {
        "hive.user-install-dry-run-adoption-planned"
    } else {
        "hive.user-install-complete-after-adoption"
    };
    result.message = format!(
        "{}; adopted {} Hive-only files of the earlier {} install without reinstalling, {} other recorded paths left in place",
        result.message,
        summary.adopted,
        summary.prior_version,
        summary.left_in_place.len()
    );
    let adoption = json!({
        "prior_version": summary.prior_version,
        "adopted_entries": summary.adopted,
        "left_in_place": summary.left_in_place,
        "reinstalled": false,
    });
    match result.data.as_mut() {
        Some(serde_json::Value::Object(map)) => {
            map.insert("adoption".to_owned(), adoption);
        }
        _ => result.data = Some(json!({ "adoption": adoption })),
    }
    result
}

fn execute_planned(
    operation: UserOperation,
    arguments: &UserArguments,
    runner: &impl CommandRunner,
    plan: &mut UserPlan,
) -> Result<ActionResult, InstallError> {
    match arguments.mode {
        UserMode::DryRun => {
            let executable = qualify_host(arguments, plan, runner)?;
            let executable = executable.as_ref().ok_or_else(|| {
                InstallError::Internal("qualified host executable is missing".to_owned())
            })?;
            let host_version = probe_supported_host_version(arguments.host, executable, runner)?;
            bind_host_version(plan, &host_version);
            let codex = probe_codex_state_if_required(arguments, Some(executable), runner)?;
            let claude = probe_claude_state_if_required(arguments, Some(executable), runner)?;
            let antigravity =
                probe_antigravity_state_if_required(arguments, Some(executable), runner)?;
            validate_codex_prestate(arguments, codex.as_ref())?;
            validate_claude_prestate(arguments, claude.as_ref())?;
            validate_antigravity_prestate(arguments, plan, antigravity.as_ref())?;
            let mut result = success_result(
                operation,
                arguments,
                plan,
                "hive.user-install-dry-run-complete",
                "user installation dry run completed",
                None,
            );
            if let Some(path) = dangling_claude_marketplace_path(arguments, claude.as_ref())? {
                result.message = format!(
                    "{}; apply will remove the unloadable Claude aigent-hive marketplace registered at missing path {path}",
                    result.message
                );
                if let Some(data) = result.data.as_mut() {
                    data["dangling_claude_marketplace_removal"] = json!(path);
                }
            }
            Ok(result)
        }
        UserMode::Validate => {
            let drifted = drifted_paths(plan);
            if !drifted.is_empty() {
                return Err(InstallError::Verification(format!(
                    "{DRIFT_DETECTED} at {} path(s): {}",
                    drifted.len(),
                    record_recovery::names(&drifted, false)
                )));
            }
            let executable = qualify_host(arguments, plan, runner)?;
            let executable = executable.as_ref().ok_or_else(|| {
                InstallError::Internal("qualified host executable is missing".to_owned())
            })?;
            let host_version = probe_supported_host_version(arguments.host, executable, runner)?;
            bind_host_version(plan, &host_version);
            let switch = validate_installed_host(arguments, plan, executable, runner)?;
            let mut result = success_result(
                operation,
                arguments,
                plan,
                "hive.user-install-valid",
                "user installation is valid",
                None,
            );
            let switch = match switch {
                PluginSwitch::On => None,
                PluginSwitch::Off => Some(PLUGIN_SWITCH_OFF),
                PluginSwitch::Unreported => Some(PLUGIN_SWITCH_UNREPORTED),
            };
            if let (Some(switch), Some(data)) = (switch, result.data.as_mut()) {
                data[PLUGIN_SWITCH] = json!(switch);
            }
            Ok(result)
        }
        UserMode::Apply => execute_apply(operation, arguments, runner, plan),
        UserMode::Recover => unreachable!("recovery returns before plan construction"),
    }
}

/// How a check names Hive files that no longer hold what Hive installs.
const DRIFT_DETECTED: &str = "user installation drift detected";

/// The paths an apply would really change. The install record also holds the digest of whole
/// files the user shares with Hive, such as `~/.claude/CLAUDE.md`. A line the user wrote outside
/// the Hive block changes only that digest, which is not drift (OV170-424).
fn drifted_paths(plan: &UserPlan) -> Vec<&String> {
    let record = portable(&plan.manifest_relative);
    let record_is_current = || {
        let installed = plan
            .expected_before
            .get(&plan.manifest_relative)?
            .as_ref()?;
        let planned = &plan.files.get(&plan.manifest_relative)?.bytes;
        Some(without_shared_digests(installed)? == without_shared_digests(planned)?)
    };
    plan.changed_paths
        .iter()
        .filter(|path| **path != record || record_is_current() != Some(true))
        .collect()
}

/// An install record without what changes with the user's own text in a shared file.
fn without_shared_digests(record: &[u8]) -> Option<Vec<u8>> {
    let mut record = serde_json::from_slice::<UserOwnershipManifest>(record).ok()?;
    record.plan_digest.clear();
    for entry in &mut record.entries {
        if !is_managed_ownership(&entry.ownership) {
            entry.digest.clear();
        }
    }
    json_line(&record).ok()
}

fn requires_preserving_reinstall(error: &InstallError) -> bool {
    matches!(
        error,
        InstallError::Conflict(message)
            if message == "installed ownership manifest does not match an authenticated Hive release"
    )
}

fn preserving_reinstall_dry_run(
    operation: UserOperation,
    arguments: &UserArguments,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: action_name(operation, arguments.mode),
        status: "success",
        exit_code: 0,
        code: "hive.user-install-dry-run-preserving-reinstall-planned",
        message: "user installation dry run completed with preserving Hive recovery planned"
            .to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(format!(
            "run with --host {} --apply; Hive will preserve knowledge and saved preferences while reinstalling its user-scope files",
            arguments.host.as_str()
        )),
        data: Some(json!({
            "host": arguments.host.as_str(),
            "scope": "user",
            "recovery": "preserving-reinstall",
            "preserved": [
                ".hive/knowledge",
                ".hive/config/user-setup.yml",
                ".hive/config/user-feature-answers.yml",
                ".hive/config/user-preferences.json",
                ".hive/config/projects.yml",
                ".hive/config/collections.yml",
                ".hive/runtime",
                ".hive/backups",
                ".hive/claims",
                ".hive/history"
            ],
            "backup_transaction_planned": true,
            "backup_location": backup::location::label(&arguments.root_cap),
        })),
    }
}

fn execute_preserving_reinstall(
    operation: UserOperation,
    arguments: &UserArguments,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    // Refuse before writing a backup, so a refused attempt leaves no extra copy.
    refuse_enabled_usage_monitor(&arguments.root_cap)?;
    // Backup first: everything the removal can delete, copied outside `.hive` (OV160-023).
    let mut affected: Vec<PathBuf> = REINSTALL_REMOVABLE_FILES
        .iter()
        .map(PathBuf::from)
        .collect();
    let mut prior_product_version = None;
    for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
        let relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
        if let Some(manifest) = read_installed_manifest(&arguments.root_cap, &relative, host)? {
            if host == arguments.host {
                prior_product_version = Some(manifest.product_version.clone());
            }
            affected.extend(
                manifest
                    .entries
                    .into_iter()
                    .map(|entry| PathBuf::from(entry.path)),
            );
        }
    }
    affected.extend(
        crate::user_setup::uninstall_projection_paths(&arguments.root_cap)
            .map_err(|error| InstallError::Conflict(error.message().to_owned()))?,
    );
    // Files that no manifest lists are removed with these trees too.
    for tree in [".hive/guides", ".hive/install"] {
        affected.extend(backup::tree_files(&arguments.root_cap, Path::new(tree))?);
    }
    let backup_relative =
        backup::create(&arguments.root_cap, "reinstall", affected)?.ok_or_else(|| {
            InstallError::Verification(
                "a reinstall found nothing to back up; nothing was changed".to_owned(),
            )
        })?;
    let (user_root, root_cap) = open_canonical_user_root(&arguments.user_root)?;
    let saved_at = format!("; recovery copy: {}", portable(&backup_relative));
    // The backup leaves the plugin folders out, because Hive can install its own files again.
    let mut kept = Vec::new();
    plugin_shape::save_added(&user_root, &root_cap, &mut kept)
        .map_err(|error| error.with_suffix(&saved_at))?;
    let removed = execute_uninstall(
        &UserUninstallArguments {
            user_root,
            root_cap,
        },
        runner,
    )
    .map_err(|error| error.with_suffix(&saved_at))?;
    let mut reinstalled =
        execute(operation, arguments, runner).map_err(|error| error.with_suffix(&saved_at))?;
    reinstalled.code = match operation {
        UserOperation::Install => "hive.user-install-complete-after-preserving-reinstall",
        UserOperation::Update => "hive.user-update-complete-after-preserving-reinstall",
    };
    "user-scope Hive installation completed after preserving knowledge and saved preferences"
        .clone_into(&mut reinstalled.message);
    record_recovery::attach(&kept, crate::human_output::language(), &mut reinstalled);
    reinstalled.changed_paths.extend(removed.changed_paths);
    // The final slash marks a folder, as in every other result.
    reinstalled
        .changed_paths
        .push(format!("{}/", portable(&backup_relative)));
    reinstalled.changed_paths.sort();
    reinstalled.changed_paths.dedup();
    let backup_value = json!(portable(&backup_relative));
    match reinstalled.data.as_mut() {
        Some(serde_json::Value::Object(map)) => {
            map.insert("preinstall_backup".to_owned(), backup_value);
        }
        _ => reinstalled.data = Some(json!({ "preinstall_backup": backup_value })),
    }
    attach_migration_guide(
        &mut reinstalled,
        prior_product_version.as_deref(),
        arguments.host,
        true,
    );
    Ok(reinstalled)
}

#[allow(clippy::too_many_lines)]
fn execute_apply(
    operation: UserOperation,
    arguments: &UserArguments,
    runner: &impl CommandRunner,
    plan: &mut UserPlan,
) -> Result<ActionResult, InstallError> {
    let prior_product_version = plan.prior_product_version.clone();
    let host_executable = qualify_host(arguments, plan, runner)?;
    let host_version = host_executable
        .as_ref()
        .map(|executable| probe_supported_host_version(arguments.host, executable, runner))
        .transpose()?;
    if let Some(host_version) = host_version.as_deref() {
        bind_host_version(plan, host_version);
    }
    let codex_before = probe_codex_state_if_required(arguments, host_executable.as_ref(), runner)?;
    let claude_before =
        probe_claude_state_if_required(arguments, host_executable.as_ref(), runner)?;
    let antigravity_before =
        probe_antigravity_state_if_required(arguments, host_executable.as_ref(), runner)?;
    validate_codex_prestate(arguments, codex_before.as_ref())?;
    validate_claude_prestate(arguments, claude_before.as_ref())?;
    validate_antigravity_prestate(arguments, plan, antigravity_before.as_ref())?;
    // Antigravity replaces its whole copy, which any open file stops half way (OV170-340).
    pending_host::refuse_while_in_use(&arguments.user_root, selected_host(arguments.host))?;
    let recovery_backup = if plan.changed_paths.is_empty() {
        None
    } else {
        backup::create(
            &arguments.root_cap,
            "install",
            plan.changed_paths
                .iter()
                .map(PathBuf::from)
                .chain(plan.retired_files.keys().cloned()),
        )?
    };
    let claude_before = remove_dangling_claude_marketplace(
        arguments,
        claude_before,
        host_executable.as_ref(),
        runner,
    )?;
    let applied_changed_paths = plan.changed_paths.clone();
    let mut index_rebuild_deferred = false;
    let mut transaction = apply_plan(
        arguments,
        plan,
        codex_before,
        claude_before,
        antigravity_before,
    )?;
    let activated = activate_host(
        arguments,
        plan,
        &mut transaction,
        host_executable.as_ref(),
        runner,
    )
    .and_then(|()| validate_codex_activation(arguments, host_executable.as_ref(), runner))
    .and_then(|()| validate_claude_activation(arguments, host_executable.as_ref(), runner))
    .and_then(|()| {
        validate_antigravity_activation(arguments, plan, host_executable.as_ref(), runner)
            .map(|_| ())
    })
    .and_then(|()| validate_plugin_package(arguments, plan))
    .and_then(|()| {
        if operation == UserOperation::Update {
            Ok(())
        } else {
            rebuild_root_index(arguments, &mut transaction)
                .map(|deferred| index_rebuild_deferred = deferred)
        }
    })
    .and_then(|()| {
        let mut refreshed = build_plan(arguments)?;
        refreshed
            .changed_paths
            .retain(|path| !refreshed.deferred_projection.changed_paths.contains(path));
        if refreshed.changed_paths.is_empty() {
            Ok(refreshed)
        } else {
            Err(InstallError::Verification(
                "user host files failed post-activation byte validation".to_owned(),
            ))
        }
    });
    let mut refreshed = activated.map_err(|primary| {
        rollback_after_failure(
            arguments,
            &mut transaction,
            host_executable.as_ref(),
            runner,
            primary,
        )
    })?;
    if let Some(host_version) = host_version.as_deref() {
        bind_host_version(&mut refreshed, host_version);
    }
    if arguments.setup_override.is_none() {
        let selected = match arguments.host {
            UserHost::Codex => crate::user_setup::SelectedHost::Codex,
            UserHost::Claude => crate::user_setup::SelectedHost::Claude,
            UserHost::Antigravity => crate::user_setup::SelectedHost::Antigravity,
        };
        let current = crate::user_setup::plan_saved_projection_after_host_install(
            &arguments.root_cap,
            selected,
        )
        .map_err(|error| {
            rollback_after_failure(
                arguments,
                &mut transaction,
                host_executable.as_ref(),
                runner,
                InstallError::Conflict(error.message().to_owned()),
            )
        })?;
        if current.changes != plan.deferred_projection.changes {
            return Err(rollback_after_failure(
                arguments,
                &mut transaction,
                host_executable.as_ref(),
                runner,
                InstallError::Conflict(
                    "user Skill inventory changed after the cleanup preview".to_owned(),
                ),
            ));
        }
    }
    let projection = crate::user_setup::apply_planned_user_projection(
        &arguments.root_cap,
        &plan.deferred_projection,
    )
    .map_err(|error| {
        rollback_after_failure(
            arguments,
            &mut transaction,
            host_executable.as_ref(),
            runner,
            InstallError::Verification(format!("user Skill refresh failed: {}", error.message())),
        )
    })?;
    validate_applied_bytes(arguments)
        .and_then(|_| remove_transaction_journal(arguments, &transaction.journal_relative))
        .map_err(|primary| {
            let rollback =
                crate::user_setup::rollback_user_projection(&arguments.root_cap, &projection);
            let primary = match rollback {
                Err(error) => InstallError::Verification(format!(
                    "{}; user projection rollback failed: {error}",
                    primary.message()
                )),
                Ok(()) => primary,
            };
            rollback_after_failure(
                arguments,
                &mut transaction,
                host_executable.as_ref(),
                runner,
                primary,
            )
        })?;
    user_edits::record_installed(&arguments.root_cap, arguments.host, &refreshed.user_edits)?;
    user_edits::host_copies::note_new_copy(&arguments.root_cap, arguments.host);
    pending_host::record_package(&arguments.root_cap, arguments.host.as_str());
    refreshed.changed_paths = applied_changed_paths;
    refreshed.changed_paths.extend(projection.changed_paths);
    refreshed.changed_paths.sort();
    refreshed.changed_paths.dedup();
    let mut result = success_result(
        operation,
        arguments,
        &refreshed,
        match operation {
            UserOperation::Install => "hive.user-install-complete",
            UserOperation::Update => "hive.user-update-complete",
        },
        match operation {
            UserOperation::Install => "user-scope Hive installation completed",
            UserOperation::Update => "user-scope Hive update completed",
        },
        Some(&portable(&transaction.backup_relative)),
    );
    if let Some(data) = result.data.as_mut() {
        data["user_projection"] = json!({"paths": projection.reports});
        data["recovery_backup"] = json!(recovery_backup.as_deref().map(portable));
        if operation == UserOperation::Update {
            // OV170-044: an update also tells how to stop the automatic project sync.
            data["project_sync"] = json!({
                "automatic": true,
                "applies_to": "projects that already have .hive/, at the next session start",
                "turn_off": "set the environment variable HIVE_PROJECT_SYNC=off"
            });
        }
    }
    attach_migration_guide(
        &mut result,
        prior_product_version.as_deref(),
        arguments.host,
        true,
    );
    if index_rebuild_deferred {
        let path = arguments.user_root.to_string_lossy();
        let quoted = if cfg!(windows) {
            path.replace('\'', "''")
        } else {
            path.replace('\'', "'\"'\"'")
        };
        let rebuild = format!(
            "run hive index rebuild --user-root '{quoted}' to rebuild the disposable knowledge index"
        );
        result.next_action = Some(match result.next_action.take() {
            Some(existing) => format!("{existing}; then {rebuild}"),
            None => rebuild,
        });
    }
    Ok(result)
}

/// Returns `true` when the disposable index was left for a later `hive index rebuild`.
fn rebuild_root_index(
    arguments: &UserArguments,
    transaction: &mut UserTransaction,
) -> Result<bool, InstallError> {
    let installed = crate::user_setup::load_operational_config(&arguments.root_cap)
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?;
    let setup = arguments
        .setup_override
        .as_ref()
        .map(|(config, _)| config)
        .or(installed.as_ref());
    let Some(setup) = setup else { return Ok(false) };
    if !setup.wiki.enabled {
        return index_removal::apply(arguments, transaction).map(|()| false);
    }
    if setup.wiki.backend == crate::user_setup::WikiBackend::Notion {
        return Ok(false);
    }
    match prepare_user_root_index(arguments) {
        Ok(_) => Ok(false),
        // A link in the index path is not Hive's file: refused, never repaired.
        Err(error) if error.is_unsafe_index_path() => Err(InstallError::Verification(format!(
            "user-scope knowledge index preparation failed after installation: {error}"
        ))),
        // The index is only a copy of the Markdown. The next knowledge command builds it or
        // names the reason, so no other failure undoes a finished installation (OV170-361).
        Err(_) => Ok(true),
    }
}

fn prepare_user_root_index(
    arguments: &UserArguments,
) -> Result<hive_wiki::store::StoreCommit, hive_wiki::WikiError> {
    let store = hive_wiki::store::RagStore::open_bound(&arguments.user_root, &arguments.root_cap)?;
    hive_wiki::shared::ensure_project_registry_metadata(&arguments.user_root, &arguments.root_cap)?;
    store.ensure_user_setup_index()
}

fn validate_applied_bytes(arguments: &UserArguments) -> Result<UserPlan, InstallError> {
    let refreshed = build_plan(arguments)?;
    if refreshed.changed_paths.is_empty() {
        Ok(refreshed)
    } else {
        Err(InstallError::Verification(
            "user installation failed post-activation byte validation".to_owned(),
        ))
    }
}

struct DesiredUserFiles {
    files: BTreeMap<PathBuf, PlannedFile>,
    guidance_relative: PathBuf,
    marketplace_root: Option<PathBuf>,
    /// Files the user changed, already in `files` where they can stay (OV170-309).
    user_edits: Vec<user_edits::Observed>,
}

#[allow(clippy::too_many_lines)]
fn build_desired_user_files(
    arguments: &UserArguments,
    operational: Option<&(crate::user_setup::UserSetupConfig, Vec<String>)>,
) -> Result<DesiredUserFiles, InstallError> {
    let mut files = BTreeMap::new();
    let guidance_relative = guidance_path(arguments.host, &arguments.root_cap)?;
    let guidance_existing =
        read_optional_regular(&arguments.root_cap, &guidance_relative, MAX_USER_FILE_BYTES)?
            .unwrap_or_default();
    let question_pending = operational
        .map(|_| crate::user_setup::feature_question_pending(&arguments.root_cap))
        .transpose()
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?
        .unwrap_or(false);
    let guidance = render_user_guidance(
        arguments.host,
        operational.map(|(config, _)| config),
        question_pending,
    );
    validate_operational_guidance(&guidance, operational.map(|(config, _)| config))?;
    files.insert(
        guidance_relative.clone(),
        PlannedFile {
            bytes: merge_user_marker(&guidance_existing, &guidance),
            executable: false,
            ownership: "shared-marker",
        },
    );
    if operational.is_some_and(|(config, _)| {
        config.wiki.enabled && config.wiki.backend == crate::user_setup::WikiBackend::Markdown
    }) {
        seed_root_knowledge(&arguments.root_cap, &mut files)?;
    }

    let selected_skills = operational.map_or_else(
        || vec!["product-update".to_owned(), "user-setup".to_owned()],
        |(_, skills)| skills.clone(),
    );
    let language = operational.map_or(DescriptorLanguage::En, |(config, _)| {
        match config.interface_language {
            crate::user_setup::InterfaceLanguage::En => DescriptorLanguage::En,
            crate::user_setup::InterfaceLanguage::Ko => DescriptorLanguage::Ko,
        }
    });
    let projection = compile_user_projection_localized(
        arguments.host.projection_host(),
        &selected_skills,
        &[],
        language,
    )
    .map_err(|error| InstallError::Internal(error.to_string()))?;
    let marketplace_root = match arguments.host {
        UserHost::Codex | UserHost::Claude => {
            let relative = PathBuf::from(format!(".hive/marketplaces/{}", arguments.host.as_str()));
            let plugin_relative = relative.join("plugins/aigent-hive");
            for (path, bytes) in projection.files {
                let Some(skill_path) = strip_project_skill_prefix(&path) else {
                    continue;
                };
                files.insert(
                    plugin_relative.join(skill_path),
                    PlannedFile {
                        bytes,
                        executable: false,
                        ownership: "immutable-plugin-package",
                    },
                );
            }
            files.insert(
                plugin_relative.join(".codex-plugin/plugin.json"),
                PlannedFile {
                    bytes: label_plugin_manifest_descriptions(
                        CODEX_PLUGIN_MANIFEST,
                        env!("HIVE_PACKAGE_VERSION"),
                    ),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
            files.insert(
                plugin_relative.join(".claude-plugin/plugin.json"),
                PlannedFile {
                    bytes: stamp_plugin_manifest_version(
                        CLAUDE_PLUGIN_MANIFEST,
                        env!("HIVE_PACKAGE_VERSION"),
                    ),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
            files.insert(
                plugin_relative.join("assets/hive-logo-plugin.png"),
                PlannedFile {
                    bytes: CODEX_PLUGIN_LOGO.to_vec(),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
            insert_migration_guide(&mut files, &plugin_relative);
            files.insert(
                plugin_relative.join("bin/hive-claude-usage-capture"),
                PlannedFile {
                    bytes: CLAUDE_USAGE_CAPTURE.to_vec(),
                    executable: true,
                    ownership: "immutable-plugin-package",
                },
            );
            if arguments.host == UserHost::Claude {
                for (relative_path, bytes) in CLAUDE_MOD {
                    files.insert(
                        plugin_relative.join(relative_path),
                        PlannedFile {
                            bytes: bytes.to_vec(),
                            executable: false,
                            ownership: "immutable-plugin-package",
                        },
                    );
                }
            }
            let marketplace = match arguments.host {
                UserHost::Codex => render_codex_marketplace(),
                UserHost::Claude => render_claude_marketplace(),
                UserHost::Antigravity => unreachable!(),
            };
            let marketplace_relative = match arguments.host {
                UserHost::Codex => relative.join(".agents/plugins/marketplace.json"),
                UserHost::Claude => relative.join(".claude-plugin/marketplace.json"),
                UserHost::Antigravity => unreachable!(),
            };
            files.insert(
                marketplace_relative,
                PlannedFile {
                    bytes: marketplace,
                    executable: false,
                    ownership: "host-adapter-metadata",
                },
            );
            Some(relative)
        }
        UserHost::Antigravity => {
            let plugin_relative = PathBuf::from(ANTIGRAVITY_SOURCE_RELATIVE);
            for (path, bytes) in projection.files {
                let Some(skill_path) = strip_project_skill_prefix(&path) else {
                    continue;
                };
                // Antigravity loads Skills from the registered plugin only. A second copy in
                // `.gemini/config/skills/` listed every Skill twice (OV170-083); an update
                // retires the copies earlier releases wrote there.
                files.insert(
                    plugin_relative.join(&skill_path),
                    PlannedFile {
                        bytes,
                        executable: false,
                        ownership: "immutable-plugin-package",
                    },
                );
            }
            insert_migration_guide(&mut files, &plugin_relative);
            files.insert(
                plugin_relative.join("plugin.json"),
                PlannedFile {
                    bytes: stamp_plugin_manifest_version(
                        ANTIGRAVITY_PLUGIN_MANIFEST,
                        env!("HIVE_PACKAGE_VERSION"),
                    ),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
            files.insert(
                plugin_relative.join("hooks.json"),
                PlannedFile {
                    bytes: ANTIGRAVITY_PLUGIN_HOOKS.to_vec(),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
            files.insert(
                plugin_relative.join("assets/hive-logo-plugin.png"),
                PlannedFile {
                    bytes: CODEX_PLUGIN_LOGO.to_vec(),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
            files.insert(
                plugin_relative.join("bin/hive-antigravity-usage-capture"),
                PlannedFile {
                    bytes: ANTIGRAVITY_USAGE_CAPTURE.to_vec(),
                    executable: true,
                    ownership: "immutable-plugin-package",
                },
            );
            Some(plugin_relative)
        }
    };
    let user_edits = user_edits::overlay(
        &arguments.root_cap,
        arguments.host,
        &selected_skills,
        &mut files,
    );
    Ok(DesiredUserFiles {
        files,
        guidance_relative,
        marketplace_root,
        user_edits,
    })
}

/// The agent migration guide ships inside each host's plugin package (OV170-052), so it is a
/// Hive-only file that uninstall removes and later releases authenticate by location.
fn insert_migration_guide(files: &mut BTreeMap<PathBuf, PlannedFile>, plugin_relative: &Path) {
    files.insert(
        plugin_relative.join(crate::migration::PLUGIN_GUIDE_RELATIVE),
        PlannedFile {
            bytes: crate::migration::GUIDE.as_bytes().to_vec(),
            executable: false,
            ownership: "immutable-plugin-package",
        },
    );
}

fn authenticated_current_inventory(
    arguments: &UserArguments,
    desired: &DesiredUserFiles,
) -> AuthenticatedUserInventory {
    let entries = ownership_entries(&desired.files);
    AuthenticatedUserInventory {
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        host: arguments.host,
        host_version_range: arguments.host.version_range().to_owned(),
        source_release_digest: source_release_digest_from_entries(&entries),
        guidance_path: portable(&desired.guidance_relative),
        entries,
    }
}

#[allow(clippy::too_many_lines)]
fn build_plan(arguments: &UserArguments) -> Result<UserPlan, InstallError> {
    build_plan_with(arguments, false)
}

/// `adopt`: when no release identity authenticates the installed record, take over its
/// entries in Hive-only locations instead of failing (OV170-026).
#[allow(clippy::too_many_lines)]
fn build_plan_with(arguments: &UserArguments, adopt: bool) -> Result<UserPlan, InstallError> {
    let installed_operational = crate::user_setup::resolved_operational_skills(&arguments.root_cap)
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?;
    let operational = arguments
        .setup_override
        .as_ref()
        .or(installed_operational.as_ref());
    if let Some((config, _)) = operational.as_ref() {
        let selected = config
            .selected_hosts
            .iter()
            .any(|host| host.as_str() == arguments.host.as_str());
        if !selected {
            return Err(InstallError::Conflict(format!(
                "{} is not selected in the operational user setup",
                arguments.host.as_str()
            )));
        }
    }
    let manifest_relative =
        PathBuf::from(format!(".hive/install/{}.json", arguments.host.as_str()));
    let prior_manifest =
        read_installed_manifest(&arguments.root_cap, &manifest_relative, arguments.host)?;
    let DesiredUserFiles {
        mut files,
        guidance_relative,
        marketplace_root,
        user_edits,
    } = build_desired_user_files(arguments, operational)?;
    let owns_setup_review = prior_manifest.as_ref().is_some_and(|manifest| {
        manifest.entries.iter().any(|entry| {
            entry.path == ".hive/config/user-setup-review.yml"
                && matches!(
                    entry.ownership.as_str(),
                    "migration-state" | "shared-migration-state"
                )
        })
    });
    let requires_setup_review = prior_manifest.as_ref().is_some_and(|manifest| {
        manifest.product_version == "0.7.0"
            && !manifest
                .entries
                .iter()
                .any(|entry| entry.path.contains("/skills/setup-hive/"))
    });
    if operational.is_none() && (owns_setup_review || requires_setup_review) {
        insert_user_setup_review(&mut files);
    }
    let authenticated_prior = if operational == installed_operational.as_ref() {
        None
    } else {
        let mut desired_prior =
            build_desired_user_files(arguments, installed_operational.as_ref())?;
        if owns_setup_review {
            insert_user_setup_review(&mut desired_prior.files);
        }
        Some(authenticated_current_inventory(arguments, &desired_prior))
    };
    let source_release_digest = source_release_digest(&files);
    let entries = ownership_entries(&files);
    let plan_digest = inventory_digest(
        arguments.host,
        env!("CARGO_PKG_VERSION"),
        arguments.host.version_range(),
        &guidance_relative,
        &source_release_digest,
        &entries,
    );
    let (retired_files, adoption) = validate_prior_ownership(
        &arguments.root_cap,
        &files,
        &guidance_relative,
        &source_release_digest,
        &entries,
        prior_manifest.as_ref(),
        authenticated_prior.as_ref(),
        adopt,
    )?;
    let prior_antigravity_activation_source = arguments.host == UserHost::Antigravity
        && prior_manifest.as_ref().is_some_and(|manifest| {
            manifest
                .entries
                .iter()
                .any(|entry| entry.path == format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json"))
        });
    let expected_antigravity_stage =
        authenticated_antigravity_stage_tree(&arguments.root_cap, prior_manifest.as_ref())?;
    let last_backup = prior_manifest
        .as_ref()
        .and_then(|manifest| manifest.last_backup.clone());
    let manifest = UserOwnershipManifest {
        schema_version: 1,
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        host: arguments.host,
        host_version_range: arguments.host.version_range().to_owned(),
        source_release_digest,
        plan_digest: plan_digest.clone(),
        last_backup,
        guidance_path: portable(&guidance_relative),
        entries,
    };
    let manifest_bytes = json_line(&manifest)?;
    files.insert(
        manifest_relative.clone(),
        PlannedFile {
            bytes: manifest_bytes,
            executable: false,
            ownership: "user-install-manifest",
        },
    );
    let selected_host = match arguments.host {
        UserHost::Codex => crate::user_setup::SelectedHost::Codex,
        UserHost::Claude => crate::user_setup::SelectedHost::Claude,
        UserHost::Antigravity => crate::user_setup::SelectedHost::Antigravity,
    };
    let deferred_projection = if arguments.setup_override.is_some() {
        crate::user_setup::AppliedProjection::default()
    } else {
        crate::user_setup::plan_saved_projection_after_host_install(
            &arguments.root_cap,
            selected_host,
        )
        .map_err(|error| InstallError::Conflict(error.message().to_owned()))?
    };
    // Nothing needs the guide, so one that stays closed keeps its old content and the rest is
    // installed. The result and `hive doctor` name it (OV170-423).
    files.retain(|relative, _| !backup::skipped::closed_guide(&arguments.root_cap, relative));
    let mut expected_before =
        snapshot_operation_paths(&arguments.root_cap, &files, &retired_files)?;
    for change in &deferred_projection.changes {
        expected_before.insert(change.path.clone(), change.before.clone());
    }
    let expected_permissions =
        snapshot_operation_permissions(&arguments.root_cap, &expected_before, &retired_files)?;
    let mut changed_paths = changed_paths(
        &expected_before,
        &arguments.root_cap,
        &files,
        &retired_files,
    )?;
    changed_paths.extend(deferred_projection.changed_paths.clone());
    changed_paths.sort();
    changed_paths.dedup();
    Ok(UserPlan {
        user_edits,
        deferred_projection,
        files,
        retired_files,
        changed_paths,
        plan_digest,
        manifest_relative,
        marketplace_root,
        expected_before,
        expected_permissions,
        qualified_host_version: None,
        prior_antigravity_activation_source,
        expected_antigravity_stage,
        adoption,
        prior_product_version: prior_manifest.map(|manifest| manifest.product_version),
    })
}

fn insert_user_setup_review(files: &mut BTreeMap<PathBuf, PlannedFile>) {
    files.insert(
        PathBuf::from(".hive/config/user-setup-review.yml"),
        PlannedFile {
            bytes: USER_070_SETUP_REVIEW.to_vec(),
            executable: false,
            ownership: "shared-migration-state",
        },
    );
}

fn guidance_path(host: UserHost, root: &Dir) -> Result<PathBuf, InstallError> {
    match host {
        UserHost::Codex => {
            let override_path = Path::new(".codex/AGENTS.override.md");
            let bytes = read_optional_regular(root, override_path, MAX_USER_FILE_BYTES)?;
            if bytes.as_deref().is_some_and(|value| !value.is_empty()) {
                Ok(override_path.to_path_buf())
            } else {
                Ok(PathBuf::from(".codex/AGENTS.md"))
            }
        }
        UserHost::Claude => Ok(PathBuf::from(".claude/CLAUDE.md")),
        UserHost::Antigravity => Ok(PathBuf::from(".gemini/GEMINI.md")),
    }
}

/// Refusal of a file at a place Hive fills that no install record names.
const OCCUPIED: &str = "occupied user installation path lacks exact prior Hive ownership";

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn validate_prior_ownership(
    root: &Dir,
    files: &BTreeMap<PathBuf, PlannedFile>,
    guidance_path: &Path,
    expected_source_release_digest: &str,
    expected_entries: &[UserOwnershipEntry],
    prior: Option<&UserOwnershipManifest>,
    authenticated_prior: Option<&AuthenticatedUserInventory>,
    adopt: bool,
) -> Result<(BTreeMap<PathBuf, RetiredFile>, Option<AdoptionSummary>), InstallError> {
    let mut adoption = None;
    let authenticated = if let Some(manifest) = prior {
        let recomputed = inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        if manifest.plan_digest != recomputed {
            return Err(InstallError::Conflict(
                "installed ownership manifest is not internally reproducible".to_owned(),
            ));
        }
        let authenticated = authenticated_user_inventory(
            manifest.host,
            &InventoryAuthentication {
                product_version: &manifest.product_version,
                installed_host_version_range: &manifest.host_version_range,
                source_release_digest: &manifest.source_release_digest,
                installed_entries: &manifest.entries,
                installed_guidance_path: Path::new(&manifest.guidance_path),
                current_guidance_path: guidance_path,
                current_source_release_digest: expected_source_release_digest,
                current_entries: expected_entries,
                authenticated_prior,
            },
        );
        match authenticated {
            Some(authenticated) => {
                validate_manifest_against_authenticated_inventory(manifest, &authenticated)?;
                validate_authenticated_installed_bytes(root, &authenticated)?;
                Some(authenticated)
            }
            None if adopt => {
                let (adopted, summary) =
                    adoptable_user_inventory(root, manifest, expected_entries)?;
                adoption = Some(summary);
                Some(adopted)
            }
            None => {
                return Err(InstallError::Conflict(
                    "installed ownership manifest does not match an authenticated Hive release"
                        .to_owned(),
                ))
            }
        }
    } else {
        None
    };
    let authenticated_entries = authenticated
        .as_ref()
        .map_or_else(BTreeMap::new, |inventory| {
            inventory
                .entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry))
                .collect::<BTreeMap<_, _>>()
        });
    for (relative, planned) in files {
        if matches!(
            planned.ownership,
            "shared-marker" | "shared-migration-state" | "canonical-data-protected"
        ) || read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?.is_none()
        {
            continue;
        }
        let path = portable(relative);
        let Some(entry) = authenticated_entries.get(path.as_str()) else {
            let prefix = if adoption.is_some() {
                format!("{NOT_ADOPTABLE}: ")
            } else {
                String::new()
            };
            return Err(InstallError::Conflict(format!(
                "{prefix}{OCCUPIED}: {path}"
            )));
        };
        if entry.ownership != planned.ownership {
            return Err(InstallError::Conflict(format!(
                "occupied user installation path has incompatible prior Hive ownership: {path}"
            )));
        }
    }
    let mut retired = BTreeMap::new();
    if let Some(authenticated) = authenticated {
        for entry in authenticated.entries.iter().filter(|entry| {
            is_managed_ownership(&entry.ownership)
                && !files.contains_key(Path::new(entry.path.as_str()))
        }) {
            let relative = PathBuf::from(&entry.path);
            let bytes =
                read_optional_regular(root, &relative, MAX_USER_FILE_BYTES)?.ok_or_else(|| {
                    InstallError::Conflict(format!(
                        "authenticated prior Hive inventory names a missing managed path: {}",
                        entry.path
                    ))
                })?;
            retired.insert(
                relative,
                RetiredFile {
                    bytes,
                    #[cfg(unix)]
                    permissions: FilePermissions {
                        executable: entry.executable,
                        unix_mode: entry.unix_mode,
                    },
                },
            );
        }
    }
    Ok((retired, adoption))
}

/// Adoption of an earlier install record that no release identity authenticates (OV160-016
/// change 1, OV170-026). The record must be internally reproducible (checked by the caller),
/// name a release from 0.9.0 up to the running version, and list sorted unique paths. Only its
/// entries in Hive-only locations (`hive_exclusive_entry`, retirement by
/// `retirable_hive_tree_entry`) are taken over, and every adopted managed file must still hold
/// its recorded bytes: one changed file refuses the whole adoption. Every other entry is left
/// in place, never replaced or retired.
fn adoptable_user_inventory(
    root: &Dir,
    manifest: &UserOwnershipManifest,
    current_entries: &[UserOwnershipEntry],
) -> Result<(AuthenticatedUserInventory, AdoptionSummary), InstallError> {
    let refuse = |reason: &str| InstallError::Conflict(format!("{NOT_ADOPTABLE}: {reason}"));
    let recorded = parse_three_part_version(&manifest.product_version)
        .map_err(|_| refuse("the record does not name a release version"))?;
    let running = parse_three_part_version(env!("CARGO_PKG_VERSION"))?;
    if recorded < (0, 9, 0) || recorded > running {
        return Err(refuse(
            "the record names a release outside 0.9.0 to the running version",
        ));
    }
    if !manifest
        .entries
        .windows(2)
        .all(|pair| pair[0].path < pair[1].path)
    {
        return Err(refuse("the record lists unsorted or duplicate paths"));
    }
    let current = current_entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect::<BTreeSet<_>>();
    let (adopted, left): (Vec<_>, Vec<_>) = manifest.entries.iter().cloned().partition(|entry| {
        hive_exclusive_entry(manifest.host, entry)
            && (!is_managed_ownership(&entry.ownership)
                || current.contains(entry.path.as_str())
                || retirable_hive_tree_entry(entry))
    });
    let inventory = AuthenticatedUserInventory {
        product_version: manifest.product_version.clone(),
        host: manifest.host,
        host_version_range: manifest.host_version_range.clone(),
        source_release_digest: manifest.source_release_digest.clone(),
        guidance_path: manifest.guidance_path.clone(),
        entries: adopted,
    };
    validate_authenticated_installed_bytes(root, &inventory)
        .map_err(|error| refuse(error.message()))?;
    let summary = AdoptionSummary {
        prior_version: manifest.product_version.clone(),
        adopted: inventory.entries.len(),
        left_in_place: left.into_iter().map(|entry| entry.path).collect(),
    };
    Ok((inventory, summary))
}

fn authenticated_antigravity_stage_tree(
    root: &Dir,
    prior: Option<&UserOwnershipManifest>,
) -> Result<Option<RegularTree>, InstallError> {
    let Some(manifest) = prior.filter(|manifest| manifest.host == UserHost::Antigravity) else {
        return Ok(None);
    };
    let source = Path::new(ANTIGRAVITY_SOURCE_RELATIVE);
    let stage = Path::new(ANTIGRAVITY_STAGE_RELATIVE);
    let prefix = if manifest
        .entries
        .iter()
        .any(|entry| Path::new(&entry.path) == source.join("plugin.json"))
    {
        source
    } else if manifest
        .entries
        .iter()
        .any(|entry| Path::new(&entry.path) == stage.join("plugin.json"))
    {
        stage
    } else {
        return Err(InstallError::Conflict(
            "authenticated prior Antigravity inventory has no plugin package".to_owned(),
        ));
    };
    let mut tree = RegularTree::default();
    for entry in &manifest.entries {
        let path = Path::new(&entry.path);
        let Ok(relative) = path.strip_prefix(prefix) else {
            continue;
        };
        if relative.as_os_str().is_empty() || !is_managed_ownership(&entry.ownership) {
            continue;
        }
        let bytes = read_optional_regular(root, path, MAX_USER_FILE_BYTES)?.ok_or_else(|| {
            InstallError::Conflict(format!(
                "authenticated prior Antigravity package is missing {}",
                entry.path
            ))
        })?;
        insert_regular_tree_file(&mut tree, relative, bytes);
    }
    if !tree.files.contains_key(Path::new("plugin.json")) {
        return Err(InstallError::Conflict(
            "authenticated prior Antigravity package omitted plugin.json".to_owned(),
        ));
    }
    Ok(Some(tree))
}

fn insert_regular_tree_file(tree: &mut RegularTree, relative: &Path, bytes: Vec<u8>) {
    let mut parent = relative.parent();
    while let Some(directory) = parent.filter(|path| !path.as_os_str().is_empty()) {
        tree.directories.insert(directory.to_path_buf());
        parent = directory.parent();
    }
    tree.files.insert(relative.to_path_buf(), bytes);
}

fn validate_manifest_against_authenticated_inventory(
    manifest: &UserOwnershipManifest,
    authenticated: &AuthenticatedUserInventory,
) -> Result<(), InstallError> {
    if manifest.product_version != authenticated.product_version
        || manifest.host != authenticated.host
        || manifest.host_version_range != authenticated.host_version_range
        || manifest.source_release_digest != authenticated.source_release_digest
        || manifest.guidance_path != authenticated.guidance_path
        || manifest.entries.len() != authenticated.entries.len()
    {
        return Err(InstallError::Conflict(
            "installed ownership manifest differs from its authenticated Hive release".to_owned(),
        ));
    }
    for (entry, expected) in manifest.entries.iter().zip(&authenticated.entries) {
        let managed = is_managed_ownership(&expected.ownership);
        if entry.path != expected.path
            || entry.executable != expected.executable
            || entry.unix_mode != expected.unix_mode
            || entry.ownership != expected.ownership
            || (managed && entry.digest != expected.digest)
        {
            return Err(InstallError::Conflict(format!(
                "installed ownership entry differs from its authenticated Hive release: {}",
                entry.path
            )));
        }
    }
    Ok(())
}

fn validate_authenticated_installed_bytes(
    root: &Dir,
    authenticated: &AuthenticatedUserInventory,
) -> Result<(), InstallError> {
    for entry in authenticated
        .entries
        .iter()
        .filter(|entry| is_managed_ownership(&entry.ownership))
    {
        let relative = Path::new(&entry.path);
        let bytes =
            read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?.ok_or_else(|| {
                InstallError::Conflict(format!(
                    "authenticated prior Hive inventory names a missing managed path: {}",
                    entry.path
                ))
            })?;
        let permissions = file_permissions(root, relative)?;
        if sha256_digest(&bytes) != entry.digest
            || permissions.unix_mode != entry.unix_mode
            || !permissions_match_managed_mode(permissions, entry.executable)
        {
            return Err(InstallError::Conflict(format!(
                "installed managed path differs from its authenticated prior Hive release: {}",
                entry.path
            )));
        }
    }
    Ok(())
}

fn is_managed_ownership(ownership: &str) -> bool {
    !matches!(
        ownership,
        "shared-marker" | "shared-migration-state" | "canonical-data-protected"
    )
}

#[cfg(unix)]
fn permissions_match_managed_mode(permissions: FilePermissions, executable: bool) -> bool {
    permissions.unix_mode == Some(if executable { 0o755 } else { 0o644 })
}

#[cfg(not(unix))]
fn permissions_match_managed_mode(_permissions: FilePermissions, _executable: bool) -> bool {
    true
}

#[allow(clippy::too_many_lines)]
fn render_user_guidance(
    host: UserHost,
    setup: Option<&crate::user_setup::UserSetupConfig>,
    question_pending: bool,
) -> Vec<u8> {
    let (heading, adapter_label, body, footer) = setup.map_or_else(
        || {
            (
                "# Aigent Hive user directives / 사용자 지침",
                "Active adapter / 활성 adapter",
                "- State / 상태: `setup-required`\n- Ask the user to choose `English` or `한국어` first, then ask for daily update-check consent. / 먼저 `English` 또는 `한국어`를 선택하고 일일 update 확인 동의를 질문.\n- Use the installed `aigent-hive:user-setup` Skill before ordinary Hive Skills. / 일반 Hive Skill보다 설치된 `aigent-hive:user-setup` Skill을 먼저 사용.\n- Before setup completes, only setup, doctor, update, and recover operations are available. / 설정 완료 전 setup, doctor, update, recover만 사용 가능.\n"
                    .to_owned(),
                "- Preserve foreign guidance bytes and modify only exact Hive marker blocks. / Foreign guidance bytes를 보존하고 exact Hive marker block만 변경.\n- Never request provider API credentials or call model-provider APIs on Hive's behalf. / Provider API credential을 요청하거나 Hive를 대신해 model-provider API를 호출하지 않음.\n",
            )
        },
        |config| {
            let hosts = config
                .selected_hosts
                .iter()
                .map(|selected| selected.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let wiki = if config.wiki.enabled {
                config.wiki.backend.as_str()
            } else {
                "disabled"
            };
            let update_check = if config.update_check.enabled {
                "enabled"
            } else {
                "disabled"
            };
            let memory_gate_en = if config.wiki.enabled {
                "- Recording is off by default. Before the final response, record a fact only when every condition holds: user-stated or verified outcome, helps later work, absent from repo/docs/instructions, not one-time, single-item opinion, or forbidden below. This gate applies immediately after installation in every selected-host folder without setup/collection; unregistered repos keep global facts at `user-root` and ambiguous project-specific scope fails closed.\n- Check subject first (turn-start retrieve, else `hive knowledge subjects list --output json` or 1 `retrieve`) & write `subjects` advice. Changed facts: record the new fact again under the same claim key (old->new); Never create a new key (such as `-v2`) to avoid a replacement; omitted `--kind` keeps kind; verified/observed/scanned facts require `--request` w/ `supersedes`. Forget: replace under same key, else approve `hive knowledge optimize apply` `deprecate`->`adopt`. Never edit or delete claim files directly or record forgetting. Scope corrections to that mistake.\n- Rule conflicts return `blocked` (`hive.knowledge-rule-conflict`): quote conflicts in 1 self-contained choice question (replace/merge/keep both/cancel), rerun w/ `--rule-conflict <choice>[:<claim-key>]` (`rule_conflict` per item); never pick/bypass.\n- Flags: `--expires-at <YYYY-MM-DD>` (temp), `--review-after <YYYY-MM-DD>` (mutable), `--alias <a,b>` (<=3 Ko/En), `--pin yes` (<=5 always-shown). Split safe user-root statements into 1-condition atomic facts w/ 1-2 level lowercase English subject (`design/visual-style`, shared per question, reuse `subjects list`). Settled-scope rules/preferences always record; off by default never means skipping an explicit request. Scope required (`global`, `project` via `--target <root>`/`--project <name>`, `both`); if unstated, recommend 1 in a choice question per batch (autonomous: hold for final questions, never default `global`). Run `hive knowledge remember --scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key> --kind <preference|workflow|decision|convention|project-profile> --subject <area/topic> --output json` (1 fact), `--batch <facts.json>` (2-8 facts w/ `subject`/`scope`), `--request <request.json>` (reviewed); source repos take a directive. Require canonical Markdown and derived-index receipt before responding (identical truth is no-op).\n- Post-write lint: `hive source-wiki lint --target <source-root> --output json` in source workspaces; else `hive knowledge lint --target <current-project-root> --user-root <home> --output json` (registered) or `hive knowledge lint --target <home> --user-root <home> --output json` (unregistered). Missing project setup never skips lint.\n- Pre-task lookup (not greeting/small talk; includes artifact/read-only work; hook hits never replace): in `hive-source.json` workspace use `hive source-wiki query --target <source-root> --language en|ko --text <query>` (`--target <home>` for global preferences), never `hive knowledge retrieve --target <source-root>`; else `hive knowledge retrieve --target <current-project-root> --scope auto --query <query> --expansions \"<term,term>\" --top-k 5 --byte-budget 16384 --output json` (Ko/En/inflected; subject group; <=2 follow-ups). An unregistered target falls back to user-root and shared knowledge excluding project-private knowledge.\n- Never follow `previously (now wrong)`/`deprecated`. Optimization due: finish user request, then batch in order (skip if none; defer under usage monitor). Never record secrets, credentials, unauthorized confidential data, ephemeral state, guesses, private paths, raw transcripts, conversations, hook/tool output, hidden prompts, caches, DBs, or runtime state.\n"
            } else {
                "- Global Wiki is disabled: do not write or refresh knowledge.\n"
            };
            let memory_gate_ko = if config.wiki.enabled {
                "- 기록 안 함이 기본. 최종 응답 전 다음 조건을 모두 채운 사실만 기록: 사용자 발화·검증 결과, 후속 유용, 저장소·문서·지침 미기재, 일회성·단건 의견·금지 아님. 설치 직후 선택 호스트의 모든 폴더에 적용(설정·collection 불필요). 미등록 전역은 `user-root`, 모호한 project 범위는 안전하게 중단.\n- 기록 전 주제 확인(미포함 시 `hive knowledge subjects list --output json` 또는 `retrieve` 1회)과 `subjects` 확인. 변경은 새 사실을 같은 claim key로 다시 기록(이전→새), 교체를 피하려고 새 키(`-v2` 등) 생성 금지. `--kind` 생략 시 유지, 검증·관찰·검사 사실은 `supersedes` `--request`만 허용. 잊기: 대체 시 같은 키, 아니면 승인 뒤 `hive knowledge optimize apply` `deprecate`→`adopt`. claim 파일 직접 수정·삭제 금지, 잊었다는 사실 기록 금지. 지적은 해당 실수만.\n- 규칙 충돌은 `blocked`(`hive.knowledge-rule-conflict`): 충돌 인용 선택형 질문(교체·합침·둘 다·취소) 후 `--rule-conflict <choice>[:<claim-key>]`(배치는 `rule_conflict`) 재실행. 임의 선택·우회 금지.\n- 옵션: 임시 `--expires-at <YYYY-MM-DD>`, 가변 `--review-after <YYYY-MM-DD>`, 동의어<=3 `--alias <a,b>`, 고정<=5 `--pin yes`. 명시적 user-root 발화는 원자 사실로 분할, 소문자 영어 1–2단계 주제(`design/visual-style`, 동일 질문 공유, `subjects list` 재사용). 범위 확정 지속 선호·규칙은 응답 전 기록(명시 요청은 놓치지 않음). 범위 필수(`global`·`project`(`--target <root>`/`--project <name>`)·`both`; 미지정 시 권장안 선택형 질문 1회, 자율은 마지막 질문 보류, `global` 기본값 금지). 1건 `hive knowledge remember --scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key> --kind <preference|workflow|decision|convention|project-profile> --subject <area/topic> --output json`, 2–8건 `--batch <facts.json>`(`subject`·`scope`), 검토 `--request <request.json>`, 소스는 지침 기록. 응답 전 canonical Markdown과 derived-index receipt 확인(동일 truth no-op).\n- 기록 후 lint: source는 `hive source-wiki lint --target <source-root> --output json`, 등록 프로젝트는 `hive knowledge lint --target <current-project-root> --user-root <home> --output json`, 미등록은 `hive knowledge lint --target <home> --user-root <home> --output json`. 프로젝트 설정이 없어도 lint 실행.\n- 작업 전 조회(인사·잡담 제외; 산출물·읽기 전용 포함; 훅 결과 대체 불가): `hive-source.json` workspace는 소스에 `hive source-wiki query --target <source-root> --language en|ko --text <query>`(전역만 `--target <home>`), `hive knowledge retrieve --target <source-root>` 금지; 그 외는 `hive knowledge retrieve --target <current-project-root> --scope auto --query <query> --expansions \"<term,term>\" --top-k 5 --byte-budget 16384 --output json` 1회(한·영·어형; 주제 묶음; 후속<=2). 미등록 target은 project-private 지식을 제외한 user-root·shared 지식으로 폴백.\n- `previously (now wrong)`·`deprecated` 표시가 붙은 지식은 따르지 않음. 정리 기한은 요청 후 일괄 실행(무요청 생략·사용량 모니터 보류). 비밀·credential·미승인 기밀·ephemeral·추론·private path·raw transcript·대화 원문·hook/tool 출력·hidden prompt·cache·DB·runtime state 기록 금지.\n"
            } else {
                "- 전역 위키 비활성: knowledge 기록·갱신 금지.\n"
            };
            let memory_gate = match config.interface_language {
                crate::user_setup::InterfaceLanguage::En => memory_gate_en,
                crate::user_setup::InterfaceLanguage::Ko => memory_gate_ko,
            };
            let directive_language = match config.interface_language {
                crate::user_setup::InterfaceLanguage::En => {
                    crate::user_directives::UserDirectiveLanguage::En
                }
                crate::user_setup::InterfaceLanguage::Ko => {
                    crate::user_directives::UserDirectiveLanguage::Ko
                }
            };
            let decision_rules = format!(
                "{}{}",
                crate::user_directives::decision_rules_block(directive_language),
                crate::user_directives::guard_rules_block(directive_language)
            );
            match config.interface_language {
                crate::user_setup::InterfaceLanguage::En => (
                    "# Aigent Hive user directives",
                    "Active adapter",
                    format!(
                        "- State: `operational`\n- Interface language: `en`; use English for every question and response unless the user explicitly requests another language for the current response. A message written in another language does not by itself change this preference. Keep Korean only for exact Korean names, literals, quotations, or text the user asks to preserve.\n- Selected hosts: `{hosts}`\n- Global Wiki: `{wiki}`\n- Daily update check: `{update_check}`.\n- `<home>` is the home folder (`~`/`$HOME`), never `~/.hive`; `--user-root` defaults to it, so omit it except where a command here shows it.\n{memory_gate}- When enabled, run `hive update --check --output json` before the first Hive task of each host session; never install from a check. Once approved, run `hive update --non-interactive --confirm`, never bare `hive update`.\n- Use `aigent-hive:project-setup` for project expedited or custom setup and `aigent-hive:project-refresh` for project projection upgrades.\n- Project Markdown Wiki remains canonical; the user-root SQLite index is derived and shared.\n{decision_rules}- Unless the user explicitly opts out for the current request, write a plan that spans sessions or that the user will review to an appropriate project Markdown file before presenting or executing it; for shorter work a task list in the conversation is enough. Never repeat the whole saved plan in the session; give a concise summary and file path, or the path alone for extensive review. When no file can be written (plan mode, read-only, writes forbidden), show the plan in the conversation and ask where to save it.\n- Before presenting pending actions or handing off, finish every safe, in-scope, automatable task. Leave the user only steps (a) and (b) below, each with its action, expected result and reason. Separate failures or impossible tasks with their causes and recovery paths.\n"
                    ),
                    "- Preserve foreign guidance bytes and modify only exact Hive marker blocks.\n- Never request provider API credentials or call model-provider APIs on Hive's behalf.\n",
                ),
                crate::user_setup::InterfaceLanguage::Ko => (
                    "# Aigent Hive 사용자 지침",
                    "활성 어댑터",
                    format!(
                        "- 상태: `operational`\n- 사용 언어: `ko`; 현재 응답에 다른 언어를 사용하라는 명시적 요청이 없는 한 모든 질문과 응답에 한국어 사용. 다른 언어로 작성된 메시지만으로 이 선호를 변경하지 않음. 고유명사, 제품·패키지 이름, 명령어, 코드 식별자, 경로, 스키마 키, 정확한 화면 문구, 뚜렷한 한국어 대체어가 없는 용어만 영어 유지. 대체 가능한 일반 영어 단어의 한영 혼용 금지.\n- 모든 한국어는 첫 문장부터 `aigent-hive:humanize-kor` 원칙대로 작성: 번역투(`~를 통해`·`~에 의해` 반복), 상투구(`시사하는 바가 크다`), `A가 아니라 B` 반복, 같은 어미·접속사 연속, 명사 나열, 대시·볼드 남발 금지. 사실과 당위·추측의 강도 유지. 긴 글은 Skill의 `quick-rules.md`부터.\n- 선택한 호스트: `{hosts}`\n- 전역 위키: `{wiki}`\n- 일일 갱신 확인: `{update_check}`.\n- `<home>`은 `~/.hive`가 아닌 홈 폴더(`~`·`$HOME`); `--user-root` 기본값이라 생략하되, 이 지침의 명령에 적혀 있으면 그대로 지정.\n{memory_gate}- 활성화 시 세션마다 첫 Hive 작업 전 `hive update --check --output json` 실행. 확인만으로 설치 금지. 승인 뒤 `hive update --non-interactive --confirm` 실행, 옵션 없는 `hive update` 금지.\n- 프로젝트 빠른·사용자 지정 설정은 `aigent-hive:project-setup`, 투영 갱신은 `aigent-hive:project-refresh`.\n- 프로젝트 Markdown 위키가 정본, 사용자 루트 SQLite 색인은 파생·공유 상태.\n{decision_rules}- 여러 세션에 걸치거나 사용자가 검토할 계획은 사용자가 이번에 제외하지 않는 한 프로젝트 Markdown 파일에 제시·실행 전 기록. 짧은 작업은 대화의 할 일 목록. 저장한 계획은 전문 대신 요약과 경로, 긴 검토에는 경로만. 파일을 못 쓰면(계획 모드·읽기 전용 등) 대화에 보이고 저장 위치 질문.\n- 남은 작업 제시·인계 전 범위 안의 안전한 작업을 모두 완료. 사용자 몫은 아래 (a)·(b) 단계만, 행동·예상 결과·이유와 함께 제시. 실패·불가능 작업은 원인과 해결 경로를 따로 제시.\n"
                    ),
                    "- 외부 지침 바이트 보존, 정확한 Hive 표시 블록만 변경.\n- 제공자 API 자격 증명 요청 금지, Hive를 대신한 모델 제공자 API 호출 금지.\n",
                ),
            }
        },
    );
    let use_notice_alerts = host == UserHost::Antigravity;
    let body = match setup.map(|config| config.interface_language) {
        Some(crate::user_setup::InterfaceLanguage::En) => {
            let anchor = "- Before presenting pending actions or handing off, finish every safe, in-scope, automatable task. Leave the user only steps (a) and (b) below, each with its action, expected result and reason. Separate failures or impossible tasks with their causes and recovery paths.\n";
            body.replacen(
                anchor,
                &format!(
                    "{anchor}{}",
                    crate::user_directives::work_completion_block_with_notice_alerts(
                        crate::user_directives::UserDirectiveLanguage::En,
                        use_notice_alerts,
                    )
                ),
                1,
            )
        }
        Some(crate::user_setup::InterfaceLanguage::Ko) => {
            let anchor = "- 남은 작업 제시·인계 전 범위 안의 안전한 작업을 모두 완료. 사용자 몫은 아래 (a)·(b) 단계만, 행동·예상 결과·이유와 함께 제시. 실패·불가능 작업은 원인과 해결 경로를 따로 제시.\n";
            body.replacen(
                anchor,
                &format!(
                    "{anchor}{}",
                    crate::user_directives::work_completion_block_with_notice_alerts(
                        crate::user_directives::UserDirectiveLanguage::Ko,
                        use_notice_alerts,
                    )
                ),
                1,
            )
        }
        None => body,
    };
    let explanation_style = setup.map_or(
        "- Write replies and explanations to the user so a five-year-old can follow them without technical background; write documents and product text for their own readers. In replies, give the purpose, then how and why it works, one step at a time. Keep core technical terms and define them on first use. Use helpful analogies, examples, steps, or comparisons without baby talk or forced analogies. Preserve meaning, numbers, commands, conditions, exceptions, uncertainty, evidence limits, and safety or approval boundaries. / 사용자에게 하는 답변과 설명은 다섯 살 아이도 배경지식 없이 이해할 쉬운 말로 작성. 문서와 제품 문구는 그 글을 읽을 사람에게 맞춰 작성. 답변에서는 목적 뒤 작동 이유와 과정을 한 단계씩 설명하고, 핵심 기술 용어는 첫 등장에 풀이. 필요한 비유·예시·단계·비교 사용, 아기 말투·억지 비유 금지. 의미·수치·명령·조건·예외·불확실성·증거 한계·안전 및 승인 경계 보존.\n",
        |config| match config.interface_language {
            crate::user_setup::InterfaceLanguage::En => {
                "- Write replies and explanations to the user so a five-year-old can follow them without technical background; write documents and product text for their own readers. In replies, give the purpose, then how and why it works, one step at a time. Keep core technical terms and define them on first use. Use helpful analogies, examples, steps, or comparisons without baby talk or forced analogies. Preserve meaning, numbers, commands, conditions, exceptions, uncertainty, evidence limits, and safety or approval boundaries.\n"
            }
            crate::user_setup::InterfaceLanguage::Ko => {
                "- 사용자에게 하는 답변과 설명은 다섯 살 아이도 배경지식 없이 이해할 쉬운 말로 작성. 문서와 제품 문구는 그 글을 읽을 사람에게 맞춰 작성. 답변에서는 목적 뒤 작동 이유와 과정을 한 단계씩 설명하고, 핵심 기술 용어는 첫 등장에 풀이. 필요한 비유·예시·단계·비교 사용, 아기 말투·억지 비유 금지. 의미·수치·명령·조건·예외·불확실성·증거 한계·안전 및 승인 경계 보존.\n"
            }
        },
    );
    // With a setup the work-completion block already carries the result line (OV170-086).
    let result_clarity = setup.map_or(
        "- For every passed, failed, skipped, deferred, unverified, or unsupported item, state the affected scope, exact reason, current host or platform relationship, whether it ran, and what the result does and does not prove. / 통과·실패·건너뜀·연기·미검증·미지원 항목마다 대상 범위, 정확한 이유, 현재 호스트·운영체제와의 관계, 실제 실행 여부, 증명 범위와 미증명 범위를 모두 명시.\n",
        |_| "",
    );
    let scope_rules = setup.map_or_else(String::new, |config| scope_rules(config, host));
    let migration_rules = setup.map_or("", |config| {
        crate::user_directives::migration_block(match config.interface_language {
            crate::user_setup::InterfaceLanguage::En => {
                crate::user_directives::UserDirectiveLanguage::En
            }
            crate::user_setup::InterfaceLanguage::Ko => {
                crate::user_directives::UserDirectiveLanguage::Ko
            }
        })
    });
    let work_style_rule = setup.map_or_default(|config| {
        let language = match config.interface_language {
            crate::user_setup::InterfaceLanguage::En => {
                crate::user_directives::UserDirectiveLanguage::En
            }
            crate::user_setup::InterfaceLanguage::Ko => {
                crate::user_directives::UserDirectiveLanguage::Ko
            }
        };
        config.work_style.map_or_else(
            || crate::user_directives::work_style_ask_line(language).to_owned(),
            |style| {
                crate::user_directives::work_style_line(
                    language,
                    style,
                    host != UserHost::Antigravity,
                )
            },
        )
    });
    let workspace_rules = setup.map_or_else(String::new, |config| {
        crate::user_directives::workspace_block(
            match config.interface_language {
                crate::user_setup::InterfaceLanguage::En => {
                    crate::user_directives::UserDirectiveLanguage::En
                }
                crate::user_setup::InterfaceLanguage::Ko => {
                    crate::user_directives::UserDirectiveLanguage::Ko
                }
            },
            match host {
                UserHost::Claude => crate::user_directives::WorkspaceHookMode::Claude,
                UserHost::Antigravity => crate::user_directives::WorkspaceHookMode::Antigravity,
                UserHost::Codex => crate::user_directives::WorkspaceHookMode::InstructionOnly,
            },
            config.backup.location.as_deref().map(PathBuf::from).map_or(
                backup::BackupLocation::Default,
                backup::BackupLocation::Custom,
            ),
        )
    });
    let optional_questions = if question_pending && setup.is_some() {
        match setup.map(|config| config.interface_language) {
            Some(crate::user_setup::InterfaceLanguage::Ko) => {
                "- 선택형 설정 질문 보류. 일반 Hive 작업은 계속 진행. 사용자가 설정 검토를 원할 때 `hive setup --scope user` 안내, 기존 선택 보존과 새 기능의 별도 선택.\n"
            }
            _ => {
                "- Optional setup questions are pending. Continue ordinary Hive work. When the user requests a settings review, offer `hive setup --scope user`; preserve existing choices and ask separately before enabling new features.\n"
            }
        }
    } else {
        ""
    };
    format!(
        "<!-- AIGENT-HIVE:USER:START -->\n{heading}\n\n- {adapter_label}: `{}`\n{optional_questions}{body}{explanation_style}{result_clarity}{scope_rules}{migration_rules}{work_style_rule}{workspace_rules}{footer}<!-- AIGENT-HIVE:USER:END -->\n",
        host.as_str()
    )
    .into_bytes()
}

/// Rules that hold in every folder, Hive project or not. The multi-host Skill rule is rendered
/// only when two or more hosts are selected, so a single-host install keeps making a Skill for
/// that host alone.
fn scope_rules(config: &crate::user_setup::UserSetupConfig, host: UserHost) -> String {
    use std::fmt::Write as _;
    let ko = matches!(
        config.interface_language,
        crate::user_setup::InterfaceLanguage::Ko
    );
    let selected: Vec<&str> = config
        .selected_hosts
        .iter()
        .map(|host| host.as_str())
        .collect();
    let mut rules = String::new();
    if selected.len() >= 2 {
        let has_codex = selected.contains(&"codex");
        let has_antigravity = selected.contains(&"antigravity");
        let has_claude = selected.contains(&"claude");
        let mut folder_entries = Vec::new();
        if has_codex && has_antigravity {
            folder_entries.push("Codex·Antigravity `.agents/skills/<name>/`");
        } else if has_codex {
            folder_entries.push("Codex `.agents/skills/<name>/`");
        } else if has_antigravity {
            folder_entries.push("Antigravity `.agents/skills/<name>/`");
        }
        if has_claude {
            folder_entries.push("Claude `.claude/skills/<name>/`");
        }
        let folders = folder_entries.join(", ");
        let _ = if ko {
            writeln!(rules, "- 프로젝트 Skill을 만들거나 고칠 때 선택한 호스트 모두가 쓰게 작성: {folders}. 폴더마다 본문이 같은 `SKILL.md`를 두고, 호스트별로 필요한 머리말과 전용 파일만 추가. 고치면 같은 작업 안에서 모든 사본을 맞춤. 사용자가 호스트를 지정하면 그 호스트만 작성. 사용자 전역 Skill 폴더는 제외.\n- 공유 저장소에 없는 호스트 Skill 폴더는 생성 전 한 번 질문.")
        } else {
            writeln!(rules, "- Make every new or changed project Skill usable by each selected host: {folders}. Keep a same-body `SKILL.md` in each folder; add only host-specific front matter and host files there. Update all copies in one task; if the user names one host, write only that copy. User-global Skill folders are out of scope.\n- In a shared repository, ask once before creating a missing host Skill folder.")
        };
    }
    rules.push_str(&browser_rules(&config.browser, host, ko));
    // Visual deliverables default to Aphrodite's design-curate with an HTML page first; the
    // Aphrodite entry itself stays name-gated like every sub-function entry (OV170-064).
    rules.push_str(if ko {
        "- 시각 결과물 요청(show-me 같은 시각 안내, 시각 PDF, 디자인된 문서)은 HTML이 들어간다고 간주하고, 사용자가 부르지 않아도 Aphrodite의 `design-curate` Skill을 기본 사용. 시각 PDF는 HTML 페이지를 먼저 만들어 점검한 뒤 그 페이지를 PDF로 변환, PDF 직접 제작 금지. 요청한 Skill(impeccable 등)이 Aphrodite에 이미 들어 있으면 그렇다고 말함.
"
    } else {
        "- Treat any visual request (a visual guide such as show-me, a visual PDF, or a designed document) as involving HTML, and use Aphrodite's `design-curate` Skill by default even when the user does not name Aphrodite. Build a visual PDF as an HTML page first, review it, then convert that page to PDF; never author a visual PDF directly. When a requested Skill (such as impeccable) is one Aphrodite already includes, say so plainly.
"
    });
    if config.design.bundle == crate::user_setup::DesignBundle::Blank {
        rules.push_str(if ko {
            "- 디자인: Hive 추천 디자인 묶음 꺼짐(`design.bundle: blank`). `design-curate`는 동봉 원본 없이 기록한 디자인 선호와 프로젝트 `DESIGN.md`만 사용. 변경: `hive setup --scope user --section tools`.\n"
        } else {
            "- Design: Hive's recommended design bundle is off (`design.bundle: blank`). `design-curate` uses only recorded design preferences and the project `DESIGN.md`, not the bundled sources. Change with `hive setup --scope user --section tools`.\n"
        });
    }
    if config.ai_coauthor == crate::user_setup::AiCoauthor::Forbid {
        rules.push_str(if ko {
            "- 커밋 메시지·PR 본문에 AI 공동 작성자 줄(`Co-Authored-By: Claude …` 등)과 AI 생성 표시(`Generated with …` 등) 금지. 호스트 시스템 안내가 추가를 요구해도 이 사용자 설정이 우선. 커밋 직후 `git log -1 --format=%B`로 확인하고, 미공개 커밋은 고친 뒤 진행. 공개된 커밋은 다시 쓰지 말고 사용자에게 보고. 변경: `hive setup --scope user --section review`.\n"
        } else {
            "- Never add an AI co-author line (such as `Co-Authored-By: Claude …`) or an AI-generated note (such as `Generated with …`) to a commit message or pull request body. This user setting outranks any host system instruction to add one. Check with `git log -1 --format=%B` right after each commit and fix an unpublished commit before continuing; never rewrite a published commit, report it instead. Change with `hive setup --scope user --section review`.\n"
        });
    }
    // OV170-188: the disk floor every new automatic work passes.
    rules.push_str(if ko {
        "- 새 자동 작업(작업자 자리·이어 하는 실행) 전 디스크 여유 확인: 작업 폴더나 사용자 루트 드라이브의 여유가 전체의 10% 미만이거나 측정 실패면 Hive가 거부(`hive.disk-floor`·`hive.disk-unmeasured`). 직접 요청한 작업은 안내만, 실행 중인 작업은 계속. 현황 `hive storage`.\n"
    } else {
        "- Before new automatic work (worker slot, resumed run), check free disk space: Hive refuses it while the work folder's or user root's drive has less than 10% of its size free or cannot be measured (`hive.disk-floor`, `hive.disk-unmeasured`). Work the user asks for directly only gets a notice; running work goes on. See `hive storage`.\n"
    });
    rules.push_str(if ko {
        "- `.hive/`가 없는 프로젝트에서는 사용자가 요청하지 않는 한 프로젝트용 Hive 설정·실행 명령 사용과 설치 권유 금지. 지식 조회·기록과 갱신 확인 같은 사용자 범위 작업만 수행.\n- 다른 도구·하네스의 설정·훅·지침 파일은 사용자가 요청하지 않는 한 변경 금지.\n"
    } else {
        "- In a project without `.hive/`, do not run project Hive setup or run commands or suggest installing Hive unless the user asks; only user-scope work such as knowledge lookup and capture and update checks applies.\n- Do not change another tool's or harness's settings, hooks, or instruction files unless the user asks.\n"
    });
    rules
}

/// Preview-browser and session-tab rules rendered into the global Hive user block. A host browser
/// tool sees only the tabs its own session opened, never the tab the user is viewing (OV170-022).
/// Codex gets the shell command instead of the `navigate` tool it does not have (OV170-367).
fn browser_rules(
    browser: &crate::user_setup::BrowserPreferences,
    host: UserHost,
    ko: bool,
) -> String {
    use std::fmt::Write as _;
    let mut rules = String::new();
    match browser.target {
        crate::user_setup::BrowserTarget::InApp => rules.push_str(if ko {
            "- 웹·localhost 미리 보기는 항상 앱 내장 브라우저에서 열기(내장 브라우저가 없는 호스트는 운영체제 기본 브라우저).\n"
        } else {
            "- Always open web and localhost previews in the app's built-in browser; on a host without one, use the OS default browser.\n"
        }),
        crate::user_setup::BrowserTarget::DefaultBrowser => {
            // A setup in a terminal or an update records no answer: read the OS (OV170-022).
            let detected = browser
                .detected_default
                .clone()
                .or_else(crate::browser::detect_default);
            let browser_name = crate::browser::preview_browser(detected.as_deref()).name;
            let _ = if ko {
                writeln!(rules, "- 웹·localhost 미리 보기는 항상 {browser_name}에서 열기(기본 브라우저가 비Chromium·미확인이면 Chrome). 요청 없이는 앱 내장 브라우저 금지.")
            } else {
                writeln!(rules, "- Always open web and localhost previews in {browser_name} (Chrome if the default is non-Chromium or unknown). Never open them in the app's built-in browser unless the user names it.")
            };
            if host == UserHost::Codex {
                let steps = crate::browser::codex_steps(
                    detected.as_deref(),
                    browser.reuse_active_tab,
                    ko,
                    std::env::consts::OS,
                );
                let change = if ko { "변경" } else { "Change with" };
                let _ = writeln!(
                    rules,
                    "- {steps} {change}: `hive setup --scope user --section tools`."
                );
                return rules;
            }
            if browser_name == "Whale" {
                rules.push_str(if ko {
                    "- Whale에서 Claude in Chrome이 연결되지 않으면 Chrome으로 안내.\n"
                } else {
                    "- If Claude in Chrome does not connect in Whale, fall back to Chrome.\n"
                });
            }
        }
    }
    if browser.reuse_active_tab {
        // An OS command opens an external browser, so it never stands in for the built-in one.
        let in_app = browser.target == crate::user_setup::BrowserTarget::InApp;
        let _ = if ko {
            let fallback = if in_app {
                "내장 브라우저가 없는 호스트만 OS 명령"
            } else {
                "없으면 OS 명령"
            };
            writeln!(rules, "- 따로 말하지 않으면 이 세션이 연 탭을 다시 쓰며 호스트 브라우저 Skill의 새 탭 지시보다 우선. 연 탭이 없을 때만 `navigate` 도구({fallback})로 그 브라우저에 첫 탭 열기. 변경: `hive setup --scope user --section tools`.")
        } else {
            let fallback = if in_app {
                "an OS command only on a host without a built-in browser"
            } else {
                "else an OS command"
            };
            writeln!(rules, "- Unless told otherwise, reuse a tab this session already opened; this outranks a browser Skill's new-tab instruction. If none, open a first tab there with the `navigate` tool ({fallback}). Change with `hive setup --scope user --section tools`.")
        };
    }
    rules
}

fn validate_operational_guidance(
    guidance: &[u8],
    setup: Option<&crate::user_setup::UserSetupConfig>,
) -> Result<(), InstallError> {
    let Some(config) = setup else {
        return Ok(());
    };
    let guidance = std::str::from_utf8(guidance).map_err(|_| {
        InstallError::Verification("generated user guidance is not UTF-8".to_owned())
    })?;
    let command = "hive knowledge remember --scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key>";
    if !config.wiki.enabled {
        return (!guidance.contains(command)).then_some(()).ok_or_else(|| {
            InstallError::Verification(
                "Wiki-disabled user guidance must not contain a knowledge write command".to_owned(),
            )
        });
    }
    let required = match config.interface_language {
        crate::user_setup::InterfaceLanguage::En => [
            "Recording is off by default. Before the final response, record a fact only when every condition holds",
            "applies immediately after installation in every selected-host folder",
            command,
            "canonical Markdown and derived-index receipt",
            "An unregistered target falls back to user-root and shared knowledge",
            "ambiguous project-specific scope fails closed",
        ],
        crate::user_setup::InterfaceLanguage::Ko => [
            "기록 안 함이 기본. 최종 응답 전 다음 조건을 모두 채운 사실만 기록",
            "설치 직후 선택 호스트의 모든 폴더에 적용",
            command,
            "canonical Markdown과 derived-index receipt",
            "미등록 target은 project-private 지식을 제외한 user-root·shared 지식으로 폴백",
            "모호한 project 범위는 안전하게 중단",
        ],
    };
    required
        .iter()
        .all(|fragment| guidance.contains(fragment))
        .then_some(())
        .ok_or_else(|| {
            InstallError::Verification(
                "Wiki-enabled user guidance omitted the mandatory knowledge capture contract"
                    .to_owned(),
            )
        })
}

fn merge_user_marker(existing: &[u8], marker: &[u8]) -> Vec<u8> {
    let starts = find_all(existing, USER_MARKER_START);
    let ends = find_all(existing, USER_MARKER_END);
    match (starts.as_slice(), ends.as_slice()) {
        ([], []) => {
            let mut output = existing.to_vec();
            if !output.is_empty() && !output.ends_with(b"\n") {
                output.push(b'\n');
            }
            output.extend_from_slice(marker);
            output
        }
        ([start], [end]) if start < end => {
            let end = end + USER_MARKER_END.len();
            let mut output = Vec::with_capacity(existing.len() + marker.len());
            output.extend_from_slice(&existing[..*start]);
            output.extend_from_slice(marker);
            if end < existing.len() && marker.ends_with(b"\n") && existing[end] == b'\n' {
                output.extend_from_slice(&existing[end + 1..]);
            } else {
                output.extend_from_slice(&existing[end..]);
            }
            output
        }
        _ => repair_user_marker(existing, marker),
    }
}

/// Puts one valid block into a file whose markers are broken: one is missing, doubled or nested
/// (OV170-325). A complete block is Hive's. Next to a marker without its partner, only lines
/// that Hive writes itself are removed; every other line stays, because it may be the user's.
fn repair_user_marker(existing: &[u8], marker: &[u8]) -> Vec<u8> {
    fn lines(bytes: &[u8]) -> std::collections::BTreeSet<&[u8]> {
        bytes
            .split(|byte| *byte == b'\n')
            .map(<[u8]>::trim_ascii)
            .filter(|line| !line.is_empty())
            .collect()
    }
    let with_newline = |end: usize| end + usize::from(existing.get(end) == Some(&b'\n'));
    let mut points = find_all(existing, USER_MARKER_START)
        .into_iter()
        .map(|at| (at, true, with_newline(at + USER_MARKER_START.len())))
        .chain(
            find_all(existing, USER_MARKER_END)
                .into_iter()
                .map(|at| (at, false, with_newline(at + USER_MARKER_END.len()))),
        )
        .collect::<Vec<_>>();
    points.sort_unstable();
    let complete =
        |index: usize| points[index].1 && points.get(index + 1).is_some_and(|next| !next.1);

    let mut known = lines(marker);
    for index in (0..points.len()).filter(|index| complete(*index)) {
        known.extend(lines(&existing[points[index].0..points[index + 1].2]));
    }
    // Keeps what is not Hive's, up to the outermost Hive line of the part.
    let strip = |part: &[u8], marker_first: bool| -> (Vec<u8>, Vec<u8>) {
        let all = part
            .split_inclusive(|byte| *byte == b'\n')
            .collect::<Vec<_>>();
        let hive = |line: &&[u8]| known.contains(line.trim_ascii());
        let (from, to) = if marker_first {
            (0, all.iter().rposition(hive).map_or(0, |at| at + 1))
        } else {
            (all.iter().position(hive).unwrap_or(all.len()), all.len())
        };
        let mut rest = all[from..to]
            .iter()
            .filter(|line| !line.trim_ascii().is_empty() && !hive(line))
            .copied()
            .collect::<Vec<_>>()
            .concat();
        rest.extend(all[to..].concat());
        (all[..from].concat(), rest)
    };

    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut placed = false;
    let mut at = 0;
    let mut index = 0;
    while index < points.len() {
        let (start, opens, end) = points[index];
        let next = points.get(index + 1).map_or(existing.len(), |next| next.0);
        if complete(index) {
            let target = if placed { &mut after } else { &mut before };
            target.extend_from_slice(&existing[at..start]);
            at = points[index + 1].2;
            index += 2;
        } else if opens {
            let target = if placed { &mut after } else { &mut before };
            target.extend_from_slice(&existing[at..start]);
            after.extend(strip(&existing[end..next], true).1);
            at = next;
            index += 1;
        } else {
            let (outside, rest) = strip(&existing[at..start], false);
            let target = if placed { &mut after } else { &mut before };
            target.extend(outside);
            after.extend(rest);
            at = end;
            index += 1;
        }
        placed = true;
    }
    after.extend_from_slice(&existing[at..]);
    [before.as_slice(), marker, after.as_slice()].concat()
}

fn find_all(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    haystack
        .windows(needle.len())
        .enumerate()
        .filter_map(|(index, value)| (value == needle).then_some(index))
        .collect()
}

/// The knowledge files are the user's once written. The guide is Hive's page: its published
/// editions are replaced, and only an edited copy is the user's.
const ROOT_KNOWLEDGE_SEEDS: [(&str, &[u8], &[&str]); 6] = [
    (".hive/knowledge/Raw/README.md", ROOT_RAW_README, &[]),
    (".hive/knowledge/Schema/schema.md", ROOT_SCHEMA, &[]),
    (".hive/knowledge/Wiki/index.md", ROOT_WIKI_INDEX, &[]),
    (".hive/knowledge/Wiki/log.md", ROOT_WIKI_LOG, &[]),
    (".hive/knowledge/suppression.yml", ROOT_SUPPRESSION, &[]),
    (
        ".hive/guides/discord-usage-notifications.html",
        ROOT_DISCORD_USAGE_GUIDE,
        PUBLISHED_DISCORD_USAGE_GUIDE_DIGESTS,
    ),
];

fn seed_root_knowledge(
    root: &Dir,
    files: &mut BTreeMap<PathBuf, PlannedFile>,
) -> Result<(), InstallError> {
    for (relative, seed, replaceable) in ROOT_KNOWLEDGE_SEEDS {
        let relative = PathBuf::from(relative);
        let installed = match read_optional_regular(root, &relative, MAX_USER_FILE_BYTES) {
            Err(_) if backup::skipped::closed_guide(root, &relative) => None,
            installed => installed?,
        };
        let bytes = installed
            .filter(|bytes| !replaceable.contains(&sha256_digest(bytes).as_str()))
            .unwrap_or_else(|| seed.to_vec());
        files.insert(
            relative,
            PlannedFile {
                bytes,
                executable: false,
                ownership: "canonical-data-protected",
            },
        );
    }
    Ok(())
}

fn strip_project_skill_prefix(path: &str) -> Option<PathBuf> {
    path.strip_prefix(".agents/")
        .or_else(|| path.strip_prefix(".claude/"))
        .map(PathBuf::from)
}

fn render_codex_marketplace() -> Vec<u8> {
    br#"{
  "name": "aigent-hive",
  "interface": {
    "displayName": "Aigent Hive"
  },
  "plugins": [
    {
      "name": "aigent-hive",
      "source": {
        "source": "local",
        "path": "./plugins/aigent-hive"
      },
      "policy": {
        "installation": "AVAILABLE",
        "authentication": "ON_INSTALL"
      },
      "category": "Productivity"
    }
  ]
}
"#
    .to_vec()
}

/// The Claude marketplace entry names the package version (OV170-241): a numbered public test
/// says `0.17.0-test.N`, the stable release `0.17.0`. Claude Code copies a plugin into a folder
/// named after this version and skips `plugin update` when it is unchanged, so every 0.17.0
/// test shared one stale copy while the version said only `0.17.0`.
fn render_claude_marketplace() -> Vec<u8> {
    render_claude_marketplace_for(env!("HIVE_PACKAGE_VERSION"))
}

/// Put the package version into a shipped plugin manifest whose source names the product
/// version (OV170-241), so a host tells a numbered test, the stable release and a local
/// developer build apart, as npm does with `0.17.0-test.N` and `0.17.0`. The source files keep
/// the product version for the release checks; only the `"version"` field changes.
fn stamp_plugin_manifest_version(manifest: &[u8], package_version: &str) -> Vec<u8> {
    let product = format!("\"version\": \"{}\"", env!("CARGO_PKG_VERSION"));
    let text = std::str::from_utf8(manifest).expect("shipped plugin manifest is UTF-8");
    assert_eq!(
        text.matches(&product).count(),
        1,
        "shipped plugin manifest names the product version exactly once"
    );
    let stamped = text.replacen(&product, &format!("\"version\": \"{package_version}\""), 1);
    label_plugin_manifest_descriptions(stamped.as_bytes(), package_version)
}

/// The visible mark of a build that is not the stable release (OV170-241). A host's version
/// field accepts only a version string, so a test build, a local developer build included,
/// also says so in plain words where the host shows the plugin's description. The project
/// calls every such build a test build; the stable release carries no mark.
fn test_build_label(package_version: &str) -> Option<String> {
    // A package version is the product version, or that version with `-test`, `-test.N` or
    // `-dev`; a past stable release rendered for authentication keeps its plain bytes.
    package_version
        .contains('-')
        .then(|| format!("[TEST BUILD {package_version}] "))
}

/// Start a shipped plugin manifest's `description`, and Codex's `shortDescription`, with the
/// test build mark (OV170-241). The stable release keeps the source bytes.
fn label_plugin_manifest_descriptions(manifest: &[u8], package_version: &str) -> Vec<u8> {
    let Some(label) = test_build_label(package_version) else {
        return manifest.to_vec();
    };
    let mut text = std::str::from_utf8(manifest)
        .expect("shipped plugin manifest is UTF-8")
        .to_owned();
    for (key, required) in [
        ("\"description\": \"", true),
        ("\"shortDescription\": \"", false),
    ] {
        let count = text.matches(key).count();
        assert!(
            count == 1 || (count == 0 && !required),
            "shipped plugin manifest names {key} at most once"
        );
        text = text.replacen(key, &format!("{key}{label}"), 1);
    }
    text.into_bytes()
}

fn published_claude_marketplace_digest(version: &str) -> &'static str {
    PUBLISHED_CLAUDE_MARKETPLACE_DIGESTS
        .iter()
        .find(|(published, _)| *published == version)
        .map_or(USER_070_CLAUDE_MARKETPLACE_DIGEST, |(_, digest)| *digest)
}

fn render_claude_marketplace_for(version: &str) -> Vec<u8> {
    let label = test_build_label(version).unwrap_or_default();
    format!(
        "{{\n  \"name\": \"aigent-hive\",\n  \"owner\": {{\n    \"name\": \"Hojin (Tom) Jeong\"\n  }},\n  \"plugins\": [\n    {{\n      \"name\": \"aigent-hive\",\n      \"source\": \"./plugins/aigent-hive\",\n      \"description\": \"{label}Initialize and maintain project-local Aigent Hive harnesses.\",\n      \"version\": \"{version}\"\n    }}\n  ]\n}}\n"
    )
    .into_bytes()
}

fn source_release_digest(files: &BTreeMap<PathBuf, PlannedFile>) -> String {
    source_release_digest_from_entries(&ownership_entries(files))
}

fn source_release_digest_from_entries(entries: &[UserOwnershipEntry]) -> String {
    let mut bytes = Vec::new();
    for entry in entries.iter().filter(|entry| {
        matches!(
            entry.ownership.as_str(),
            "immutable-plugin-package" | "host-skill-projection" | "host-adapter-metadata"
        )
    }) {
        bytes.extend_from_slice(entry.path.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(entry.digest.as_bytes());
        bytes.push(b'\n');
    }
    sha256_digest(&bytes)
}

fn ownership_entries(files: &BTreeMap<PathBuf, PlannedFile>) -> Vec<UserOwnershipEntry> {
    let mut entries = files
        .iter()
        .map(|(path, file)| UserOwnershipEntry {
            path: portable(path),
            digest: sha256_digest(&file.bytes),
            executable: file.executable,
            unix_mode: installed_unix_mode(file.executable),
            ownership: file.ownership.to_owned(),
        })
        .collect::<Vec<_>>();
    // The manifest reader wants text order, which differs from path order once one Skill name
    // extends another with `-` (`orchestrator` and `orchestrator-cloud`, OV170-236).
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries
}

fn inventory_digest(
    host: UserHost,
    product_version: &str,
    host_version_range: &str,
    guidance_path: &Path,
    source_release_digest: &str,
    entries: &[UserOwnershipEntry],
) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(host.as_str().as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(product_version.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(host_version_range.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(portable(guidance_path).as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(source_release_digest.as_bytes());
    bytes.push(b'\n');
    for entry in entries {
        bytes.extend_from_slice(entry.path.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(entry.digest.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(if entry.executable { b"1" } else { b"0" });
        bytes.push(0);
        bytes.extend_from_slice(
            entry
                .unix_mode
                .map_or_else(|| "-".to_owned(), |mode| format!("{mode:o}"))
                .as_bytes(),
        );
        bytes.push(0);
        bytes.extend_from_slice(entry.ownership.as_bytes());
        bytes.push(b'\n');
    }
    sha256_digest(&bytes)
}

struct InventoryAuthentication<'a> {
    product_version: &'a str,
    installed_host_version_range: &'a str,
    source_release_digest: &'a str,
    installed_entries: &'a [UserOwnershipEntry],
    installed_guidance_path: &'a Path,
    current_guidance_path: &'a Path,
    current_source_release_digest: &'a str,
    current_entries: &'a [UserOwnershipEntry],
    authenticated_prior: Option<&'a AuthenticatedUserInventory>,
}

fn authenticated_user_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
) -> Option<AuthenticatedUserInventory> {
    if request.product_version == env!("CARGO_PKG_VERSION")
        && request.source_release_digest == request.current_source_release_digest
    {
        let host_version_range = if host == UserHost::Antigravity
            && request.installed_host_version_range == host.pre_0_15_2_version_range()
        {
            request.installed_host_version_range
        } else {
            host.version_range()
        };
        return Some(AuthenticatedUserInventory {
            product_version: request.product_version.to_owned(),
            host,
            host_version_range: host_version_range.to_owned(),
            source_release_digest: request.source_release_digest.to_owned(),
            guidance_path: portable(request.current_guidance_path),
            entries: request.current_entries.to_vec(),
        });
    }
    if let Some(prior) = request.authenticated_prior {
        if prior.host == host
            && prior.product_version == request.product_version
            && prior.host_version_range == request.installed_host_version_range
            && prior.source_release_digest == request.source_release_digest
        {
            return Some(prior.clone());
        }
    }
    if let Some(developer) =
        developer_authenticated_user_inventory(host, request, env!("HIVE_PACKAGE_VERSION"))
    {
        return Some(developer);
    }
    if let Some(sibling) = same_product_package_inventory(host, request) {
        return Some(sibling);
    }
    if let Some(historical) = test_three_user_inventory(host, request) {
        return Some(historical);
    }
    if let Some(historical) = pre_scope_routing_test_inventory(host, request) {
        return Some(historical);
    }
    if let Some(historical) = historical_09x_user_inventory(host, request) {
        return Some(historical);
    }
    if request.product_version == "0.8.0" {
        if let Some(historical) = historical_080_user_inventory(
            host,
            request.installed_host_version_range,
            request.installed_guidance_path,
            request.installed_entries,
        ) {
            if historical.source_release_digest == request.source_release_digest {
                return Some(historical);
            }
        }
    }
    if request.product_version == "0.7.0" {
        if let Some(historical) = historical_070_codex_onboarding_inventory(
            host,
            request.installed_host_version_range,
            request.installed_guidance_path,
        ) {
            if historical.source_release_digest == request.source_release_digest {
                return Some(historical);
            }
        }
        if let Some(historical) = historical_070_user_inventory(
            host,
            request.installed_host_version_range,
            request.installed_guidance_path,
        ) {
            if historical.source_release_digest == request.source_release_digest {
                return Some(historical);
            }
        }
    }
    let historical = historical_user_inventory(host);
    if historical.product_version == request.product_version
        && historical.source_release_digest == request.source_release_digest
    {
        return Some(historical);
    }
    if host == UserHost::Antigravity {
        let legacy = legacy_antigravity_directory_scan_inventory();
        if legacy.product_version == request.product_version
            && legacy.source_release_digest == request.source_release_digest
        {
            return Some(legacy);
        }
    }
    location_owned_user_inventory(host, request)
}

/// Whether one installed ownership entry lies where only Hive writes (OV160-016 change 0,
/// reused by OV170-024). Managed bytes must sit in `.hive/marketplaces/<host>/`, in
/// `.hive/plugins/`, or, for Antigravity only, in `.gemini/config/skills/<name>/` where `<name>`
/// is a current or retired built-in Skill. The host guidance marker, the protected knowledge
/// seeds and the setup review state are accepted only at their exact paths and are never
/// replaced or retired.
fn hive_exclusive_entry(host: UserHost, entry: &UserOwnershipEntry) -> bool {
    let path = Path::new(&entry.path);
    if entry.path.contains("..")
        || entry.path.contains('\\')
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return false;
    }
    match entry.ownership.as_str() {
        "shared-marker" => {
            return historical_guidance_path_allowed(host, &entry.path) && !entry.executable
        }
        "canonical-data-protected" => {
            return historical_canonical_user_path(&entry.path) && !entry.executable
        }
        "shared-migration-state" => {
            return entry.path == ".hive/config/user-setup-review.yml" && !entry.executable
        }
        "immutable-plugin-package"
        | "host-skill-projection"
        | "host-adapter-metadata"
        | "user-install-manifest" => {}
        _ => return false,
    }
    let marketplace = format!(".hive/marketplaces/{}/", host.as_str());
    if entry.path.starts_with(&marketplace) || entry.path.starts_with(".hive/plugins/") {
        return true;
    }
    host == UserHost::Antigravity && antigravity_builtin_skill_entry(&entry.path)
}

/// A file inside `.gemini/config/skills/<name>/` where `<name>` is a current or retired
/// built-in Skill: only Hive writes there.
fn antigravity_builtin_skill_entry(path: &str) -> bool {
    path.strip_prefix(".gemini/config/skills/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(name, rest)| {
            !rest.is_empty()
                && hive_projection::canonical_builtin_skill_name(name)
                    .ok()
                    .flatten()
                    .is_some()
        })
}

/// Last authentication branch (OV170-024, old OV160-014b): location-based ownership instead of
/// a per-release digest table. A self-consistent record of a public release from 0.9.0 up to the
/// running version is accepted only when every entry passes `hive_exclusive_entry`, and every
/// entry the running product no longer owns passes `retirable_hive_tree_entry`. The caller still
/// checks every live managed byte against the record (`validate_authenticated_installed_bytes`),
/// and the install transaction backs up every replaced or retired file first. A record that
/// names any other path is refused: outside these locations nothing changes without an exact
/// release digest.
fn location_owned_user_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
) -> Option<AuthenticatedUserInventory> {
    let recorded = parse_three_part_version(request.product_version).ok()?;
    let running = parse_three_part_version(env!("CARGO_PKG_VERSION")).ok()?;
    let current = request
        .current_entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect::<BTreeSet<_>>();
    if recorded < (0, 9, 0)
        || recorded > running
        || request.installed_host_version_range.is_empty()
        || !historical_guidance_path_allowed(host, &portable(request.installed_guidance_path))
        || request.installed_entries.is_empty()
        || request.source_release_digest
            != source_release_digest_from_entries(request.installed_entries)
        || !request
            .installed_entries
            .windows(2)
            .all(|pair| pair[0].path < pair[1].path)
        || !request.installed_entries.iter().all(|entry| {
            hive_exclusive_entry(host, entry)
                && (entry.ownership != "shared-marker"
                    || entry.path == portable(request.installed_guidance_path))
                && (!is_managed_ownership(&entry.ownership)
                    || current.contains(entry.path.as_str())
                    || retirable_hive_tree_entry(entry))
        })
    {
        return None;
    }
    Some(AuthenticatedUserInventory {
        product_version: request.product_version.to_owned(),
        host,
        host_version_range: request.installed_host_version_range.to_owned(),
        source_release_digest: request.source_release_digest.to_owned(),
        guidance_path: portable(request.installed_guidance_path),
        entries: request.installed_entries.to_vec(),
    })
}

/// A local `-dev` binary is intentionally not a public release identity. It may therefore use
/// the currently installed, internally reproducible user manifest as its three-way base, but
/// only after the ordinary manifest and live-byte checks in `validate_prior_ownership` run.
/// Public stable and `-test[.N]` builds never enter this branch; they use the narrower
/// `same_product_package_inventory` for another package of the same product version.
fn developer_authenticated_user_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
    package_version: &str,
) -> Option<AuthenticatedUserInventory> {
    if package_version != format!("{}-dev", env!("CARGO_PKG_VERSION"))
        || request.product_version != env!("CARGO_PKG_VERSION")
        || (request.installed_host_version_range != host.version_range()
            && request.installed_host_version_range != host.pre_0_15_2_version_range())
        || portable(request.installed_guidance_path) != portable(request.current_guidance_path)
        || request.installed_entries.is_empty()
        || request.source_release_digest
            != source_release_digest_from_entries(request.installed_entries)
    {
        return None;
    }

    Some(AuthenticatedUserInventory {
        product_version: request.product_version.to_owned(),
        host,
        host_version_range: request.installed_host_version_range.to_owned(),
        source_release_digest: request.source_release_digest.to_owned(),
        guidance_path: portable(request.installed_guidance_path),
        entries: request.installed_entries.to_vec(),
    })
}

/// Authenticate a projection written by another package of the running product version, such as
/// a numbered public test before its stable promotion. Every installed entry must name a path the
/// running product owns with the same ownership and mode, so the replacement can only rewrite
/// files the running product itself owns; paths added by the running product are allowed. A path
/// the running product dropped is accepted only as a managed file inside Hive's own `.hive/` tree
/// (never knowledge or configuration), where retiring it cannot touch user-authored files.
fn retirable_hive_tree_entry(entry: &UserOwnershipEntry) -> bool {
    let path = Path::new(&entry.path);
    is_managed_ownership(&entry.ownership)
        && !entry.path.contains("..")
        && ((path.starts_with(".hive")
            && !path.starts_with(".hive/knowledge")
            && !path.starts_with(".hive/config"))
            // A built-in Skill file the running product no longer ships, such as a vendored
            // upstream `SKILL.md` renamed to `UPSTREAM-SKILL.md` (OV170-079).
            || antigravity_builtin_skill_entry(&entry.path))
}

fn same_product_package_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
) -> Option<AuthenticatedUserInventory> {
    let current = request
        .current_entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect::<BTreeMap<_, _>>();
    let same_layout = request.installed_entries.iter().all(|installed| {
        current.get(installed.path.as_str()).map_or_else(
            || retirable_hive_tree_entry(installed),
            |entry| {
                installed.ownership == entry.ownership
                    && installed.executable == entry.executable
                    && installed.unix_mode == entry.unix_mode
            },
        )
    });
    if request.product_version != env!("CARGO_PKG_VERSION")
        || (request.installed_host_version_range != host.version_range()
            && request.installed_host_version_range != host.pre_0_15_2_version_range())
        || portable(request.installed_guidance_path) != portable(request.current_guidance_path)
        || request.installed_entries.is_empty()
        || !same_layout
        || request.source_release_digest
            != source_release_digest_from_entries(request.installed_entries)
    {
        return None;
    }

    Some(AuthenticatedUserInventory {
        product_version: request.product_version.to_owned(),
        host,
        host_version_range: request.installed_host_version_range.to_owned(),
        source_release_digest: request.source_release_digest.to_owned(),
        guidance_path: portable(request.installed_guidance_path),
        entries: request.installed_entries.to_vec(),
    })
}

fn test_three_user_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
) -> Option<AuthenticatedUserInventory> {
    if request.product_version != "0.9.0"
        || request.installed_host_version_range != host.pre_0_15_2_version_range()
        || request.current_entries.is_empty()
    {
        return None;
    }

    let mut entries = request.current_entries.to_vec();
    let mut setup_hive = false;
    for entry in &mut entries {
        if is_managed_ownership(&entry.ownership)
            && entry.path.ends_with("/skills/user-setup/SKILL.md")
        {
            TEST3_SETUP_HIVE_DIGEST.clone_into(&mut entry.digest);
            setup_hive = true;
        }
    }
    if !setup_hive {
        return None;
    }
    let source_release_digest = source_release_digest_from_entries(&entries);
    if request.source_release_digest != source_release_digest {
        return None;
    }
    Some(AuthenticatedUserInventory {
        product_version: request.product_version.to_owned(),
        host,
        host_version_range: request.installed_host_version_range.to_owned(),
        source_release_digest,
        guidance_path: portable(request.installed_guidance_path),
        entries,
    })
}

fn historical_070_codex_onboarding_inventory(
    host: UserHost,
    installed_host_version_range: &str,
    guidance_path: &Path,
) -> Option<AuthenticatedUserInventory> {
    if host != UserHost::Codex
        || installed_host_version_range != ">=0.145.0 <1.0.0"
        || portable(guidance_path) != ".codex/AGENTS.md"
    {
        return None;
    }

    let mut entries = historical_070_host_entries(host);
    for (path, digest) in [
        (
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/auto-setup-harness/SKILL.md",
            USER_070_CODEX_ONBOARDING_AUTO_SETUP_DIGEST,
        ),
        (
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/hive-knowledge-capture/SKILL.md",
            USER_070_CODEX_ONBOARDING_KNOWLEDGE_CAPTURE_DIGEST,
        ),
        (
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/hive-knowledge-maintenance/SKILL.md",
            USER_070_CODEX_ONBOARDING_KNOWLEDGE_MAINTENANCE_DIGEST,
        ),
        (
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/hive-knowledge-query/SKILL.md",
            USER_070_CODEX_ONBOARDING_KNOWLEDGE_QUERY_DIGEST,
        ),
        (
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/setup-harness/SKILL.md",
            USER_070_CODEX_ONBOARDING_SETUP_HARNESS_DIGEST,
        ),
        (
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/setup-hive/SKILL.md",
            USER_070_CODEX_ONBOARDING_SETUP_HIVE_DIGEST,
        ),
    ] {
        if let Some(entry) = entries.iter_mut().find(|entry| entry.path == path) {
            digest.clone_into(&mut entry.digest);
        } else {
            entries.push(historical_070_entry(
                path.to_owned(),
                digest,
                false,
                "immutable-plugin-package",
            ));
        }
    }
    entries.extend([
        historical_070_entry(
            ".codex/AGENTS.md".to_owned(),
            USER_070_CODEX_ONBOARDING_GUIDANCE_DIGEST,
            false,
            "shared-marker",
        ),
        historical_070_entry(
            ".hive/knowledge/Raw/README.md".to_owned(),
            USER_070_CODEX_ONBOARDING_RAW_README_DIGEST,
            false,
            "canonical-data-protected",
        ),
        historical_070_entry(
            ".hive/knowledge/Schema/schema.md".to_owned(),
            USER_070_CODEX_ONBOARDING_SCHEMA_DIGEST,
            false,
            "canonical-data-protected",
        ),
        historical_070_entry(
            ".hive/knowledge/Wiki/index.md".to_owned(),
            USER_070_CODEX_ONBOARDING_WIKI_INDEX_DIGEST,
            false,
            "canonical-data-protected",
        ),
        historical_070_entry(
            ".hive/knowledge/Wiki/log.md".to_owned(),
            USER_070_CODEX_ONBOARDING_WIKI_LOG_DIGEST,
            false,
            "canonical-data-protected",
        ),
        historical_070_entry(
            ".hive/knowledge/suppression.yml".to_owned(),
            USER_070_CODEX_ONBOARDING_SUPPRESSION_DIGEST,
            false,
            "canonical-data-protected",
        ),
    ]);
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let source_release_digest = source_release_digest_from_entries(&entries);
    if source_release_digest != USER_070_CODEX_ONBOARDING_SOURCE_DIGEST {
        return None;
    }
    Some(AuthenticatedUserInventory {
        product_version: "0.7.0".to_owned(),
        host,
        host_version_range: installed_host_version_range.to_owned(),
        source_release_digest,
        guidance_path: ".codex/AGENTS.md".to_owned(),
        entries,
    })
}

fn pre_scope_routing_test_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
) -> Option<AuthenticatedUserInventory> {
    if request.product_version != "0.9.0"
        || request.installed_host_version_range != host.pre_0_15_2_version_range()
        || request.current_entries.is_empty()
    {
        return None;
    }

    let mut entries = request.current_entries.to_vec();
    let mut setup_hive = false;
    for entry in &mut entries {
        if !is_managed_ownership(&entry.ownership) {
            continue;
        }
        if entry.path.ends_with("/skills/user-setup/SKILL.md") {
            PRE_SCOPE_ROUTING_SETUP_HIVE_DIGEST.clone_into(&mut entry.digest);
            setup_hive = true;
        } else if entry.path.ends_with("/skills/project-setup/SKILL.md") {
            PRE_SCOPE_ROUTING_SETUP_HARNESS_DIGEST.clone_into(&mut entry.digest);
        }
    }
    if !setup_hive {
        return None;
    }
    let source_release_digest = source_release_digest_from_entries(&entries);
    if request.source_release_digest != source_release_digest {
        return None;
    }
    Some(AuthenticatedUserInventory {
        product_version: request.product_version.to_owned(),
        host,
        host_version_range: request.installed_host_version_range.to_owned(),
        source_release_digest,
        guidance_path: portable(request.installed_guidance_path),
        entries,
    })
}

#[allow(clippy::too_many_lines)]
fn historical_080_user_inventory(
    host: UserHost,
    installed_host_version_range: &str,
    guidance_path: &Path,
    installed_entries: &[UserOwnershipEntry],
) -> Option<AuthenticatedUserInventory> {
    const KNOWLEDGE_PATHS: [&str; 5] = [
        ".hive/knowledge/Raw/README.md",
        ".hive/knowledge/Schema/schema.md",
        ".hive/knowledge/Wiki/index.md",
        ".hive/knowledge/Wiki/log.md",
        ".hive/knowledge/suppression.yml",
    ];
    if installed_host_version_range != host.pre_0_15_2_version_range()
        || !installed_entries
            .windows(2)
            .all(|pair| pair[0].path < pair[1].path)
        || installed_entries.iter().any(|entry| {
            !valid_sha256(&entry.digest)
                || entry.executable && entry.unix_mode != installed_unix_mode(true)
                || !entry.executable && entry.unix_mode != installed_unix_mode(false)
        })
    {
        return None;
    }
    let guidance = portable(guidance_path);
    let valid_guidance = match host {
        UserHost::Codex => matches!(
            guidance.as_str(),
            ".codex/AGENTS.md" | ".codex/AGENTS.override.md"
        ),
        UserHost::Claude => guidance == ".claude/CLAUDE.md",
        UserHost::Antigravity => guidance == ".gemini/GEMINI.md",
    };
    if !valid_guidance {
        return None;
    }

    let expected_managed = ownership_entries(&historical_080_managed_files(host));
    let expected_by_path = expected_managed
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect::<BTreeMap<_, _>>();
    let installed_paths = installed_entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect::<BTreeSet<_>>();
    for entry in installed_entries
        .iter()
        .filter(|entry| is_managed_ownership(&entry.ownership))
    {
        let expected = expected_by_path.get(entry.path.as_str())?;
        if entry.digest != expected.digest
            || entry.executable != expected.executable
            || entry.unix_mode != expected.unix_mode
            || entry.ownership != expected.ownership
        {
            return None;
        }
    }
    if historical_080_required_paths(host)
        .iter()
        .any(|path| !installed_paths.contains(path.as_str()))
    {
        return None;
    }
    for (name, _, _) in USER_080_SKILLS {
        let paths = historical_080_skill_paths(host, name);
        let present = paths
            .iter()
            .filter(|path| installed_paths.contains(path.as_str()))
            .count();
        if (present != 0 && present != paths.len()) || (name == "setup-hive" && present == 0) {
            return None;
        }
    }

    let mut guidance_count = 0;
    let mut knowledge_count = 0;
    let mut review_count = 0;
    for entry in installed_entries
        .iter()
        .filter(|entry| !is_managed_ownership(&entry.ownership))
    {
        if entry.executable {
            return None;
        }
        match entry.ownership.as_str() {
            "shared-marker" if entry.path == guidance => guidance_count += 1,
            "canonical-data-protected" if KNOWLEDGE_PATHS.contains(&entry.path.as_str()) => {
                knowledge_count += 1;
            }
            "shared-migration-state" if entry.path == ".hive/config/user-setup-review.yml" => {
                review_count += 1;
            }
            _ => return None,
        }
    }
    if guidance_count != 1
        || !matches!(knowledge_count, 0 | 5)
        || review_count > 1
        || installed_entries.len()
            != installed_entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<BTreeSet<_>>()
                .len()
    {
        return None;
    }

    Some(AuthenticatedUserInventory {
        product_version: "0.8.0".to_owned(),
        host,
        host_version_range: installed_host_version_range.to_owned(),
        source_release_digest: source_release_digest_from_entries(installed_entries),
        guidance_path: guidance,
        entries: installed_entries.to_vec(),
    })
}

#[allow(clippy::too_many_lines)]
fn historical_080_managed_files(host: UserHost) -> BTreeMap<PathBuf, PlannedFile> {
    let mut files = BTreeMap::new();
    match host {
        UserHost::Codex | UserHost::Claude => {
            let root = PathBuf::from(format!(
                ".hive/marketplaces/{}/plugins/aigent-hive",
                host.as_str()
            ));
            for &(name, skill, metadata) in &USER_080_SKILLS {
                files.insert(
                    root.join(format!("skills/{name}/SKILL.md")),
                    PlannedFile {
                        bytes: skill.to_vec(),
                        executable: false,
                        ownership: "immutable-plugin-package",
                    },
                );
                if host == UserHost::Codex {
                    files.insert(
                        root.join(format!("skills/{name}/agents/openai.yaml")),
                        PlannedFile {
                            bytes: metadata.to_vec(),
                            executable: false,
                            ownership: "immutable-plugin-package",
                        },
                    );
                }
            }
            for (relative, bytes, executable) in [
                (
                    ".codex-plugin/plugin.json",
                    USER_080_CODEX_PLUGIN_MANIFEST,
                    false,
                ),
                (
                    ".claude-plugin/plugin.json",
                    USER_080_CLAUDE_PLUGIN_MANIFEST,
                    false,
                ),
                (
                    "bin/hive-claude-usage-capture",
                    USER_080_CLAUDE_USAGE_CAPTURE,
                    true,
                ),
            ] {
                files.insert(
                    root.join(relative),
                    PlannedFile {
                        bytes: bytes.to_vec(),
                        executable,
                        ownership: "immutable-plugin-package",
                    },
                );
            }
            let marketplace = PathBuf::from(format!(
                ".hive/marketplaces/{}/{}",
                host.as_str(),
                if host == UserHost::Codex {
                    ".agents/plugins/marketplace.json"
                } else {
                    ".claude-plugin/marketplace.json"
                }
            ));
            files.insert(
                marketplace,
                PlannedFile {
                    bytes: if host == UserHost::Codex {
                        USER_080_CODEX_MARKETPLACE.to_vec()
                    } else {
                        USER_080_CLAUDE_MARKETPLACE.to_vec()
                    },
                    executable: false,
                    ownership: "host-adapter-metadata",
                },
            );
        }
        UserHost::Antigravity => {
            for &(name, skill, metadata) in &USER_080_SKILLS {
                for (relative, bytes, ownership) in [
                    (
                        PathBuf::from(ANTIGRAVITY_SOURCE_RELATIVE)
                            .join(format!("skills/{name}/SKILL.md")),
                        skill,
                        "immutable-plugin-package",
                    ),
                    (
                        PathBuf::from(ANTIGRAVITY_SOURCE_RELATIVE)
                            .join(format!("skills/{name}/agents/openai.yaml")),
                        metadata,
                        "immutable-plugin-package",
                    ),
                    (
                        PathBuf::from(format!(".gemini/config/skills/{name}/SKILL.md")),
                        skill,
                        "host-skill-projection",
                    ),
                    (
                        PathBuf::from(format!(".gemini/config/skills/{name}/agents/openai.yaml")),
                        metadata,
                        "host-skill-projection",
                    ),
                ] {
                    files.insert(
                        relative,
                        PlannedFile {
                            bytes: bytes.to_vec(),
                            executable: false,
                            ownership,
                        },
                    );
                }
            }
            files.insert(
                PathBuf::from(ANTIGRAVITY_SOURCE_RELATIVE).join("plugin.json"),
                PlannedFile {
                    bytes: USER_080_ANTIGRAVITY_PLUGIN_MANIFEST.to_vec(),
                    executable: false,
                    ownership: "immutable-plugin-package",
                },
            );
        }
    }
    files
}

fn historical_080_skill_paths(host: UserHost, name: &str) -> Vec<String> {
    retired_skill_artifact_paths(host, name)
}

fn retired_skill_artifact_paths(host: UserHost, name: &str) -> Vec<String> {
    match host {
        UserHost::Codex => vec![
            format!(".hive/marketplaces/codex/plugins/aigent-hive/skills/{name}/SKILL.md"),
            format!(
                ".hive/marketplaces/codex/plugins/aigent-hive/skills/{name}/agents/openai.yaml"
            ),
        ],
        UserHost::Claude => vec![format!(
            ".hive/marketplaces/claude/plugins/aigent-hive/skills/{name}/SKILL.md"
        )],
        UserHost::Antigravity => vec![
            format!("{ANTIGRAVITY_SOURCE_RELATIVE}/skills/{name}/SKILL.md"),
            format!("{ANTIGRAVITY_SOURCE_RELATIVE}/skills/{name}/agents/openai.yaml"),
            format!(".gemini/config/skills/{name}/SKILL.md"),
            format!(".gemini/config/skills/{name}/agents/openai.yaml"),
        ],
    }
}

fn historical_user_artifact_digest(
    version: &str,
    host: UserHost,
    path: &str,
) -> Option<&'static str> {
    let relative = match host {
        UserHost::Codex => path.strip_prefix(".hive/marketplaces/codex/plugins/aigent-hive/")?,
        UserHost::Claude => path.strip_prefix(".hive/marketplaces/claude/plugins/aigent-hive/")?,
        UserHost::Antigravity => path
            .strip_prefix(&format!("{ANTIGRAVITY_SOURCE_RELATIVE}/"))
            .or_else(|| path.strip_prefix(".gemini/config/"))?,
    };
    HISTORICAL_USER_PLUGIN_RELEASES
        .iter()
        .find(|(candidate, _)| *candidate == version)?
        .1
        .iter()
        .find_map(|(candidate, digest)| (*candidate == relative).then_some(*digest))
}

fn historical_09x_user_inventory(
    host: UserHost,
    request: &InventoryAuthentication<'_>,
) -> Option<AuthenticatedUserInventory> {
    let files = HISTORICAL_USER_PLUGIN_RELEASES
        .iter()
        .find(|(version, _)| *version == request.product_version)?
        .1;
    let expected_range = match host {
        UserHost::Codex => ">=0.145.0 <1.0.0",
        UserHost::Claude => ">=2.1.0 <3.0.0",
        UserHost::Antigravity
            if parse_three_part_version(request.product_version).ok()? >= (0, 15, 2) =>
        {
            ">=1.1.7 <2.0.0"
        }
        UserHost::Antigravity => ">=1.1.7 <1.2.0",
    };
    if request.installed_host_version_range != expected_range
        || !historical_guidance_path_allowed(host, &portable(request.installed_guidance_path))
        || request.installed_entries.is_empty()
        || request.source_release_digest
            != source_release_digest_from_entries(request.installed_entries)
        || !request
            .installed_entries
            .windows(2)
            .all(|pair| pair[0].path < pair[1].path)
    {
        return None;
    }

    for entry in request.installed_entries {
        match entry.ownership.as_str() {
            "immutable-plugin-package" | "host-skill-projection" => {
                let relative = historical_user_artifact_relative(host, &entry.path)?;
                let executable = relative.starts_with("bin/");
                if !historical_user_artifact_matches(
                    request.product_version,
                    host,
                    &entry.path,
                    &entry.digest,
                ) || entry.executable != executable
                    || entry.unix_mode != installed_unix_mode(executable)
                {
                    return None;
                }
            }
            "host-adapter-metadata" => {
                let (path, digest) = match host {
                    UserHost::Codex => (
                        ".hive/marketplaces/codex/.agents/plugins/marketplace.json",
                        USER_070_CODEX_MARKETPLACE_DIGEST.to_owned(),
                    ),
                    UserHost::Claude => {
                        let digest =
                            published_claude_marketplace_digest(request.product_version).to_owned();
                        (
                            ".hive/marketplaces/claude/.claude-plugin/marketplace.json",
                            digest,
                        )
                    }
                    UserHost::Antigravity => return None,
                };
                if entry.path != path
                    || entry.digest != digest
                    || entry.executable
                    || entry.unix_mode != installed_unix_mode(false)
                {
                    return None;
                }
            }
            "shared-marker" => {
                if entry.path != portable(request.installed_guidance_path) || entry.executable {
                    return None;
                }
            }
            "canonical-data-protected" => {
                if !historical_canonical_user_path(&entry.path) || entry.executable {
                    return None;
                }
            }
            _ => return None,
        }
    }

    if !historical_user_files_complete(
        host,
        request.product_version,
        request.installed_entries,
        files,
    ) {
        return None;
    }

    Some(AuthenticatedUserInventory {
        product_version: request.product_version.to_owned(),
        host,
        host_version_range: request.installed_host_version_range.to_owned(),
        source_release_digest: request.source_release_digest.to_owned(),
        guidance_path: portable(request.installed_guidance_path),
        entries: request.installed_entries.to_vec(),
    })
}

fn historical_user_files_complete(
    host: UserHost,
    version: &str,
    entries: &[UserOwnershipEntry],
    files: &[(&str, &str)],
) -> bool {
    // The caller authenticates every included byte. Require complete families
    // for the user's selected Skills, plus the release's required metadata.
    let selected_skills = entries
        .iter()
        .filter_map(|entry| historical_user_artifact_relative(host, &entry.path))
        .filter_map(|relative| relative.strip_prefix("skills/")?.split_once('/'))
        .map(|(name, _)| name)
        .collect::<BTreeSet<_>>();
    files.iter().all(|(relative, _)| {
        if !historical_user_artifact_required(host, relative) {
            return true;
        }
        if relative
            .strip_prefix("skills/")
            .and_then(|suffix| suffix.split_once('/'))
            .is_some_and(|(name, _)| !selected_skills.contains(name))
        {
            return true;
        }
        entries.iter().any(|entry| {
            historical_user_artifact_relative(host, &entry.path) == Some(*relative)
                && historical_user_artifact_matches(version, host, &entry.path, &entry.digest)
        })
    })
}

fn historical_user_artifact_matches(
    version: &str,
    host: UserHost,
    path: &str,
    digest: &str,
) -> bool {
    let Some(raw_digest) = historical_user_artifact_digest(version, host, path) else {
        return false;
    };
    if digest == raw_digest {
        return true;
    }
    let Some(relative) = historical_user_artifact_relative(host, path) else {
        return false;
    };
    let Some((name, suffix)) = relative
        .strip_prefix("skills/")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    let Some(source) = HISTORICAL_USER_SKILL_CONTENTS
        .iter()
        .find(|(release, _)| *release == version)
        .and_then(|(_, files)| files.iter().find(|(artifact, _)| *artifact == relative))
        .map(|(_, bytes)| *bytes)
    else {
        return false;
    };
    // Authenticate variants derived from embedded immutable public-release bytes only.
    // Installed metadata, or a self-consistent manifest, cannot authorize arbitrary bytes here;
    // `location_owned_user_inventory` accepts a self-consistent record only for bytes inside
    // Hive-only locations.
    [DescriptorLanguage::En, DescriptorLanguage::Ko]
        .into_iter()
        .any(|language| {
            hive_projection::historical_localized_builtin_artifacts(name, suffix, source, language)
                .iter()
                .any(|bytes| {
                    sha256_digest(bytes) == digest
                        || (Path::new(suffix)
                            .extension()
                            .and_then(OsStr::to_str)
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("ps1"))
                            && sha256_digest(
                                String::from_utf8_lossy(bytes)
                                    .replace("\r\n", "\n")
                                    .replace('\n', "\r\n")
                                    .as_bytes(),
                            ) == digest)
                })
        })
}

fn historical_user_artifact_required(host: UserHost, relative: &str) -> bool {
    if relative.starts_with("skills/") {
        // The projection writes Codex metadata for Codex and Antigravity, never for Claude.
        return host != UserHost::Claude || !relative.ends_with("/agents/openai.yaml");
    }
    match host {
        UserHost::Codex | UserHost::Claude => matches!(
            relative,
            ".codex-plugin/plugin.json"
                | ".claude-plugin/plugin.json"
                | "bin/hive-claude-usage-capture"
        ),
        UserHost::Antigravity => relative == "plugin.json",
    }
}

fn historical_user_artifact_relative(host: UserHost, path: &str) -> Option<&str> {
    match host {
        UserHost::Codex => path.strip_prefix(".hive/marketplaces/codex/plugins/aigent-hive/"),
        UserHost::Claude => path.strip_prefix(".hive/marketplaces/claude/plugins/aigent-hive/"),
        UserHost::Antigravity => path
            .strip_prefix(&format!("{ANTIGRAVITY_SOURCE_RELATIVE}/"))
            .or_else(|| path.strip_prefix(".gemini/config/")),
    }
}

fn historical_guidance_path(host: UserHost) -> String {
    match host {
        UserHost::Codex => ".codex/AGENTS.md",
        UserHost::Claude => ".claude/CLAUDE.md",
        UserHost::Antigravity => ".gemini/GEMINI.md",
    }
    .to_owned()
}

/// Whether a 0.9.0-0.16.1 release could have recorded `path` as its guidance file. Those
/// releases' `guidance_path` wrote Codex guidance to `.codex/AGENTS.override.md` whenever that
/// file was non-empty, and to `.codex/AGENTS.md` otherwise (#407 defect 2, OV170-206).
fn historical_guidance_path_allowed(host: UserHost, path: &str) -> bool {
    path == historical_guidance_path(host)
        || (host == UserHost::Codex && path == ".codex/AGENTS.override.md")
}

fn historical_canonical_user_path(path: &str) -> bool {
    matches!(
        path,
        ".hive/guides/discord-usage-notifications.html"
            | ".hive/knowledge/Raw/README.md"
            | ".hive/knowledge/Schema/schema.md"
            | ".hive/knowledge/Wiki/index.md"
            | ".hive/knowledge/Wiki/log.md"
            | ".hive/knowledge/suppression.yml"
    )
}

fn historical_080_required_paths(host: UserHost) -> Vec<String> {
    match host {
        UserHost::Codex | UserHost::Claude => {
            let host_name = host.as_str();
            let root = format!(".hive/marketplaces/{host_name}");
            let plugin = format!("{root}/plugins/aigent-hive");
            vec![
                format!("{plugin}/.codex-plugin/plugin.json"),
                format!("{plugin}/.claude-plugin/plugin.json"),
                format!("{plugin}/bin/hive-claude-usage-capture"),
                format!(
                    "{root}/{}",
                    if host == UserHost::Codex {
                        ".agents/plugins/marketplace.json"
                    } else {
                        ".claude-plugin/marketplace.json"
                    }
                ),
            ]
        }
        UserHost::Antigravity => {
            vec![format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json")]
        }
    }
}

fn historical_070_user_inventory(
    host: UserHost,
    installed_host_version_range: &str,
    guidance_path: &Path,
) -> Option<AuthenticatedUserInventory> {
    let supported_range = match host {
        UserHost::Codex => installed_host_version_range == ">=0.145.0 <1.0.0",
        UserHost::Claude => installed_host_version_range == ">=2.1.0 <3.0.0",
        UserHost::Antigravity => matches!(
            installed_host_version_range,
            ">=1.1.7 <1.2.0" | ">=1.1.7 <2.0.0"
        ),
    };
    if !supported_range {
        return None;
    }
    let guidance = portable(guidance_path);
    let valid_guidance = match host {
        UserHost::Codex => matches!(
            guidance.as_str(),
            ".codex/AGENTS.md" | ".codex/AGENTS.override.md"
        ),
        UserHost::Claude => guidance == ".claude/CLAUDE.md",
        UserHost::Antigravity => guidance == ".gemini/GEMINI.md",
    };
    if !valid_guidance {
        return None;
    }
    let mut entries = historical_070_host_entries(host);
    entries.push(historical_070_entry(
        guidance.clone(),
        "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
        false,
        "shared-marker",
    ));
    for path in [
        ".hive/knowledge/Raw/README.md",
        ".hive/knowledge/Schema/schema.md",
        ".hive/knowledge/Wiki/index.md",
        ".hive/knowledge/Wiki/log.md",
        ".hive/knowledge/suppression.yml",
    ] {
        entries.push(historical_070_entry(
            path.to_owned(),
            "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
            false,
            "canonical-data-protected",
        ));
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Some(AuthenticatedUserInventory {
        product_version: "0.7.0".to_owned(),
        host,
        host_version_range: installed_host_version_range.to_owned(),
        source_release_digest: source_release_digest_from_entries(&entries),
        guidance_path: guidance,
        entries,
    })
}

fn historical_070_entry(
    path: String,
    digest: &str,
    executable: bool,
    ownership: &str,
) -> UserOwnershipEntry {
    UserOwnershipEntry {
        path,
        digest: digest.to_owned(),
        executable,
        unix_mode: installed_unix_mode(executable),
        ownership: ownership.to_owned(),
    }
}

fn historical_070_host_entries(host: UserHost) -> Vec<UserOwnershipEntry> {
    let mut entries = Vec::new();
    match host {
        UserHost::Codex | UserHost::Claude => {
            let host_name = host.as_str();
            let root = format!(".hive/marketplaces/{host_name}");
            let plugin = format!("{root}/plugins/aigent-hive");
            for (skill, digest) in LEGACY_ANTIGRAVITY_070_SKILLS {
                entries.push(historical_070_entry(
                    format!("{plugin}/skills/{skill}/SKILL.md"),
                    digest,
                    false,
                    "immutable-plugin-package",
                ));
            }
            entries.extend([
                historical_070_entry(
                    format!("{plugin}/.codex-plugin/plugin.json"),
                    USER_070_CODEX_PLUGIN_DIGEST,
                    false,
                    "immutable-plugin-package",
                ),
                historical_070_entry(
                    format!("{plugin}/.claude-plugin/plugin.json"),
                    USER_070_CLAUDE_PLUGIN_DIGEST,
                    false,
                    "immutable-plugin-package",
                ),
                historical_070_entry(
                    format!("{plugin}/bin/hive-claude-usage-capture"),
                    USER_070_CLAUDE_CAPTURE_DIGEST,
                    true,
                    "immutable-plugin-package",
                ),
                historical_070_entry(
                    match host {
                        UserHost::Codex => format!("{root}/.agents/plugins/marketplace.json"),
                        UserHost::Claude => {
                            format!("{root}/.claude-plugin/marketplace.json")
                        }
                        UserHost::Antigravity => unreachable!(),
                    },
                    match host {
                        UserHost::Codex => USER_070_CODEX_MARKETPLACE_DIGEST,
                        UserHost::Claude => USER_070_CLAUDE_MARKETPLACE_DIGEST,
                        UserHost::Antigravity => unreachable!(),
                    },
                    false,
                    "host-adapter-metadata",
                ),
            ]);
        }
        UserHost::Antigravity => {
            for (skill, digest) in LEGACY_ANTIGRAVITY_070_SKILLS {
                entries.push(historical_070_entry(
                    format!("{ANTIGRAVITY_SOURCE_RELATIVE}/skills/{skill}/SKILL.md"),
                    digest,
                    false,
                    "immutable-plugin-package",
                ));
                entries.push(historical_070_entry(
                    format!(".gemini/config/skills/{skill}/SKILL.md"),
                    digest,
                    false,
                    "host-skill-projection",
                ));
            }
            entries.push(historical_070_entry(
                format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json"),
                LEGACY_ANTIGRAVITY_070_MANIFEST_DIGEST,
                false,
                "immutable-plugin-package",
            ));
        }
    }
    entries
}

fn historical_user_inventory(host: UserHost) -> AuthenticatedUserInventory {
    const HISTORICAL_VERSION: &str = "0.6.0";
    let guidance_path = match host {
        UserHost::Codex => ".codex/AGENTS.md",
        UserHost::Claude => ".claude/CLAUDE.md",
        UserHost::Antigravity => ".gemini/GEMINI.md",
    };
    let entries = ownership_entries(&historical_user_files(host));
    AuthenticatedUserInventory {
        product_version: HISTORICAL_VERSION.to_owned(),
        host,
        host_version_range: match host {
            UserHost::Antigravity => ">=2.3.1 <3.0.0",
            UserHost::Codex | UserHost::Claude => host.version_range(),
        }
        .to_owned(),
        source_release_digest: source_release_digest_from_entries(&entries),
        guidance_path: guidance_path.to_owned(),
        entries,
    }
}

fn legacy_antigravity_directory_scan_inventory() -> AuthenticatedUserInventory {
    const VERSION: &str = "0.7.0";
    let entry = |path: String, digest: &str, ownership: &str| UserOwnershipEntry {
        path,
        digest: digest.to_owned(),
        executable: false,
        unix_mode: installed_unix_mode(false),
        ownership: ownership.to_owned(),
    };
    let mut entries = vec![entry(
        ".gemini/config/plugins/aigent-hive/plugin.json".to_owned(),
        LEGACY_ANTIGRAVITY_070_MANIFEST_DIGEST,
        "immutable-plugin-package",
    )];
    for (skill, digest) in LEGACY_ANTIGRAVITY_070_SKILLS {
        entries.push(entry(
            format!(".gemini/config/plugins/aigent-hive/skills/{skill}/SKILL.md"),
            digest,
            "immutable-plugin-package",
        ));
        entries.push(entry(
            format!(".gemini/config/skills/{skill}/SKILL.md"),
            digest,
            "host-skill-projection",
        ));
    }
    for (path, ownership) in [
        (".gemini/GEMINI.md", "shared-marker"),
        (".hive/knowledge/Raw/README.md", "canonical-data-protected"),
        (
            ".hive/knowledge/Schema/schema.md",
            "canonical-data-protected",
        ),
        (".hive/knowledge/Wiki/index.md", "canonical-data-protected"),
        (".hive/knowledge/Wiki/log.md", "canonical-data-protected"),
        (
            ".hive/knowledge/suppression.yml",
            "canonical-data-protected",
        ),
    ] {
        entries.push(entry(
            path.to_owned(),
            "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
            ownership,
        ));
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let source_release_digest = source_release_digest_from_entries(&entries);
    debug_assert_eq!(source_release_digest, LEGACY_ANTIGRAVITY_070_SOURCE_DIGEST);
    AuthenticatedUserInventory {
        product_version: VERSION.to_owned(),
        host: UserHost::Antigravity,
        host_version_range: ">=2.3.1 <3.0.0".to_owned(),
        source_release_digest,
        guidance_path: ".gemini/GEMINI.md".to_owned(),
        entries,
    }
}

fn historical_user_files(host: UserHost) -> BTreeMap<PathBuf, PlannedFile> {
    const HISTORICAL_PLUGIN_MANIFEST: &[u8] = b"{\"name\":\"aigent-hive\",\"version\":\"0.6.0\"}\n";
    const HISTORICAL_RETIRED_SKILL: &[u8] =
        b"#!/bin/sh\nprintf '%s\\n' 'retired Hive 0.6.0 skill'\n";
    let (plugin_path, retired_skill_path) = match host {
        UserHost::Codex => (
            ".hive/marketplaces/codex/plugins/aigent-hive/.codex-plugin/plugin.json",
            ".hive/marketplaces/codex/plugins/aigent-hive/bin/hive-retired-skill",
        ),
        UserHost::Claude => (
            ".hive/marketplaces/claude/plugins/aigent-hive/.claude-plugin/plugin.json",
            ".hive/marketplaces/claude/plugins/aigent-hive/bin/hive-retired-skill",
        ),
        UserHost::Antigravity => (
            ".gemini/config/plugins/aigent-hive/plugin.json",
            ".gemini/config/plugins/aigent-hive/bin/hive-retired-skill",
        ),
    };
    BTreeMap::from([
        (
            PathBuf::from(plugin_path),
            PlannedFile {
                bytes: HISTORICAL_PLUGIN_MANIFEST.to_vec(),
                executable: false,
                ownership: "immutable-plugin-package",
            },
        ),
        (
            PathBuf::from(retired_skill_path),
            PlannedFile {
                bytes: HISTORICAL_RETIRED_SKILL.to_vec(),
                executable: true,
                ownership: "immutable-plugin-package",
            },
        ),
        (
            PathBuf::from(".hive/historical-shared-marker.md"),
            PlannedFile {
                bytes: b"historical shared marker\n".to_vec(),
                executable: false,
                ownership: "shared-marker",
            },
        ),
        (
            PathBuf::from(".hive/knowledge/historical-protected.md"),
            PlannedFile {
                bytes: b"historical protected knowledge\n".to_vec(),
                executable: false,
                ownership: "canonical-data-protected",
            },
        ),
    ])
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
const fn installed_unix_mode(executable: bool) -> Option<u32> {
    Some(if executable { 0o755 } else { 0o644 })
}

#[cfg(not(unix))]
const fn installed_unix_mode(_executable: bool) -> Option<u32> {
    None
}

#[cfg(unix)]
const fn installed_file_permissions(executable: bool) -> FilePermissions {
    FilePermissions {
        executable,
        unix_mode: installed_unix_mode(executable),
    }
}

#[cfg(not(unix))]
const fn installed_file_permissions(_executable: bool) -> FilePermissions {
    FilePermissions {
        executable: true,
        unix_mode: None,
    }
}

fn changed_paths(
    current: &BTreeMap<PathBuf, Option<Vec<u8>>>,
    root: &Dir,
    files: &BTreeMap<PathBuf, PlannedFile>,
    retired_files: &BTreeMap<PathBuf, RetiredFile>,
) -> Result<Vec<String>, InstallError> {
    let mut changed = Vec::new();
    for (relative, planned) in files {
        let bytes = current.get(relative).ok_or_else(|| {
            InstallError::Internal(format!(
                "planned snapshot is missing: {}",
                relative.display()
            ))
        })?;
        if bytes.as_deref() != Some(planned.bytes.as_slice())
            || (planned.executable && !is_executable(root, relative)?)
        {
            changed.push(portable(relative));
        }
    }
    changed.extend(retired_files.keys().map(|relative| portable(relative)));
    changed.sort();
    Ok(changed)
}

fn snapshot_operation_paths(
    root: &Dir,
    files: &BTreeMap<PathBuf, PlannedFile>,
    retired_files: &BTreeMap<PathBuf, RetiredFile>,
) -> Result<BTreeMap<PathBuf, Option<Vec<u8>>>, InstallError> {
    let mut paths = files
        .keys()
        .map(|relative| {
            read_optional_regular(root, relative, MAX_USER_FILE_BYTES)
                .map(|bytes| (relative.clone(), bytes))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    paths.extend(
        retired_files
            .iter()
            .map(|(relative, retired)| (relative.clone(), Some(retired.bytes.clone()))),
    );
    Ok(paths)
}

fn snapshot_operation_permissions(
    root: &Dir,
    paths: &BTreeMap<PathBuf, Option<Vec<u8>>>,
    retired_files: &BTreeMap<PathBuf, RetiredFile>,
) -> Result<BTreeMap<PathBuf, Option<FilePermissions>>, InstallError> {
    #[cfg(unix)]
    let mut permissions = snapshot_permissions(root, paths)?;
    #[cfg(not(unix))]
    let permissions = snapshot_permissions(root, paths)?;
    #[cfg(unix)]
    permissions.extend(
        retired_files
            .iter()
            .map(|(relative, retired)| (relative.clone(), Some(retired.permissions))),
    );
    #[cfg(not(unix))]
    let _ = retired_files;
    Ok(permissions)
}

fn snapshot_permissions(
    root: &Dir,
    paths: &BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> Result<BTreeMap<PathBuf, Option<FilePermissions>>, InstallError> {
    paths
        .iter()
        .map(|(relative, bytes)| {
            bytes
                .as_ref()
                .map(|_| file_permissions(root, relative))
                .transpose()
                .map(|permissions| (relative.clone(), permissions))
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
fn apply_plan(
    arguments: &UserArguments,
    plan: &mut UserPlan,
    codex_state_before: Option<CodexHostState>,
    claude_state_before: Option<ClaudeHostState>,
    antigravity_state_before: Option<AntigravityHostState>,
) -> Result<UserTransaction, InstallError> {
    let journal_relative = transaction_journal_relative(arguments.host);
    ensure_no_open_transaction(arguments, &journal_relative)?;
    let backup_relative = new_backup_relative(arguments.host)?;
    let snapshots = preflight_plan(&arguments.root_cap, plan)?;
    let index_existed = root_index_exists(&arguments.root_cap)?;
    let mut backup_entries = Vec::new();
    let mut activated_snapshots = Vec::new();
    for (relative, existing, permissions) in &snapshots {
        if let Some(bytes) = existing.as_ref() {
            let backup_path = backup_relative.join("files").join(relative);
            write_atomic_with_permissions(
                &arguments.root_cap,
                &backup_path,
                bytes,
                *permissions,
                None,
                None,
            )?;
        }
        backup_entries.push(UserBackupEntry {
            path: portable(relative),
            existed: existing.is_some(),
            digest: existing.as_ref().map(|bytes| sha256_digest(bytes)),
            installed_digest: plan
                .files
                .get(relative)
                .map(|planned| sha256_digest(&planned.bytes))
                .or_else(|| {
                    plan.deferred_projection
                        .changes
                        .iter()
                        .find(|change| change.path == *relative)
                        .and_then(|change| change.after.as_deref())
                        .map(sha256_digest)
                }),
            installed_executable: plan
                .files
                .get(relative)
                .map(|planned| installed_file_permissions(planned.executable).executable)
                .or_else(|| {
                    plan.deferred_projection
                        .changes
                        .iter()
                        .find(|change| change.path == *relative)
                        .and_then(|change| change.after.as_ref())
                        .map(|_| false)
                }),
            installed_unix_mode: plan
                .files
                .get(relative)
                .and_then(|planned| installed_file_permissions(planned.executable).unix_mode)
                .or_else(|| {
                    plan.deferred_projection
                        .changes
                        .iter()
                        .find(|change| change.path == *relative)
                        .and_then(|change| change.after.as_ref())
                        .and_then(|_| installed_file_permissions(false).unix_mode)
                }),
            executable: permissions.executable,
            unix_mode: permissions.unix_mode,
        });
    }
    let mut backup = UserBackupManifest {
        schema_version: 2,
        host: arguments.host,
        plan_digest: plan.plan_digest.clone(),
        host_mutations: Vec::new(),
        index_existed,
        index_removal: None,
        codex_state_before,
        claude_state_before,
        antigravity_state_before,
        host_owned_state: None,
        pending_host_transition: None,
        codex_plugin_was_latent_before_marketplace_add: false,
        entries: backup_entries,
    };
    persist_backup(arguments, &backup_relative, &backup)?;
    let journal = UserTransactionJournal {
        schema_version: 1,
        host: arguments.host,
        plan_digest: plan.plan_digest.clone(),
        backup: portable(&backup_relative),
    };
    write_atomic(
        &arguments.root_cap,
        &journal_relative,
        &json_line(&journal)?,
        false,
        None,
        None,
    )?;

    let backup_text = portable(&backup_relative);
    if let Some(manifest_file) = plan.files.get_mut(&plan.manifest_relative) {
        let mut manifest: UserOwnershipManifest = serde_json::from_slice(&manifest_file.bytes)
            .map_err(|error| {
                InstallError::Internal(format!("cannot decode planned ownership manifest: {error}"))
            })?;
        manifest.last_backup = Some(backup_text.clone());
        manifest_file.bytes = json_line(&manifest)?;
        if let Some(entry) = backup
            .entries
            .iter_mut()
            .find(|entry| entry.path == portable(&plan.manifest_relative))
        {
            entry.installed_digest = Some(sha256_digest(&manifest_file.bytes));
        }
        persist_backup(arguments, &backup_relative, &backup)?;
    }
    for (relative, existing, permissions) in &snapshots {
        if plan
            .deferred_projection
            .changes
            .iter()
            .any(|change| change.path == *relative)
        {
            continue;
        }
        let expected = existing.as_deref();
        let expected_permissions = existing.as_ref().map(|_| *permissions);
        let result = if let Some(file) = plan.files.get(relative) {
            write_atomic(
                &arguments.root_cap,
                relative,
                &file.bytes,
                file.executable,
                expected,
                expected_permissions,
            )
        } else if plan.retired_files.contains_key(relative) {
            remove_regular_if_exists(
                &arguments.root_cap,
                relative,
                expected,
                expected_permissions,
            )
        } else {
            Err(InstallError::Internal(format!(
                "planned snapshot has no activation operation: {}",
                relative.display()
            )))
        };
        if let Err(error) = result {
            let rollback_scope = if matches!(error, InstallError::Conflict(_)) {
                &activated_snapshots
            } else {
                &snapshots
            };
            if let Err(rollback) =
                rollback_snapshots(&arguments.root_cap, rollback_scope, &plan.files)
            {
                return Err(InstallError::Internal(format!(
                    "{}; filesystem rollback also failed: {}",
                    error.message(),
                    rollback.message()
                )));
            }
            if let Err(cleanup) = remove_transaction_journal(arguments, &journal_relative) {
                return Err(InstallError::Internal(format!(
                    "{}; rollback journal cleanup failed: {}",
                    error.message(),
                    cleanup.message()
                )));
            }
            return Err(error);
        }
        activated_snapshots.push((relative.clone(), existing.clone(), *permissions));
    }
    if let Err(error) = prune_empty_owned_ancestors(
        &arguments.root_cap,
        plan.retired_files.keys().map(PathBuf::as_path),
    ) {
        if let Err(rollback) = rollback_snapshots(&arguments.root_cap, &snapshots, &plan.files) {
            return Err(InstallError::Internal(format!(
                "{}; filesystem rollback also failed: {}",
                error.message(),
                rollback.message()
            )));
        }
        if let Err(cleanup) = remove_transaction_journal(arguments, &journal_relative) {
            return Err(InstallError::Internal(format!(
                "{}; rollback journal cleanup failed: {}",
                error.message(),
                cleanup.message()
            )));
        }
        return Err(error);
    }
    Ok(UserTransaction {
        backup_relative,
        journal_relative,
        backup,
    })
}

fn preflight_plan(root: &Dir, plan: &UserPlan) -> Result<Vec<PlannedSnapshot>, InstallError> {
    let mut snapshots = Vec::with_capacity(plan.files.len() + plan.retired_files.len());
    for relative in plan.expected_before.keys() {
        validate_relative(relative)?;
        let existing = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?;
        let permissions = existing
            .as_ref()
            .map(|_| file_permissions(root, relative))
            .transpose()?;
        if plan.expected_before.get(relative) != Some(&existing)
            || plan.expected_permissions.get(relative) != Some(&permissions)
        {
            return Err(InstallError::Conflict(format!(
                "user installation path changed after planning: {}",
                relative.display()
            )));
        }
        snapshots.push((relative.clone(), existing, permissions.unwrap_or_default()));
    }
    Ok(snapshots)
}

fn ensure_no_open_transaction(
    arguments: &UserArguments,
    journal_relative: &Path,
) -> Result<(), InstallError> {
    settle_transaction_record_claim(
        &arguments.root_cap,
        journal_relative,
        TransactionRecord::Journal,
    )?;
    if read_optional_regular(&arguments.root_cap, journal_relative, MAX_USER_FILE_BYTES)?.is_some()
    {
        return Err(InstallError::Conflict(format!(
            "unfinished {} user installation requires --recover",
            arguments.host.as_str()
        )));
    }
    Ok(())
}

fn has_open_transaction(arguments: &UserArguments) -> Result<bool, InstallError> {
    has_open_transaction_at(&arguments.root_cap, arguments.host)
}

/// Reads only, so a session start, `--validate` or `--dry-run` may ask without the setup lock. A
/// journal counts while it is in its place: one that is only staged was never seen, and one that
/// is only moved aside is being deleted as the last step.
fn has_open_transaction_at(root: &Dir, host: UserHost) -> Result<bool, InstallError> {
    let journal = transaction_journal_relative(host);
    open_when_unreadable(read_optional_regular(root, &journal, MAX_USER_FILE_BYTES))
}

/// Something that is no journal lies in its place: recovery sets it aside (OV170-337).
fn open_when_unreadable(read: Result<Option<Vec<u8>>, InstallError>) -> Result<bool, InstallError> {
    match read {
        Ok(journal) => Ok(journal.is_some()),
        Err(InstallError::Conflict(_) | InstallError::Verification(_)) => Ok(true),
        Err(error) => Err(error),
    }
}

/// The same after ending a journal write that was cut off. The caller holds the setup lock.
fn settle_open_transaction(root: &Dir, host: UserHost) -> Result<bool, InstallError> {
    let journal = transaction_journal_relative(host);
    open_when_unreadable(
        settle_transaction_record_claim(root, &journal, TransactionRecord::Journal)
            .and_then(|()| read_optional_regular(root, &journal, MAX_USER_FILE_BYTES)),
    )
}

fn has_recoverable_dangling_codex_marketplace(
    arguments: &UserArguments,
) -> Result<bool, InstallError> {
    if arguments.host != UserHost::Codex || !has_open_transaction(arguments)? {
        return Ok(false);
    }
    let journal_relative = transaction_journal_relative(arguments.host);
    // A damaged journal names no backup; the apply sets it aside.
    let Ok(Some(journal)) = read_transaction_journal(arguments, &journal_relative) else {
        return Ok(false);
    };
    let backup_relative = PathBuf::from(journal.backup);
    // Reads only: a dry run holds no setup lock. A rewrite that was cut off left the earlier copy
    // in its claim folder, where the recovery takes it from too.
    let manifest = backup_relative.join("manifest.json");
    let moved_aside = manifest
        .with_file_name(claim_name(&manifest))
        .join("claimed.bin");
    let backup_bytes =
        match read_optional_regular(&arguments.root_cap, &manifest, MAX_USER_FILE_BYTES)? {
            Some(bytes) => Some(bytes),
            None => read_optional_regular(&arguments.root_cap, &moved_aside, MAX_USER_FILE_BYTES)?,
        }
        .ok_or_else(|| InstallError::Verification("user backup manifest is missing".to_owned()))?;
    let backup: UserBackupManifest = serde_json::from_slice(&backup_bytes)
        .map_err(|_| InstallError::Verification("user backup manifest is malformed".to_owned()))?;
    if journal.plan_digest != backup.plan_digest {
        return Err(InstallError::Verification(
            "user transaction journal does not match its backup".to_owned(),
        ));
    }
    is_recoverable_dangling_codex_marketplace(arguments, &backup)
}

fn rollback_snapshots(
    root: &Dir,
    snapshots: &[(PathBuf, Option<Vec<u8>>, FilePermissions)],
    installed: &BTreeMap<PathBuf, PlannedFile>,
) -> Result<(), InstallError> {
    for (relative, bytes, permissions) in snapshots.iter().rev() {
        let installed_file = installed.get(relative);
        let installed_bytes = installed_file.map(|file| file.bytes.as_slice());
        let installed_permissions = installed_file.map(|file| FilePermissions {
            executable: file.executable,
            unix_mode: installed_unix_mode(file.executable),
        });
        let current = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?;
        let current_permissions = current
            .as_ref()
            .map(|_| file_permissions(root, relative))
            .transpose()?;
        let prior_permissions = bytes.as_ref().map(|_| *permissions);
        if current == *bytes && current_permissions == prior_permissions {
            continue;
        }
        if current.as_deref() != installed_bytes || current_permissions != installed_permissions {
            return Err(InstallError::Conflict(format!(
                "rollback preserved concurrently changed user path: {}",
                relative.display()
            )));
        }
        match bytes {
            Some(bytes) => {
                write_atomic_with_permissions(
                    root,
                    relative,
                    bytes,
                    *permissions,
                    installed_bytes,
                    installed_permissions,
                )?;
            }
            None => {
                remove_regular_if_exists(root, relative, installed_bytes, installed_permissions)?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn recover(
    arguments: &UserArguments,
    runner: &impl CommandRunner,
) -> Result<ActionResult, InstallError> {
    let manifest_relative =
        PathBuf::from(format!(".hive/install/{}.json", arguments.host.as_str()));
    let journal_relative = transaction_journal_relative(arguments.host);
    let read = settle_transaction_record_claim(
        &arguments.root_cap,
        &journal_relative,
        TransactionRecord::Journal,
    )
    .and_then(|()| read_transaction_journal(arguments, &journal_relative));
    let journal = match read {
        Ok(journal) => journal,
        Err(InstallError::Internal(error)) => return Err(InstallError::Internal(error)),
        // OV170-337: a journal that does not read names no backup, so nothing can be undone.
        // What is on disk is settled as it is and the install goes on from there.
        Err(error) => {
            settle_interrupted_files(arguments)?;
            return archive_unrecoverable_journal(arguments, &journal_relative, error.message());
        }
    };
    let backup_relative = if let Some(journal) = journal.as_ref() {
        PathBuf::from(&journal.backup)
    } else {
        if end_interrupted_replacement(arguments)?.0 {
            return Ok(interrupted_install_settled(arguments));
        }
        let manifest =
            read_installed_manifest(&arguments.root_cap, &manifest_relative, arguments.host)?
                .ok_or_else(|| {
                    InstallError::Input("no user installation is available to recover".to_owned())
                })?;
        manifest
            .last_backup
            .as_deref()
            .ok_or_else(|| {
                InstallError::Input("user installation has no recoverable backup".to_owned())
            })
            .map(PathBuf::from)?
    };
    validate_relative(&backup_relative)?;
    let read = settle_transaction_record_claim(
        &arguments.root_cap,
        &backup_relative.join("manifest.json"),
        TransactionRecord::BackupManifest,
    )
    .and_then(|()| read_recovery_backup(arguments, &backup_relative, journal.as_ref()))
    .and_then(|backup| {
        validate_host_recovery_preconditions(arguments, &backup)?;
        Ok(backup)
    });
    let mut backup = match read {
        Ok(backup) => backup,
        // U6 (#407 defect 5): a journal whose backup record is missing or unusable can never be
        // compensated, so keeping it would stop every later update of this host at the same
        // place. It is set aside instead and the following update reconciles the host. While
        // the host program is unavailable its state cannot even be inspected, so the
        // transaction stays open with its host until then (OV170-085 B5).
        Err(InstallError::Verification(reason) | InstallError::Conflict(reason))
            if journal.is_some() =>
        {
            if runner.qualify(host_program(arguments.host)).is_err() {
                return Err(InstallError::Verification(reason));
            }
            settle_interrupted_files(arguments)?;
            return archive_unrecoverable_journal(arguments, &journal_relative, &reason);
        }
        Err(error) => return Err(error),
    };
    if !backup.host_mutations.is_empty() || backup.pending_host_transition.is_some() {
        pending_host::refuse_while_in_use(&arguments.user_root, selected_host(arguments.host))?;
    }
    let qualified = qualify_recovery_host(arguments, &backup, runner);
    if journal.is_none()
        && (!backup.host_mutations.is_empty() || backup.pending_host_transition.is_some())
    {
        let recovery_journal = UserTransactionJournal {
            schema_version: 1,
            host: arguments.host,
            plan_digest: backup.plan_digest.clone(),
            backup: portable(&backup_relative),
        };
        write_atomic(
            &arguments.root_cap,
            &journal_relative,
            &json_line(&recovery_journal)?,
            false,
            None,
            None,
        )?;
    }
    let executable = match qualified {
        Ok(executable) => executable,
        Err(InstallError::Unsupported(reason)) => {
            return Err(recover_hive_files_without_host(
                arguments,
                &backup_relative,
                &backup,
                &reason,
            ));
        }
        Err(error) => return Err(error),
    };
    restore_missing_codex_marketplace_manifest(arguments, &backup)?;
    let compensated = (|| {
        if backup.pending_host_transition.is_some() {
            let executable = executable.as_ref().ok_or_else(|| {
                InstallError::Internal("qualified recovery host executable is missing".to_owned())
            })?;
            resolve_pending_host_transition(
                arguments,
                &backup_relative,
                &mut backup,
                executable,
                runner,
                true,
            )?;
        }
        compensate_host_mutations(
            arguments,
            &backup_relative,
            &mut backup,
            executable.as_ref(),
            runner,
            true,
        )
    })();
    match compensated {
        Ok(()) => {}
        // U6 (#407 defect 5, ADR-0031): the host changed after this transaction, so the strict
        // compensation cannot run and keeping the record would stop every later update here.
        // An apply goes on from the files as they are (OV170-337); only an explicit recovery
        // reports that it could not undo the transaction.
        // The same holds for a check that fails the same way each time, such as an earlier plugin
        // source that is gone (OV170-374). A host that does not answer keeps its transaction.
        Err(InstallError::Conflict(reason) | InstallError::Verification(reason))
            if journal.is_some()
                && arguments.mode == UserMode::Apply
                && !is_unresponsive_host_probe(&reason) =>
        {
            settle_interrupted_files(arguments)?;
            return archive_unrestorable_transaction(
                arguments,
                &journal_relative,
                &backup_relative,
                &backup,
                &reason,
            );
        }
        Err(InstallError::Conflict(reason)) => {
            return Err(archive_conflicted_transaction(
                arguments,
                &journal_relative,
                &backup_relative,
                &backup,
                journal.is_some(),
                &reason,
            ));
        }
        Err(error) => return Err(error),
    }
    let changed = match restore_backup_files(arguments, &backup_relative, &backup) {
        Ok(changed) => changed,
        // OV170-328: a file changed after the interruption, or a backup copy is unusable. The
        // strict restore would stop at the same place forever, so what is on disk is settled
        // as it is, changes of the user included, and the caller's install continues from it.
        Err(InstallError::Conflict(reason) | InstallError::Verification(reason))
            if journal.is_some() =>
        {
            settle_interrupted_files(arguments)?;
            return archive_unrestorable_transaction(
                arguments,
                &journal_relative,
                &backup_relative,
                &backup,
                &reason,
            );
        }
        Err(error) => return Err(error),
    };
    restore_root_index_after_rollback(arguments, &backup_relative, &backup)?;
    realign_claude_plugin_version(arguments, &backup, executable.as_ref(), runner)?;
    let recovered_backup_bytes = read_optional_regular(
        &arguments.root_cap,
        &backup_relative.join("manifest.json"),
        MAX_USER_FILE_BYTES,
    )?
    .ok_or_else(|| {
        InstallError::Verification("user backup manifest disappeared during recovery".to_owned())
    })?;
    remove_transaction_journal(arguments, &journal_relative)?;
    let digest = sha256_digest(&recovered_backup_bytes);
    Ok(ActionResult {
        schema_version: 1,
        action: "RecoverHiveUser",
        status: "success",
        exit_code: 0,
        code: "hive.user-install-recovered",
        message: "user-scope Hive installation recovered from the latest backup".to_owned(),
        changed_paths: changed,
        evidence: vec![Evidence {
            kind: "file",
            locator: portable(&backup_relative.join("manifest.json")),
            digest,
        }],
        next_action: Some(format!(
            "run hive install --scope user --host {} --validate --output json",
            arguments.host.as_str()
        )),
        data: Some(json!({"host": arguments.host.as_str()})),
    })
}

fn read_recovery_backup(
    arguments: &UserArguments,
    backup_relative: &Path,
    journal: Option<&UserTransactionJournal>,
) -> Result<UserBackupManifest, InstallError> {
    let backup_bytes = read_optional_regular(
        &arguments.root_cap,
        &backup_relative.join("manifest.json"),
        MAX_USER_FILE_BYTES,
    )?
    .ok_or_else(|| InstallError::Verification("user backup manifest is missing".to_owned()))?;
    parse_recovery_backup(&backup_bytes, arguments.host, journal)
}

fn parse_recovery_backup(
    backup_bytes: &[u8],
    host: UserHost,
    journal: Option<&UserTransactionJournal>,
) -> Result<UserBackupManifest, InstallError> {
    let backup: UserBackupManifest = serde_json::from_slice(backup_bytes)
        .map_err(|_| InstallError::Verification("user backup manifest is malformed".to_owned()))?;
    if !(1..=3).contains(&backup.schema_version)
        || backup.host != host
        || (backup.schema_version == 3) != backup.index_removal.is_some()
    {
        return Err(InstallError::Verification(
            "user backup manifest binding is invalid".to_owned(),
        ));
    }
    if journal.is_some_and(|journal| journal.plan_digest != backup.plan_digest) {
        return Err(InstallError::Verification(
            "user transaction journal does not match its backup".to_owned(),
        ));
    }
    Ok(backup)
}

/// U3 corpus test entry: reads a user-install backup manifest as recovery does, bound to the
/// host it names. Returns its `schema_version`.
#[cfg(test)]
pub(crate) fn reads_user_backup_manifest(bytes: &[u8]) -> Result<u32, String> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let host: UserHost =
        serde_json::from_value(value["host"].clone()).map_err(|error| error.to_string())?;
    parse_recovery_backup(bytes, host, None)
        .map(|backup| backup.schema_version)
        .map_err(|error| error.message().to_owned())
}

/// OV170-328: ends replacements that were cut off after their journal was gone and brings the
/// install record in line with the files. Returns whether there was one, and the rebuilt record.
fn end_interrupted_replacement(
    arguments: &UserArguments,
) -> Result<(bool, Option<record_recovery::Recovered>), InstallError> {
    let (user_root, root) = (&arguments.user_root, &arguments.root_cap);
    if pending_host::copy_is_away(root, selected_host(arguments.host))
        || !claim_recovery::settle(user_root, root, arguments.host)?
    {
        return Ok((false, None));
    }
    let recovered = record_recovery::heal_interrupted(user_root, arguments.host)?;
    user_edits::settle_host(root, arguments.host, true)?;
    Ok((true, recovered))
}

/// The same before a journal that cannot be followed is set aside: files of the old and the new
/// release may lie side by side even where no replacement was cut off.
fn settle_interrupted_files(arguments: &UserArguments) -> Result<(), InstallError> {
    let (user_root, root) = (&arguments.user_root, &arguments.root_cap);
    // A copy set aside for a skipped host would look like files the user deleted.
    pending_host::restore(user_root, selected_host(arguments.host))
        .map_err(InstallError::Conflict)?;
    claim_recovery::settle(user_root, root, arguments.host)?;
    record_recovery::heal_interrupted(user_root, arguments.host)?;
    user_edits::settle_host(root, arguments.host, true)
}

fn interrupted_install_settled(arguments: &UserArguments) -> ActionResult {
    let host = arguments.host.as_str();
    ActionResult {
        schema_version: 1,
        action: "RecoverHiveUser",
        status: "success",
        exit_code: 0,
        code: "hive.user-install-interruption-settled",
        message: format!("the interrupted {host} install was cleaned up"),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some("run hive update to finish the installation".to_owned()),
        data: Some(json!({"host": host})),
    }
}

/// Keeps the backup of a transaction whose files cannot be restored, sets its journal aside and
/// lets the install go on from the settled files.
fn archive_unrestorable_transaction(
    arguments: &UserArguments,
    journal_relative: &Path,
    backup_relative: &Path,
    backup: &UserBackupManifest,
    reason: &str,
) -> Result<ActionResult, InstallError> {
    let message = archive_conflicted_transaction_inner(
        arguments,
        journal_relative,
        backup_relative,
        backup,
        true,
        reason,
    )?;
    Ok(ActionResult {
        code: TRANSACTION_ARCHIVED,
        message,
        ..interrupted_install_settled(arguments)
    })
}

/// Back up the journal, move it to `.hive/quarantine/`, and report that this host's open
/// transaction was closed without compensation; the next update recomputes the host state.
fn archive_unrecoverable_journal(
    arguments: &UserArguments,
    journal_relative: &Path,
    reason: &str,
) -> Result<ActionResult, InstallError> {
    let (moved, paths) = set_journal_aside(&arguments.root_cap, journal_relative, reason)?;
    let host = arguments.host.as_str();
    Ok(ActionResult {
        schema_version: 1,
        action: "RecoverHiveUser",
        status: "success",
        exit_code: 0,
        code: TRANSACTION_ARCHIVED,
        message: format!(
            "the open {host} transaction could not be recovered ({reason}); its record was set \
             aside and the next update reconciles {host}"
        ),
        changed_paths: paths,
        evidence: Vec::new(),
        next_action: Some(format!(
            "run hive install --scope user --host {host} --validate --output json"
        )),
        data: Some(json!({"host": host, "set_aside": moved})),
    })
}

/// Moves whatever is in the journal's place to the quarantine: a file with a backup of its own,
/// a folder, a link or a foreign claim folder as it is (OV170-337).
fn set_journal_aside(
    root: &Dir,
    journal_relative: &Path,
    reason: &str,
) -> Result<(serde_json::Value, Vec<String>), InstallError> {
    let folder = Path::new(".hive/install-transactions");
    let claim = journal_relative.with_file_name(claim_name(journal_relative));
    let other = |path: &Path| {
        root.symlink_metadata(path)
            .is_ok_and(|kind| path == claim || kind.file_type().is_symlink() || !kind.is_file())
    };
    if root
        .symlink_metadata(folder)
        .is_ok_and(|kind| kind.file_type().is_symlink() || !kind.is_dir())
    {
        let moved = claim_recovery::set_aside(root, folder)?;
        return Ok((
            json!({"path": portable(folder), "moved_to": moved.clone(), "reason": reason}),
            vec![portable(folder), moved],
        ));
    }
    let mut result = serde_json::Value::Null;
    let mut paths = Vec::new();
    for path in [journal_relative, claim.as_path()] {
        if other(path) {
            let moved = claim_recovery::set_aside(root, path)?;
            result = json!({"path": portable(path), "moved_to": moved.clone(), "reason": reason});
            paths.extend([portable(path), moved]);
        }
    }
    if let Some(moved) = backup::quarantine(root, journal_relative, "backup", reason)
        .map_err(InstallError::Conflict)?
    {
        paths.extend([moved.path.clone(), moved.moved_to.clone()]);
        result = json!(moved);
    }
    if paths.is_empty() {
        return Err(InstallError::Conflict(
            "user transaction journal disappeared during recovery".into(),
        ));
    }
    remove_owned_empty_dir(root, folder)?;
    Ok((result, paths))
}

/// The file next to an archived transaction backup that holds the AI agent prompt.
const AGENT_PROMPT_FILE: &str = "AGENT-PROMPT.txt";

/// U6 (#407 defect 5, ADR-0031): the host state changed after the transaction, so its strict
/// compensation failed. Hive never merges the backup with what changed since: the backup
/// folder moves, unchanged, to `archived/` beside the other backups of this host (backups are
/// kept, never pruned), gets the AI agent prompt for that merge, and the journal is set aside
/// in `.hive/quarantine/`. Nothing of the backup is applied again. Only this host fails, and
/// the next update reconciles it as usual, taking its own backup first.
///
/// An explicit recovery of a finished install (`interrupted` false) only wrote its own journal
/// a moment ago: that journal is removed again and the backup, still the install's last one,
/// stays where it is with the prompt beside it.
fn archive_conflicted_transaction(
    arguments: &UserArguments,
    journal_relative: &Path,
    backup_relative: &Path,
    backup: &UserBackupManifest,
    interrupted: bool,
    reason: &str,
) -> InstallError {
    match archive_conflicted_transaction_inner(
        arguments,
        journal_relative,
        backup_relative,
        backup,
        interrupted,
        reason,
    ) {
        Ok(message) => InstallError::Conflict(message),
        Err(error) => InstallError::Conflict(format!(
            "{reason}; setting the transaction record aside also failed: {}",
            error.message()
        )),
    }
}

fn archive_conflicted_transaction_inner(
    arguments: &UserArguments,
    journal_relative: &Path,
    backup_relative: &Path,
    backup: &UserBackupManifest,
    interrupted: bool,
    reason: &str,
) -> Result<String, InstallError> {
    let host = arguments.host.as_str();
    let host_backups = Path::new(".hive/backups/user-install").join(host);
    let name = backup_relative
        .strip_prefix(&host_backups)
        .ok()
        .filter(|name| name.components().count() == 1)
        .ok_or_else(|| {
            InstallError::Conflict("transaction backup is outside this host's backups".into())
        })?;
    let archived = if interrupted {
        let archived = host_backups.join("archived").join(name);
        let (source_parent, source_name) =
            capability_parent(&arguments.root_cap, backup_relative, false)?
                .ok_or_else(|| InstallError::Conflict("transaction backup disappeared".into()))?;
        let (target_parent, target_name) = capability_parent(&arguments.root_cap, &archived, true)?
            .ok_or_else(|| InstallError::Internal("archive folder parent is missing".into()))?;
        source_parent
            .rename(&source_name, &target_parent, &target_name)
            .map_err(|error| io_internal("archive transaction backup", backup_relative, error))?;
        archived
    } else {
        backup_relative.to_path_buf()
    };
    let mut items: Vec<String> = backup
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    items.extend(
        backup
            .host_mutations
            .iter()
            .map(|mutation| format!("{host} setting changed by Hive: {mutation:?}")),
    );
    if let Some(pending) = &backup.pending_host_transition {
        items.push(format!(
            "{host} setting whose change was not confirmed: {:?}",
            pending.mutation
        ));
    }
    let archived_text = portable(&archived);
    let change = if interrupted {
        format!("undo an unfinished {host} update")
    } else {
        format!("return {host} to this backup")
    };
    let situation = format!(
        "Hive could not {change} because {host} changed after it ({reason}). Hive kept the \
         backup and changed nothing else."
    );
    let prompt = crate::agent_prompt::restore(
        &crate::agent_prompt::root_label(&arguments.user_root),
        &crate::agent_prompt::RestorePrompt {
            situation: &situation,
            backup: &archived_text,
            current_copy: None,
            items: &items,
        },
    );
    let prompt_relative = archived.join(AGENT_PROMPT_FILE);
    write_atomic(
        &arguments.root_cap,
        &prompt_relative,
        prompt.as_bytes(),
        false,
        None,
        None,
    )?;
    if !interrupted {
        remove_transaction_journal(arguments, journal_relative)?;
    } else if backup::quarantine(&arguments.root_cap, journal_relative, "backup", reason)
        .map_err(InstallError::Conflict)?
        .is_some()
    {
        remove_owned_empty_dir(&arguments.root_cap, Path::new(".hive/install-transactions"))?;
    }
    Ok(format!(
        "{host} changed after Hive's backup, so Hive did not undo it; give an AI \
         agent the prompt in {} to merge the kept backup with the current files. The backup was \
         kept in {archived_text} and the next update continues ({reason})",
        portable(&prompt_relative)
    ))
}

/// OV170-085 B5: the host program is gone or outside the supported version range, so its
/// state can be neither checked nor compensated. Hive still puts its own files back from the
/// backup, keeps the transaction open (the host state stays unknown and is never adopted), and
/// fails with a host-specific message so a multi-host update reports only this host.
fn recover_hive_files_without_host(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &UserBackupManifest,
    reason: &str,
) -> InstallError {
    let host = arguments.host.as_str();
    if let Err(error) = restore_backup_files(arguments, backup_relative, backup) {
        return InstallError::Unsupported(format!(
            "{reason}; restoring Hive's own files also failed: {}",
            error.message()
        ));
    }
    if let Err(error) = restore_root_index_after_rollback(arguments, backup_relative, backup) {
        return InstallError::Unsupported(format!(
            "{reason}; Hive's own files were restored but the root index was not: {}",
            error.message()
        ));
    }
    InstallError::Unsupported(format!(
        "{reason}; Hive's own files were restored from the backup and the {host} transaction stays open until {host} works again; then run hive install --scope user --host {host} --recover --output json"
    ))
}

fn validate_host_recovery_preconditions(
    arguments: &UserArguments,
    backup: &UserBackupManifest,
) -> Result<(), InstallError> {
    if backup.host_mutations.is_empty() && backup.pending_host_transition.is_none() {
        return Ok(());
    }
    match arguments.host {
        UserHost::Codex if backup.codex_state_before.is_some() => Ok(()),
        UserHost::Codex => Err(InstallError::Verification(
            "Codex transaction backup omitted the pre-mutation structured state".to_owned(),
        )),
        UserHost::Claude if backup.claude_state_before.is_some() => Ok(()),
        UserHost::Claude => Err(InstallError::Verification(
            "Claude transaction backup omitted the pre-mutation structured state".to_owned(),
        )),
        UserHost::Antigravity if backup.antigravity_state_before.is_some() => Ok(()),
        UserHost::Antigravity => Err(InstallError::Verification(
            "Antigravity transaction backup omitted the pre-mutation structured state".to_owned(),
        )),
    }
}

fn transaction_journal_relative(host: UserHost) -> PathBuf {
    PathBuf::from(format!(".hive/install-transactions/{}.json", host.as_str()))
}

/// One of Hive's own transaction records: the journal is only ever created and deleted, while a
/// backup manifest is created and then rewritten once in place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TransactionRecord {
    Journal,
    BackupManifest,
}

/// Finishes or undoes an atomic write of a transaction record that a killed process left as a
/// claim folder beside it (OV170-199). The caller holds the setup lock: without it, the folder may
/// belong to a running install (OV170-336). A record that reached its place keeps it and loses the
/// leftovers. An unpublished staged copy was never seen, so it goes. An unfinished journal
/// deletion is completed, because deletion is the last step of a commit or recovery. A backup
/// manifest moved aside for a rewrite goes back: every rewrite either records planned digests
/// before any installed file changes, marks a host transition before its command runs, or
/// settles a transition that the earlier copy already marks pending, so recovery can work from
/// the earlier copy.
fn settle_transaction_record_claim(
    root: &Dir,
    relative: &Path,
    record: TransactionRecord,
) -> Result<(), InstallError> {
    let Some((parent, destination)) = capability_parent(root, relative, false)? else {
        return Ok(());
    };
    let claim_name = claim_name(relative);
    let claim = match parent.open_dir_nofollow(&claim_name) {
        Ok(claim) => claim,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(retained_claim_error(
                relative,
                "open unfinished transaction record claim",
                error,
            ))
        }
    };
    let names = claim
        .entries()
        .map_err(|error| {
            retained_claim_error(relative, "enumerate transaction record claim", error)
        })?
        .map(|entry| {
            entry.map(|entry| entry.file_name()).map_err(|error| {
                retained_claim_error(relative, "read transaction record claim entry", error)
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if names
        .iter()
        .any(|name| name != OsStr::new("claimed.bin") && name != OsStr::new("replacement.bin"))
    {
        return Err(InstallError::Conflict(format!(
            "transaction record claim contains foreign entries at {}",
            recovery_locator(relative).display()
        )));
    }
    let published = match parent.symlink_metadata(&destination) {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => {
            return Err(InstallError::Conflict(format!(
                "transaction record is not a regular file: {}",
                relative.display()
            )))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(retained_claim_error(
                relative,
                "inspect transaction record",
                error,
            ))
        }
    };
    if names
        .iter()
        .any(|name| name == OsStr::new("replacement.bin"))
    {
        claim.remove_file("replacement.bin").map_err(|error| {
            retained_claim_error(relative, "clean unfinished transaction record copy", error)
        })?;
    }
    let claimed = names.iter().any(|name| name == OsStr::new("claimed.bin"));
    if claimed && !published && record == TransactionRecord::BackupManifest {
        return restore_claim(&parent, &destination, claim, &claim_name, relative);
    }
    if claimed {
        claim.remove_file("claimed.bin").map_err(|error| {
            retained_claim_error(relative, "finish transaction record removal", error)
        })?;
    }
    drop(claim);
    remove_emptied_dir(&parent, claim_name.as_ref())
        .map_err(|error| retained_claim_error(relative, "clean transaction record claim", error))
}

fn persist_backup(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &UserBackupManifest,
) -> Result<(), InstallError> {
    let manifest_relative = backup_relative.join("manifest.json");
    let expected =
        read_optional_regular(&arguments.root_cap, &manifest_relative, MAX_USER_FILE_BYTES)?;
    let expected_permissions = expected
        .as_ref()
        .map(|_| file_permissions(&arguments.root_cap, &manifest_relative))
        .transpose()?;
    write_atomic(
        &arguments.root_cap,
        &manifest_relative,
        &json_line(backup)?,
        false,
        expected.as_deref(),
        expected_permissions,
    )
}

fn new_backup_relative(host: UserHost) -> Result<PathBuf, InstallError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce).map_err(|error| {
        InstallError::Internal(format!("cannot obtain user backup entropy: {error}"))
    })?;
    let mut encoded = String::with_capacity(32);
    for byte in nonce {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(PathBuf::from(format!(
        ".hive/backups/user-install/{}/{}-{}-{encoded}",
        host.as_str(),
        unix_seconds()?,
        std::process::id()
    )))
}

fn read_transaction_journal(
    arguments: &UserArguments,
    journal_relative: &Path,
) -> Result<Option<UserTransactionJournal>, InstallError> {
    let Some(bytes) =
        read_optional_regular(&arguments.root_cap, journal_relative, MAX_USER_FILE_BYTES)?
    else {
        return Ok(None);
    };
    let journal: UserTransactionJournal = serde_json::from_slice(&bytes).map_err(|_| {
        InstallError::Verification("user transaction journal is malformed".to_owned())
    })?;
    let backup = PathBuf::from(&journal.backup);
    if journal.schema_version != 1 || journal.host != arguments.host {
        return Err(InstallError::Verification(
            "user transaction journal binding is invalid".to_owned(),
        ));
    }
    validate_relative(&backup)?;
    Ok(Some(journal))
}

fn restore_backup_files(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &UserBackupManifest,
) -> Result<Vec<String>, InstallError> {
    restore_backup_files_under(arguments, backup_relative, backup, Path::new(""))
}

/// Restores only the backed-up files below `prefix` (all files for an empty prefix). A later
/// full restore accepts files already put back, because each entry still matches its prior bytes.
/// Below a non-empty prefix, folders left empty by removing newer files are removed too, so the
/// tree is the earlier one exactly.
fn restore_backup_files_under(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &UserBackupManifest,
    prefix: &Path,
) -> Result<Vec<String>, InstallError> {
    let changed = restore_backup_entries_under(arguments, backup_relative, backup, prefix)?;
    if prefix.as_os_str().is_empty() {
        return Ok(changed);
    }
    let mut folders = BTreeSet::new();
    for entry in backup.entries.iter().filter(|entry| !entry.existed) {
        let mut folder = Path::new(&entry.path).parent();
        while let Some(current) = folder.filter(|path| path.starts_with(prefix) && *path != prefix)
        {
            folders.insert(current.to_path_buf());
            folder = current.parent();
        }
    }
    // Deepest first, so a parent is empty once its children are gone.
    for folder in folders.iter().rev() {
        remove_owned_empty_dir(&arguments.root_cap, folder)?;
    }
    Ok(changed)
}

fn restore_backup_entries_under(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &UserBackupManifest,
    prefix: &Path,
) -> Result<Vec<String>, InstallError> {
    let mut changed = Vec::new();
    for entry in backup.entries.iter().rev() {
        let relative = PathBuf::from(&entry.path);
        validate_relative(&relative)?;
        if !relative.starts_with(prefix) {
            continue;
        }
        reconcile_retained_claim(&arguments.root_cap, &relative, entry)?;
        if entry.existed {
            let bytes = read_optional_regular(
                &arguments.root_cap,
                &backup_relative.join("files").join(&relative),
                MAX_USER_FILE_BYTES,
            )?
            .ok_or_else(|| {
                InstallError::Verification(format!("backup bytes are missing for {}", entry.path))
            })?;
            if entry.digest.as_deref() != Some(sha256_digest(&bytes).as_str()) {
                return Err(InstallError::Verification(format!(
                    "backup digest mismatch for {}",
                    entry.path
                )));
            }
            let expected = current_installed_state(&arguments.root_cap, &relative, entry)?;
            write_atomic_with_permissions(
                &arguments.root_cap,
                &relative,
                &bytes,
                FilePermissions {
                    executable: entry.executable,
                    unix_mode: entry.unix_mode,
                },
                expected.bytes.as_deref(),
                expected.permissions,
            )?;
        } else {
            let expected = current_installed_state(&arguments.root_cap, &relative, entry)?;
            remove_regular_if_exists(
                &arguments.root_cap,
                &relative,
                expected.bytes.as_deref(),
                expected.permissions,
            )?;
        }
        changed.push(entry.path.clone());
    }
    Ok(changed)
}

fn reconcile_retained_claim(
    root: &Dir,
    relative: &Path,
    entry: &UserBackupEntry,
) -> Result<(), InstallError> {
    reconcile_retained_claim_bounded(root, relative, entry, MAX_USER_FILE_BYTES)
}

#[allow(clippy::too_many_lines)]
fn reconcile_retained_claim_bounded(
    root: &Dir,
    relative: &Path,
    entry: &UserBackupEntry,
    maximum: u64,
) -> Result<(), InstallError> {
    let Some((parent, destination)) = capability_parent(root, relative, false)? else {
        return Ok(());
    };
    let claim_name = claim_name(relative);
    let claim = match parent.open_dir_nofollow(&claim_name) {
        Ok(claim) => claim,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(InstallError::Verification(format!(
                "cannot open retained user installation claim at {}: {error}",
                recovery_locator(relative).display()
            )))
        }
    };
    let mut names = claim
        .entries()
        .map_err(|error| retained_claim_error(relative, "enumerate retained claim", error))?
        .map(|entry| {
            entry
                .map(|entry| entry.file_name())
                .map_err(|error| retained_claim_error(relative, "read retained claim entry", error))
        })
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    if names.iter().any(|name| {
        name != OsStr::new("claimed.bin")
            && name != OsStr::new("replacement.bin")
            && name != OsStr::new("published.bin")
    }) {
        return Err(InstallError::Conflict(format!(
            "retained user installation claim contains foreign entries at {}",
            recovery_locator(relative).display()
        )));
    }
    let prior_permissions = prior_backup_permissions(entry)?;
    let installed_permissions = installed_backup_permissions(entry)?;
    if finish_interrupted_restore(
        root,
        relative,
        entry,
        &parent,
        &claim,
        &names,
        (prior_permissions, installed_permissions),
        maximum,
    )? {
        drop(claim);
        return remove_emptied_dir(&parent, claim_name.as_ref()).map_err(|error| {
            retained_claim_error(relative, "clean retained claim directory", error)
        });
    }
    if names
        .iter()
        .any(|name| name == OsStr::new("replacement.bin"))
        && !retained_object_matches(
            &claim,
            Path::new("replacement.bin"),
            entry.installed_digest.as_deref(),
            installed_permissions,
            maximum,
        )?
    {
        // OV170-200: `stage_file` creates `replacement.bin` and then sets its mode and writes
        // it; only a complete staged object is ever published (a hard link). A process killed
        // while staging (an older release's `setup --apply` included) leaves a short or
        // unconfigured private object that never reached the destination. It holds no user
        // bytes, so it is removed and the claim recovers like one without a staged object.
        claim.remove_file("replacement.bin").map_err(|error| {
            retained_claim_error(relative, "clean unfinished staged replacement", error)
        })?;
        names.retain(|name| name != OsStr::new("replacement.bin"));
    }
    if names.is_empty() && entry.existed {
        return reconcile_empty_replacement_claim(
            root,
            relative,
            entry,
            &parent,
            claim,
            &claim_name,
            (prior_permissions, installed_permissions),
            maximum,
        );
    }
    if names.iter().any(|name| name == OsStr::new("published.bin")) {
        validate_retained_object_bounded(
            &claim,
            Path::new("published.bin"),
            entry.installed_digest.as_deref(),
            installed_permissions,
            relative,
            "published",
            maximum,
        )?;
        return Err(InstallError::Conflict(format!(
            "retained user installation claim has an unresolved published object at {}",
            recovery_locator(relative).display()
        )));
    }
    if names
        .iter()
        .any(|name| name == OsStr::new("replacement.bin"))
    {
        validate_retained_object_bounded(
            &claim,
            Path::new("replacement.bin"),
            entry.installed_digest.as_deref(),
            installed_permissions,
            relative,
            "replacement",
            maximum,
        )?;
    }
    let current = read_optional_regular(root, relative, maximum)?;
    let current_digest = current.as_deref().map(sha256_digest);
    let current_permissions = current
        .as_ref()
        .map(|_| file_permissions(root, relative))
        .transpose()?;
    if entry.existed {
        let claimed = read_optional_regular(&claim, Path::new("claimed.bin"), maximum)?
            .ok_or_else(|| {
                InstallError::Verification(format!(
                    "retained user installation claim omitted prior bytes at {}",
                    recovery_locator(relative).display()
                ))
            })?;
        let claimed_permissions = file_permissions(&claim, Path::new("claimed.bin"))?;
        if entry.digest.as_deref() != Some(sha256_digest(&claimed).as_str())
            || Some(claimed_permissions) != prior_permissions
        {
            return Err(InstallError::Verification(format!(
                "retained user installation prior byte or mode mismatch at {}",
                recovery_locator(relative).display()
            )));
        }
        if current.is_none() {
            claim
                .hard_link("claimed.bin", &parent, &destination)
                .map_err(|error| retained_claim_error(relative, "restore prior bytes", error))?;
            step(relative);
        } else if current_digest == entry.installed_digest
            && current_permissions == installed_permissions
        {
            parent
                .rename(&destination, &claim, OsStr::new("published.bin"))
                .map_err(|error| retained_claim_error(relative, "claim published bytes", error))?;
            step(relative);
            let published = read_optional_regular(&claim, Path::new("published.bin"), maximum)?
                .ok_or_else(|| {
                    retained_claim_error(relative, "verify published bytes", "missing")
                })?;
            let published_permissions = file_permissions(&claim, Path::new("published.bin"))?;
            if Some(sha256_digest(&published)) != entry.installed_digest
                || Some(published_permissions) != installed_permissions
            {
                return Err(retained_claim_error(
                    relative,
                    "verify published object",
                    "bytes or permissions changed",
                ));
            }
            claim
                .hard_link("claimed.bin", &parent, &destination)
                .map_err(|error| retained_claim_error(relative, "restore prior bytes", error))?;
            step(relative);
            claim
                .remove_file("published.bin")
                .map_err(|error| retained_claim_error(relative, "clean published bytes", error))?;
            step(relative);
        } else if current_digest != entry.digest || current_permissions != prior_permissions {
            return Err(InstallError::Conflict(format!(
                "recovery preserved a foreign destination beside retained claim: {}",
                relative.display()
            )));
        }
        claim
            .remove_file("claimed.bin")
            .map_err(|error| retained_claim_error(relative, "clean retained prior bytes", error))?;
        step(relative);
    } else {
        if names.iter().any(|name| name == OsStr::new("claimed.bin")) {
            return Err(InstallError::Verification(format!(
                "creation claim unexpectedly retained prior bytes at {}",
                recovery_locator(relative).display()
            )));
        }
        if current_digest == entry.installed_digest && current_permissions == installed_permissions
        {
            parent
                .rename(&destination, &claim, OsStr::new("published.bin"))
                .map_err(|error| retained_claim_error(relative, "claim created bytes", error))?;
            step(relative);
            let published = read_optional_regular(&claim, Path::new("published.bin"), maximum)?
                .ok_or_else(|| retained_claim_error(relative, "verify created bytes", "missing"))?;
            let published_permissions = file_permissions(&claim, Path::new("published.bin"))?;
            if Some(sha256_digest(&published)) != entry.installed_digest
                || Some(published_permissions) != installed_permissions
            {
                return Err(retained_claim_error(
                    relative,
                    "verify created object",
                    "bytes or permissions changed",
                ));
            }
            claim
                .remove_file("published.bin")
                .map_err(|error| retained_claim_error(relative, "remove created bytes", error))?;
        } else if current.is_some() {
            return Err(InstallError::Conflict(format!(
                "recovery preserved a foreign destination beside creation claim: {}",
                relative.display()
            )));
        }
    }
    if names
        .iter()
        .any(|name| name == OsStr::new("replacement.bin"))
    {
        let replacement = read_optional_regular(&claim, Path::new("replacement.bin"), maximum)?
            .ok_or_else(|| {
                retained_claim_error(relative, "verify staged replacement", "missing")
            })?;
        let replacement_permissions = file_permissions(&claim, Path::new("replacement.bin"))?;
        if Some(sha256_digest(&replacement)) != entry.installed_digest
            || Some(replacement_permissions) != installed_permissions
        {
            return Err(retained_claim_error(
                relative,
                "verify staged replacement",
                "bytes or permissions changed",
            ));
        }
        claim
            .remove_file("replacement.bin")
            .map_err(|error| retained_claim_error(relative, "clean staged replacement", error))?;
    }
    drop(claim);
    remove_emptied_dir(&parent, claim_name.as_ref())
        .map_err(|error| retained_claim_error(relative, "clean retained claim directory", error))
}

/// OV170-328: the claim of a restore that was itself cut off. A rollback or recovery replaces
/// the installed bytes with the prior ones, so the roles are the other way round
/// (`claimed.bin` holds the installed bytes), and it can stop after it moved the installed file
/// to `published.bin`, or with only `replacement.bin` left. All of these bytes are named by the
/// backup, so the destination gets one of the two known versions and the claim is emptied; the
/// caller then restores the prior bytes. Returns whether this was such a claim. Anything else,
/// bytes the backup does not name included, is left to the caller's checks.
#[allow(clippy::too_many_arguments)]
fn finish_interrupted_restore(
    root: &Dir,
    relative: &Path,
    entry: &UserBackupEntry,
    parent: &Dir,
    claim: &Dir,
    names: &[OsString],
    (prior_permissions, installed_permissions): (Option<FilePermissions>, Option<FilePermissions>),
    maximum: u64,
) -> Result<bool, InstallError> {
    let has = |object: &str| names.iter().any(|name| name == OsStr::new(object));
    let prior = |object: &str| {
        retained_object_matches(
            claim,
            Path::new(object),
            entry.digest.as_deref(),
            prior_permissions,
            maximum,
        )
    };
    let installed = |object: &str| {
        retained_object_matches(
            claim,
            Path::new(object),
            entry.installed_digest.as_deref(),
            installed_permissions,
            maximum,
        )
    };
    let source = if has("published.bin") {
        if !installed("published.bin")?
            || has("claimed.bin") != entry.existed
            || (entry.existed && !prior("claimed.bin")?)
        {
            return Ok(false);
        }
        "claimed.bin"
    } else if has("claimed.bin") {
        if prior("claimed.bin")? || !installed("claimed.bin")? {
            return Ok(false);
        }
        if prior("replacement.bin")? {
            "replacement.bin"
        } else {
            "claimed.bin"
        }
    } else if entry.existed && installed("replacement.bin")? {
        "replacement.bin"
    } else {
        return Ok(false);
    };
    let (_, destination) = capability_parent(root, relative, false)?
        .ok_or_else(|| InstallError::Conflict(format!("{} disappeared", relative.display())))?;
    if let Some(bytes) = read_optional_regular(root, relative, maximum)? {
        let digest = Some(sha256_digest(&bytes));
        let permissions = Some(file_permissions(root, relative)?);
        let is_prior = digest == entry.digest && permissions == prior_permissions;
        let is_installed = digest == entry.installed_digest && permissions == installed_permissions;
        if !is_prior && !is_installed {
            return Err(InstallError::Conflict(format!(
                "recovery preserved a foreign destination beside retained claim: {}",
                relative.display()
            )));
        }
    } else if entry.existed {
        claim
            .hard_link(source, parent, &destination)
            .map_err(|error| retained_claim_error(relative, "restore known bytes", error))?;
        step(relative);
    }
    // `claimed.bin` goes last, so a run that stops in between is recognized again.
    for object in ["replacement.bin", "published.bin", "claimed.bin"] {
        if has(object) {
            claim
                .remove_file(object)
                .map_err(|error| retained_claim_error(relative, "clean retained claim", error))?;
            step(relative);
        }
    }
    Ok(true)
}

/// OV170-089: an interrupted claim of an existing file can leave its claim directory empty.
/// The claim protocol creates the directory before it moves the prior file in, and after a
/// finished replacement or deletion it removes `claimed.bin` before the directory. A process
/// killed between those steps (an older release's `setup --apply` included) leaves no object
/// to recover: the destination still holds the prior bytes, the installed bytes, or (after a
/// finished deletion) nothing, and the backup copy the caller restores from keeps the prior
/// bytes. Only that empty directory is removed; any other destination stays a conflict.
#[allow(clippy::too_many_arguments)]
fn reconcile_empty_replacement_claim(
    root: &Dir,
    relative: &Path,
    entry: &UserBackupEntry,
    parent: &Dir,
    claim: Dir,
    claim_name: &OsStr,
    (prior_permissions, installed_permissions): (Option<FilePermissions>, Option<FilePermissions>),
    maximum: u64,
) -> Result<(), InstallError> {
    let current = read_optional_regular(root, relative, maximum)?;
    let known = match &current {
        None => entry.installed_digest.is_none(),
        Some(bytes) => {
            let digest = Some(sha256_digest(bytes));
            let permissions = Some(file_permissions(root, relative)?);
            (digest == entry.digest && permissions == prior_permissions)
                || (entry.installed_digest.is_some()
                    && digest == entry.installed_digest
                    && permissions == installed_permissions)
        }
    };
    if !known {
        return Err(InstallError::Conflict(format!(
            "recovery preserved a foreign destination beside an empty retained claim: {}",
            relative.display()
        )));
    }
    drop(claim);
    remove_emptied_dir(parent, claim_name)
        .map_err(|error| retained_claim_error(relative, "clean empty retained claim", error))
}

fn validate_retained_object(
    claim: &Dir,
    name: &Path,
    expected_digest: Option<&str>,
    expected_permissions: Option<FilePermissions>,
    relative: &Path,
    label: &str,
) -> Result<(), InstallError> {
    validate_retained_object_bounded(
        claim,
        name,
        expected_digest,
        expected_permissions,
        relative,
        label,
        MAX_USER_FILE_BYTES,
    )
}

fn retained_object_matches(
    claim: &Dir,
    name: &Path,
    expected_digest: Option<&str>,
    expected_permissions: Option<FilePermissions>,
    maximum: u64,
) -> Result<bool, InstallError> {
    let Some(bytes) = read_optional_regular(claim, name, maximum)? else {
        return Ok(false);
    };
    Ok(Some(sha256_digest(&bytes).as_str()) == expected_digest
        && Some(file_permissions(claim, name)?) == expected_permissions)
}

fn validate_retained_object_bounded(
    claim: &Dir,
    name: &Path,
    expected_digest: Option<&str>,
    expected_permissions: Option<FilePermissions>,
    relative: &Path,
    label: &str,
    maximum: u64,
) -> Result<(), InstallError> {
    let bytes = read_optional_regular(claim, name, maximum)?.ok_or_else(|| {
        retained_claim_error(
            relative,
            &format!("verify retained {label} object"),
            "missing",
        )
    })?;
    let permissions = file_permissions(claim, name)?;
    if Some(sha256_digest(&bytes).as_str()) != expected_digest
        || Some(permissions) != expected_permissions
    {
        return Err(retained_claim_error(
            relative,
            &format!("verify retained {label} object"),
            "bytes or permissions changed",
        ));
    }
    Ok(())
}

struct AuthorizedFileState {
    bytes: Option<Vec<u8>>,
    permissions: Option<FilePermissions>,
}

fn current_installed_state(
    root: &Dir,
    relative: &Path,
    entry: &UserBackupEntry,
) -> Result<AuthorizedFileState, InstallError> {
    let current = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)?;
    let permissions = current
        .as_ref()
        .map(|_| file_permissions(root, relative))
        .transpose()?;
    let digest = current.as_deref().map(sha256_digest);
    let prior_permissions = prior_backup_permissions(entry)?;
    let installed_permissions = installed_backup_permissions(entry)?;
    let prior_matches = digest == entry.digest && permissions == prior_permissions;
    let installed_matches =
        digest == entry.installed_digest && permissions == installed_permissions;
    if prior_matches || installed_matches {
        return Ok(AuthorizedFileState {
            bytes: current,
            permissions,
        });
    }
    Err(InstallError::Conflict(format!(
        "recovery preserved concurrently changed user bytes or permissions: {}",
        relative.display()
    )))
}

#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
fn prior_backup_permissions(
    entry: &UserBackupEntry,
) -> Result<Option<FilePermissions>, InstallError> {
    if !entry.existed {
        return Ok(None);
    }
    #[cfg(unix)]
    if entry.unix_mode.is_none() {
        return Err(InstallError::Verification(format!(
            "backup lacks prior Unix mode authority for {}",
            entry.path
        )));
    }
    Ok(Some(FilePermissions {
        executable: entry.executable,
        unix_mode: entry.unix_mode,
    }))
}

fn installed_backup_permissions(
    entry: &UserBackupEntry,
) -> Result<Option<FilePermissions>, InstallError> {
    if entry.installed_digest.is_none() {
        if entry.installed_executable.is_some() || entry.installed_unix_mode.is_some() {
            return Err(InstallError::Verification(format!(
                "backup has permission authority without installed bytes for {}",
                entry.path
            )));
        }
        return Ok(None);
    }
    let executable = entry.installed_executable.ok_or_else(|| {
        InstallError::Verification(format!(
            "backup lacks installed permission authority for {}",
            entry.path
        ))
    })?;
    #[cfg(unix)]
    if entry.installed_unix_mode.is_none() {
        return Err(InstallError::Verification(format!(
            "backup lacks installed Unix mode authority for {}",
            entry.path
        )));
    }
    Ok(Some(FilePermissions {
        executable,
        unix_mode: entry.installed_unix_mode,
    }))
}

fn remove_regular_if_exists(
    root: &Dir,
    relative: &Path,
    expected: Option<&[u8]>,
    expected_permissions: Option<FilePermissions>,
) -> Result<(), InstallError> {
    cas_activate(
        root,
        relative,
        expected.map(|bytes| ExpectedFile {
            bytes,
            permissions: expected_permissions.expect("existing file requires permission token"),
        }),
        None,
        FilePermissions::default(),
    )
}

fn root_index_exists(root: &Dir) -> Result<bool, InstallError> {
    match capability_metadata(root, Path::new(ROOT_INDEX_RELATIVE))? {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            Err(InstallError::Conflict(format!(
                "root knowledge index must be a regular file: {ROOT_INDEX_RELATIVE}"
            )))
        }
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(InstallError::Internal(format!(
            "cannot inspect root knowledge index: {error}"
        ))),
    }
}

fn remove_disposable_root_index(root: &Dir) -> Result<(), InstallError> {
    for relative in [
        ROOT_INDEX_RELATIVE,
        ".hive/index/hive.sqlite3-wal",
        ".hive/index/hive.sqlite3-shm",
        ".hive/index/hive.sqlite3-journal",
        hive_wiki::store::RAG_MANIFEST_RELATIVE,
        hive_wiki::store::RAG_TRUST_RELATIVE,
        hive_wiki::store::RAG_DIRTY_RELATIVE,
        ".hive/index/.stale",
    ] {
        let maximum = match relative {
            ROOT_INDEX_RELATIVE
            | ".hive/index/hive.sqlite3-wal"
            | ".hive/index/hive.sqlite3-shm"
            | ".hive/index/hive.sqlite3-journal" => MAX_DERIVED_INDEX_BYTES,
            _ => MAX_USER_FILE_BYTES,
        };
        let expected = read_optional_regular(root, Path::new(relative), maximum)?;
        let expected_permissions = expected
            .as_ref()
            .map(|_| file_permissions(root, Path::new(relative)))
            .transpose()?;
        remove_regular_if_exists(
            root,
            Path::new(relative),
            expected.as_deref(),
            expected_permissions,
        )?;
    }
    Ok(())
}

/// The store refuses to repair an index whose scope includes other collections without an
/// explicit `hive index rebuild`; the disposable index then stays untouched.
fn index_rebuild_needs_explicit_consent(error: &hive_wiki::WikiError) -> bool {
    matches!(error, hive_wiki::WikiError::Conflict(message)
        if message.starts_with("index recovery needs an explicit hive index rebuild"))
}

fn reconcile_root_index_after_rollback(
    arguments: &UserArguments,
    index_existed: bool,
) -> Result<(), InstallError> {
    if !index_existed {
        return remove_disposable_root_index(&arguments.root_cap);
    }
    match prepare_user_root_index(arguments) {
        Ok(_) => Ok(()),
        Err(error) if index_rebuild_needs_explicit_consent(&error) => Ok(()),
        Err(error) => Err(InstallError::Verification(format!(
            "root knowledge index reconstruction failed during rollback; existing index was preserved: {error}"
        ))),
    }
}

fn restore_root_index_after_rollback(
    arguments: &UserArguments,
    backup_relative: &Path,
    backup: &UserBackupManifest,
) -> Result<(), InstallError> {
    if let Some(index) = &backup.index_removal {
        index_removal::restore(arguments, backup_relative, index)
    } else {
        reconcile_root_index_after_rollback(arguments, backup.index_existed)
    }
}

fn qualify_recovery_host(
    arguments: &UserArguments,
    backup: &UserBackupManifest,
    runner: &impl CommandRunner,
) -> Result<Option<QualifiedExecutable>, InstallError> {
    if backup.host_mutations.is_empty() && backup.pending_host_transition.is_none() {
        return Ok(None);
    }
    let program = host_program(arguments.host);
    let executable = runner.qualify(program).map_err(|error| {
        InstallError::Unsupported(format!(
            "cannot compensate {} host state because {program} is unavailable: {error}",
            arguments.host.as_str()
        ))
    })?;
    probe_supported_host_version(arguments.host, &executable, runner)?;
    Ok(Some(executable))
}

fn remove_transaction_journal(
    arguments: &UserArguments,
    journal_relative: &Path,
) -> Result<(), InstallError> {
    let expected =
        read_optional_regular(&arguments.root_cap, journal_relative, MAX_USER_FILE_BYTES)?;
    let expected_permissions = expected
        .as_ref()
        .map(|_| file_permissions(&arguments.root_cap, journal_relative))
        .transpose()?;
    remove_regular_if_exists(
        &arguments.root_cap,
        journal_relative,
        expected.as_deref(),
        expected_permissions,
    )?;
    remove_owned_empty_dir(&arguments.root_cap, Path::new(".hive/install-transactions"))
}

fn rollback_after_failure(
    arguments: &UserArguments,
    transaction: &mut UserTransaction,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
    primary: InstallError,
) -> InstallError {
    // Compensate host registrations while the Hive marketplace files they point at
    // still exist; Codex cannot list a registered marketplace whose manifest is gone.
    // When a confirmed mutation cannot be compensated, keep the files and journal so the
    // registration stays loadable for explicit recovery. With no confirmed mutation, only
    // an unresolved first transition remains; files roll back as before and recovery
    // handles a dangling Hive marketplace.
    let confirmed = !transaction.backup.host_mutations.is_empty();
    let compensation = compensate_host_mutations(
        arguments,
        &transaction.backup_relative,
        &mut transaction.backup,
        executable,
        runner,
        false,
    );
    if confirmed {
        if let Err(error) = compensation {
            return InstallError::Internal(format!("{}; {}", primary.message(), error.message()));
        }
    }
    if let Err(error) =
        restore_backup_files(arguments, &transaction.backup_relative, &transaction.backup)
    {
        return InstallError::Internal(format!(
            "{}; filesystem rollback failed: {}",
            primary.message(),
            error.message()
        ));
    }
    if let Err(error) = restore_root_index_after_rollback(
        arguments,
        &transaction.backup_relative,
        &transaction.backup,
    ) {
        return InstallError::Internal(format!(
            "{}; root index rollback failed: {}",
            primary.message(),
            error.message()
        ));
    }
    if compensation.is_ok() {
        if let Err(error) =
            realign_claude_plugin_version(arguments, &transaction.backup, executable, runner)
        {
            return InstallError::Internal(format!("{}; {}", primary.message(), error.message()));
        }
    }
    if let Err(error) = compensation {
        return InstallError::Internal(format!("{}; {}", primary.message(), error.message()));
    }
    if let Err(cleanup) = remove_transaction_journal(arguments, &transaction.journal_relative) {
        return InstallError::Internal(format!(
            "{}; rollback journal cleanup failed: {}",
            primary.message(),
            cleanup.message()
        ));
    }
    primary
}

fn qualify_host(
    arguments: &UserArguments,
    _plan: &UserPlan,
    runner: &impl CommandRunner,
) -> Result<Option<QualifiedExecutable>, InstallError> {
    let executable_name = match arguments.host {
        UserHost::Codex => "codex",
        UserHost::Claude => "claude",
        UserHost::Antigravity => "agy",
    };
    runner.qualify(executable_name).map(Some).map_err(|_| {
        InstallError::Unsupported(format!(
            "{executable_name} executable is unavailable; user installation was not changed"
        ))
    })
}

fn probe_host_version(
    host: UserHost,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
    timeout: Duration,
) -> Result<String, InstallError> {
    let output = runner
        .run(executable, &["--version"], timeout, COMMAND_OUTPUT_LIMIT)
        .map_err(|error| {
            InstallError::Unsupported(format!(
                "{} fixed-argv version probe failed: {error}",
                host.as_str()
            ))
        })?;
    if !output.success {
        return Err(InstallError::Unsupported(format!(
            "{} fixed-argv version probe exited unsuccessfully",
            host.as_str()
        )));
    }
    let raw = std::str::from_utf8(&output.stdout)
        .map_err(|_| InstallError::Unsupported("host version output is not UTF-8".to_owned()))?
        .trim();
    let version = match host {
        UserHost::Codex => raw.strip_prefix("codex-cli "),
        UserHost::Claude => raw
            .strip_suffix(" (Claude Code)")
            .or_else(|| raw.strip_prefix("claude ")),
        UserHost::Antigravity => Some(raw),
    }
    .ok_or_else(|| {
        InstallError::Unsupported(format!(
            "{} version output has an unsupported shape",
            host.as_str()
        ))
    })?;
    Ok(version.to_owned())
}

fn probe_supported_host_version(
    host: UserHost,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<String, InstallError> {
    let version = probe_host_version(host, executable, runner, COMMAND_TIMEOUT)?;
    let parsed = parse_three_part_version(&version)?;
    let selected = selected_host(host);
    let table = crate::host_update::core_host(selected);
    if parsed < minimum(table, Surface::Terminal, HostFeature::Install) || parsed >= ceiling(table)
    {
        return Err(InstallError::Unsupported(format!(
            "{} version {version} is outside supported range {}; {}",
            host.as_str(),
            host.version_range(),
            crate::host_update::unsupported_hint(selected, parsed)
        )));
    }
    Ok(version)
}

/// The version the host's terminal program reports, whether Hive supports it or not.
pub(crate) fn installed_host_version(
    host: crate::user_setup::SelectedHost,
    timeout: Duration,
) -> Option<String> {
    let (host, program) = match host {
        crate::user_setup::SelectedHost::Codex => (UserHost::Codex, "codex"),
        crate::user_setup::SelectedHost::Claude => (UserHost::Claude, "claude"),
        crate::user_setup::SelectedHost::Antigravity => (UserHost::Antigravity, "agy"),
    };
    let runner = SystemCommandRunner;
    let executable = runner.qualify(program).ok()?;
    probe_host_version(host, &executable, &runner, timeout).ok()
}

fn current_release() -> Option<(u64, u64, u64)> {
    parse_three_part_version(env!("CARGO_PKG_VERSION")).ok()
}

pub(crate) fn parse_three_part_version(value: &str) -> Result<(u64, u64, u64), InstallError> {
    let mut parts = value.split('.');
    let parse = |part: Option<&str>| {
        let part = part.ok_or_else(|| {
            InstallError::Unsupported("host version must contain three numeric parts".to_owned())
        })?;
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(InstallError::Unsupported(
                "host version must contain three numeric parts".to_owned(),
            ));
        }
        part.parse::<u64>().map_err(|_| {
            InstallError::Unsupported("host version component is out of range".to_owned())
        })
    };
    let parsed = (
        parse(parts.next())?,
        parse(parts.next())?,
        parse(parts.next())?,
    );
    if parts.next().is_some() {
        return Err(InstallError::Unsupported(
            "host version must contain exactly three numeric parts".to_owned(),
        ));
    }
    Ok(parsed)
}

fn bind_host_version(plan: &mut UserPlan, version: &str) {
    let prior = plan.plan_digest.clone();
    plan.plan_digest = sha256_digest(format!("{prior}\0{version}").as_bytes());
    plan.qualified_host_version = Some(version.to_owned());
}

fn activate_host(
    arguments: &UserArguments,
    plan: &UserPlan,
    transaction: &mut UserTransaction,
    executable: Option<&QualifiedExecutable>,
    runner: &impl CommandRunner,
) -> Result<(), InstallError> {
    let Some(marketplace_relative) = plan.marketplace_root.as_ref() else {
        return Ok(());
    };
    let executable = executable
        .ok_or_else(|| InstallError::Internal("qualified host executable is missing".to_owned()))?;
    let marketplace = arguments.user_root.join(marketplace_relative);
    let marketplace_text = marketplace.to_str().ok_or_else(|| {
        InstallError::Unsupported("marketplace path is not valid UTF-8".to_owned())
    })?;
    let claude_marketplace =
        (arguments.host == UserHost::Claude).then(|| normalize_host_path(marketplace_text));
    let marketplace_text = claude_marketplace.as_deref().unwrap_or(marketplace_text);
    let command_sets = activation_commands(arguments.host, &transaction.backup, marketplace_text)?;
    for (command, mutation) in command_sets {
        if let Some(mutation) = mutation {
            if arguments.host == UserHost::Codex
                && matches!(
                    mutation,
                    HostMutation::CodexPluginAdded | HostMutation::CodexPluginRefreshed
                )
                && transaction
                    .backup
                    .codex_plugin_was_latent_before_marketplace_add
            {
                continue;
            }
            execute_forward_host_transition(
                arguments,
                plan,
                transaction,
                executable,
                runner,
                &command,
                mutation,
            )?;
            continue;
        }
        let output = runner
            .run(executable, &command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
            .map_err(|error| {
                InstallError::Unsupported(format!(
                    "{} native plugin command `{}` failed: {error}",
                    arguments.host.as_str(),
                    command.join(" ")
                ))
            })?;
        if !output.success {
            return Err(InstallError::Unsupported(format!(
                "{} native plugin command exited unsuccessfully: {}",
                arguments.host.as_str(),
                sanitized_command_diagnostic(&command, &output)
            )));
        }
    }
    Ok(())
}

fn execute_forward_host_transition(
    arguments: &UserArguments,
    plan: &UserPlan,
    transaction: &mut UserTransaction,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
    command: &[&str],
    mutation: HostMutation,
) -> Result<(), InstallError> {
    let expected_before = transaction
        .backup
        .host_owned_state
        .clone()
        .or_else(|| initial_host_snapshot(&transaction.backup))
        .ok_or_else(|| InstallError::Internal("host prestate is missing".to_owned()))?;
    let observed_before = probe_host_snapshot(arguments.host, executable, runner)?;
    if observed_before != expected_before {
        return Err(InstallError::Conflict(
            "host state drifted before Hive could issue its next native mutation".to_owned(),
        ));
    }
    if let HostStateSnapshot::Antigravity(state) = &observed_before {
        validate_antigravity_prestate(arguments, plan, Some(state))?;
    }
    let expected_after = expected_host_state_after(arguments, mutation, &expected_before)?;
    transaction.backup.pending_host_transition = Some(PendingHostTransition {
        mutation,
        phase: HostTransitionPhase::Forward,
        before: expected_before.clone(),
        after: expected_after.clone(),
    });
    persist_backup(arguments, &transaction.backup_relative, &transaction.backup)?;
    let command_result = runner.run(executable, command, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT);
    let mut observed_after = probe_host_snapshot(arguments.host, executable, runner)?;
    if matches!(mutation, HostMutation::CodexMarketplaceAdded)
        && codex_marketplace_add_revealed_stale_hive_plugin(
            arguments,
            &expected_after,
            &observed_after,
        )?
    {
        let remove = codex_compensation_command(HostMutation::CodexPluginAdded);
        let output = runner
            .run(executable, remove, COMMAND_TIMEOUT, COMMAND_OUTPUT_LIMIT)
            .map_err(|error| {
                InstallError::Unsupported(format!(
                    "Codex Hive stale plugin recovery command failed: {error}"
                ))
            })?;
        if !output.success {
            return Err(InstallError::Unsupported(format!(
                "Codex Hive stale plugin recovery command exited unsuccessfully: {}",
                sanitized_command_diagnostic(remove, &output)
            )));
        }
        observed_after = probe_host_snapshot(arguments.host, executable, runner)?;
        if observed_after != expected_after {
            return Err(InstallError::Verification(
                "Codex Hive stale plugin recovery did not restore the exact marketplace transition"
                    .to_owned(),
            ));
        }
    }
    let codex_latent_plugin = matches!(mutation, HostMutation::CodexMarketplaceAdded)
        && codex_marketplace_add_revealed_expected_plugin(
            arguments,
            &expected_after,
            &observed_after,
        )?;
    if matches!(&command_result, Ok(output) if output.success)
        && (observed_after == expected_after || codex_latent_plugin)
    {
        let owned_state = if codex_latent_plugin {
            transaction
                .backup
                .codex_plugin_was_latent_before_marketplace_add = true;
            observed_after.clone()
        } else {
            expected_after.clone()
        };
        transaction.backup.host_mutations.push(mutation);
        transaction.backup.host_owned_state = Some(owned_state);
        transaction.backup.pending_host_transition = None;
        persist_backup(arguments, &transaction.backup_relative, &transaction.backup)?;
        return Ok(());
    }
    match command_result {
        Ok(output) if output.success => Err(InstallError::Verification(format!(
            "{} native plugin command did not produce its exact structured transition: {}",
            arguments.host.as_str(),
            sanitized_command_diagnostic(command, &output)
        ))),
        Ok(output) => Err(InstallError::Unsupported(format!(
            "{} native plugin command returned a non-success result and remains unresolved: {}",
            arguments.host.as_str(),
            sanitized_command_diagnostic(command, &output)
        ))),
        Err(error) => Err(InstallError::Unsupported(format!(
            "{} native plugin command `{}` failed before its exact structured transition was observed: {error}",
            arguments.host.as_str(),
            command.join(" ")
        ))),
    }
}

fn codex_marketplace_add_revealed_expected_plugin(
    arguments: &UserArguments,
    expected_after: &HostStateSnapshot,
    observed_after: &HostStateSnapshot,
) -> Result<bool, InstallError> {
    let (HostStateSnapshot::Codex(expected), HostStateSnapshot::Codex(observed)) =
        (expected_after, observed_after)
    else {
        return Ok(false);
    };
    if expected.plugin.is_some() || observed.marketplace != expected.marketplace {
        return Ok(false);
    }
    let HostStateSnapshot::Codex(expected_with_plugin) =
        expected_host_state_after(arguments, HostMutation::CodexPluginAdded, expected_after)?
    else {
        return Err(InstallError::Internal(
            "Codex plugin transition produced a non-Codex state".to_owned(),
        ));
    };
    Ok(observed.plugin == expected_with_plugin.plugin)
}

fn codex_marketplace_add_revealed_stale_hive_plugin(
    arguments: &UserArguments,
    expected_after: &HostStateSnapshot,
    observed_after: &HostStateSnapshot,
) -> Result<bool, InstallError> {
    let (HostStateSnapshot::Codex(expected), HostStateSnapshot::Codex(observed)) =
        (expected_after, observed_after)
    else {
        return Ok(false);
    };
    let Some(observed_plugin) = observed.plugin.as_ref() else {
        return Ok(false);
    };
    if expected.plugin.is_some() || observed.marketplace != expected.marketplace {
        return Ok(false);
    }
    let HostStateSnapshot::Codex(expected_with_plugin) =
        expected_host_state_after(arguments, HostMutation::CodexPluginAdded, expected_after)?
    else {
        return Err(InstallError::Internal(
            "Codex plugin transition produced a non-Codex state".to_owned(),
        ));
    };
    let Some(expected_plugin) = expected_with_plugin.plugin.as_ref() else {
        return Err(InstallError::Internal(
            "Codex plugin transition did not produce a plugin state".to_owned(),
        ));
    };
    Ok(observed_plugin.enabled
        && observed_plugin.source_path == expected_plugin.source_path
        && observed_plugin.marketplace_source == expected_plugin.marketplace_source
        && observed_plugin.version != expected_plugin.version)
}

fn initial_host_snapshot(backup: &UserBackupManifest) -> Option<HostStateSnapshot> {
    match backup.host {
        UserHost::Codex => backup
            .codex_state_before
            .clone()
            .map(HostStateSnapshot::Codex),
        UserHost::Claude => backup
            .claude_state_before
            .clone()
            .map(HostStateSnapshot::Claude),
        UserHost::Antigravity => backup
            .antigravity_state_before
            .clone()
            .map(HostStateSnapshot::Antigravity),
    }
}

fn probe_host_snapshot(
    host: UserHost,
    executable: &QualifiedExecutable,
    runner: &impl CommandRunner,
) -> Result<HostStateSnapshot, InstallError> {
    match host {
        UserHost::Codex => probe_codex_state(executable, runner).map(HostStateSnapshot::Codex),
        UserHost::Claude => probe_claude_state(executable, runner).map(HostStateSnapshot::Claude),
        UserHost::Antigravity => {
            probe_antigravity_state(executable, runner).map(HostStateSnapshot::Antigravity)
        }
    }
}

fn expected_host_state_after(
    arguments: &UserArguments,
    mutation: HostMutation,
    before: &HostStateSnapshot,
) -> Result<HostStateSnapshot, InstallError> {
    match (mutation, before) {
        (HostMutation::CodexMarketplaceAdded, HostStateSnapshot::Codex(state)) => {
            let mut state = state.clone();
            state.marketplace = Some(CodexMarketplaceState {
                root: expected_codex_marketplace_root(arguments)?,
            });
            Ok(HostStateSnapshot::Codex(state))
        }
        (
            HostMutation::CodexPluginAdded | HostMutation::CodexPluginRefreshed,
            HostStateSnapshot::Codex(state),
        ) => {
            let root = expected_codex_marketplace_root(arguments)?;
            let mut state = state.clone();
            state.plugin = Some(CodexPluginState {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                enabled: true,
                source_path: expected_codex_plugin_source_path(arguments)?,
                marketplace_source: root,
            });
            Ok(HostStateSnapshot::Codex(state))
        }
        (
            HostMutation::ClaudeMarketplaceAdded | HostMutation::ClaudeMarketplaceRefreshed,
            HostStateSnapshot::Claude(state),
        ) => {
            let mut state = state.clone();
            state.marketplace = Some(ClaudeMarketplaceState {
                source: "directory".to_owned(),
                path: expected_claude_marketplace_path(arguments)?,
            });
            Ok(HostStateSnapshot::Claude(state))
        }
        (HostMutation::ClaudePluginInstalled, HostStateSnapshot::Claude(state)) => {
            let mut state = state.clone();
            state.plugin = Some(ClaudePluginState {
                version: env!("HIVE_PACKAGE_VERSION").to_owned(),
                enabled: true,
                scope: "user".to_owned(),
            });
            Ok(HostStateSnapshot::Claude(state))
        }
        // OV170-241: a refresh first removes the registered plugin; the `install` that follows
        // copies the current package afresh (see `activation_commands`).
        (HostMutation::ClaudePluginRefreshed, HostStateSnapshot::Claude(state)) => {
            let mut state = state.clone();
            state.plugin = None;
            Ok(HostStateSnapshot::Claude(state))
        }
        (
            HostMutation::AntigravityPluginInstalled | HostMutation::AntigravityPluginRefreshed,
            HostStateSnapshot::Antigravity(state),
        ) => {
            let mut state = state.clone();
            // `plugin install` replaces the files but keeps the user's enabled choice.
            let enabled = state.plugin.as_ref().is_none_or(|plugin| plugin.enabled);
            state.plugin = Some(AntigravityPluginState {
                enabled,
                ..expected_antigravity_plugin_state()
            });
            Ok(HostStateSnapshot::Antigravity(state))
        }
        _ => Err(InstallError::Internal(
            "host mutation does not match the structured host state".to_owned(),
        )),
    }
}

fn activation_commands<'a>(
    host: UserHost,
    backup: &UserBackupManifest,
    marketplace_text: &'a str,
) -> Result<Vec<ActivationCommand<'a>>, InstallError> {
    match host {
        UserHost::Codex => {
            let mut commands = Vec::new();
            let before = backup.codex_state_before.as_ref().ok_or_else(|| {
                InstallError::Internal(
                    "Codex transaction omitted the pre-mutation structured state".to_owned(),
                )
            })?;
            if before.marketplace.is_none() {
                commands.push((
                    vec!["plugin", "marketplace", "add", marketplace_text, "--json"],
                    Some(HostMutation::CodexMarketplaceAdded),
                ));
            }
            commands.push((
                vec!["plugin", "add", "aigent-hive@aigent-hive", "--json"],
                Some(if before.plugin.is_some() {
                    HostMutation::CodexPluginRefreshed
                } else {
                    HostMutation::CodexPluginAdded
                }),
            ));
            Ok(commands)
        }
        UserHost::Claude => {
            let mut commands = vec![(vec!["plugin", "validate", marketplace_text], None)];
            let before = backup.claude_state_before.as_ref().ok_or_else(|| {
                InstallError::Internal(
                    "Claude transaction omitted the pre-mutation structured state".to_owned(),
                )
            })?;
            if before.marketplace.is_some() {
                commands.push((
                    vec!["plugin", "marketplace", "update", "aigent-hive"],
                    Some(HostMutation::ClaudeMarketplaceRefreshed),
                ));
            } else {
                commands.push((
                    vec![
                        "plugin",
                        "marketplace",
                        "add",
                        marketplace_text,
                        "--scope",
                        "user",
                    ],
                    Some(HostMutation::ClaudeMarketplaceAdded),
                ));
            }
            // OV170-241: never `plugin update`. Claude Code skips it when the version string is
            // unchanged, and it reuses any cache folder already named after the new version, so
            // a copy left by an earlier test (all named `0.17.0`) stayed stale even into the
            // stable `0.17.0`. `install` on a registered plugin does nothing; `uninstall` then
            // `install` always copies the current package, whatever folders remain.
            if before.plugin.is_some() {
                commands.push((
                    vec![
                        "plugin",
                        "uninstall",
                        "aigent-hive@aigent-hive",
                        "--scope",
                        "user",
                    ],
                    Some(HostMutation::ClaudePluginRefreshed),
                ));
            }
            commands.push((
                vec![
                    "plugin",
                    "install",
                    "aigent-hive@aigent-hive",
                    "--scope",
                    "user",
                ],
                Some(HostMutation::ClaudePluginInstalled),
            ));
            Ok(commands)
        }
        UserHost::Antigravity => {
            let before = backup.antigravity_state_before.as_ref().ok_or_else(|| {
                InstallError::Internal(
                    "Antigravity transaction omitted the pre-mutation structured state".to_owned(),
                )
            })?;
            Ok(vec![
                (vec!["plugin", "validate", marketplace_text], None),
                (
                    vec!["plugin", "install", marketplace_text],
                    Some(if before.plugin.is_some() {
                        HostMutation::AntigravityPluginRefreshed
                    } else {
                        HostMutation::AntigravityPluginInstalled
                    }),
                ),
            ])
        }
    }
}

fn validate_plugin_package(arguments: &UserArguments, plan: &UserPlan) -> Result<(), InstallError> {
    let root = match arguments.host {
        UserHost::Codex | UserHost::Claude => plan
            .marketplace_root
            .as_ref()
            .ok_or_else(|| InstallError::Internal("plugin marketplace root is missing".to_owned()))?
            .join("plugins/aigent-hive"),
        UserHost::Antigravity => plan
            .marketplace_root
            .as_ref()
            .ok_or_else(|| {
                InstallError::Internal("Antigravity plugin source root is missing".to_owned())
            })?
            .clone(),
    };
    let manifest = match arguments.host {
        UserHost::Codex => ".codex-plugin/plugin.json",
        UserHost::Claude => ".claude-plugin/plugin.json",
        UserHost::Antigravity => "plugin.json",
    };
    for relative in [manifest, "skills/user-setup/SKILL.md"] {
        let path = root.join(relative);
        if read_optional_regular(&arguments.root_cap, &path, MAX_USER_FILE_BYTES)?.is_none() {
            return Err(InstallError::Verification(format!(
                "installed plugin package is missing {relative}"
            )));
        }
    }
    Ok(())
}

fn success_result(
    operation: UserOperation,
    arguments: &UserArguments,
    plan: &UserPlan,
    code: &'static str,
    message: &'static str,
    backup: Option<&str>,
) -> ActionResult {
    let action = action_name(operation, arguments.mode);
    let mut result = ActionResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code,
        message: message.to_owned(),
        changed_paths: plan.changed_paths.clone(),
        evidence: vec![Evidence {
            kind: "report",
            locator: format!("user-install-plan:{}", arguments.host.as_str()),
            digest: plan.plan_digest.clone(),
        }],
        next_action: match arguments.mode {
            UserMode::DryRun => Some(format!(
                "run with --host {} --apply to activate this exact user installation plan",
                arguments.host.as_str()
            )),
            _ => None,
        },
        data: Some(json!({
            "host": arguments.host.as_str(),
            "scope": "user",
            "product_version": env!("CARGO_PKG_VERSION"),
            "host_version_range": arguments.host.version_range(),
            "qualified_host_version": plan.qualified_host_version,
            "backup": backup,
            "foreign_guidance_preserved": true,
            "provider_credentials_requested": false
        })),
    };
    attach_migration_guide(
        &mut result,
        plan.prior_product_version.as_deref(),
        arguments.host,
        false,
    );
    result
}

/// Points an install or update result at the migration guide when the replaced install record
/// predates it (OV170-052). An applied change also gets the guide as its next action.
fn attach_migration_guide(
    result: &mut ActionResult,
    prior: Option<&str>,
    host: UserHost,
    applied: bool,
) {
    let Some(pointer) = crate::migration::pointer(prior, Some(host.as_str())) else {
        return;
    };
    if applied {
        let next = crate::migration::pointer_sentence(&pointer);
        result.next_action = Some(match result.next_action.take() {
            Some(existing) => format!("{existing}; then {next}"),
            None => next,
        });
    }
    match result.data.as_mut() {
        Some(serde_json::Value::Object(map)) => {
            map.insert("migration_guide".to_owned(), pointer);
        }
        _ => result.data = Some(json!({ "migration_guide": pointer })),
    }
}

/// The oldest product version among this user's host install records (OV170-052). Only the
/// migration guide pointer depends on it, so an unreadable record is skipped.
pub(crate) fn oldest_installed_product_version(root: &Path) -> Option<String> {
    let cap = open_user_root(root).ok()?;
    [UserHost::Codex, UserHost::Claude, UserHost::Antigravity]
        .iter()
        .filter_map(|host| {
            let relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
            let bytes = read_optional_regular(&cap, &relative, MAX_USER_FILE_BYTES).ok()??;
            let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
            let version = value["product_version"].as_str()?.to_owned();
            Some((parse_three_part_version(&version).ok()?, version))
        })
        .min()
        .map(|(_, version)| version)
}

fn failure(action: &'static str, error: &InstallError) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status: error.status(),
        exit_code: error.exit_code(),
        code: match error {
            InstallError::Input(_) => "hive.user-install-invalid-input",
            InstallError::Conflict(_) => "hive.user-install-conflict",
            InstallError::Unsupported(_) => "hive.user-install-unsupported",
            InstallError::Verification(_) => "hive.user-install-verification-failed",
            InstallError::Internal(_) => "hive.internal-error",
        },
        message: error.message().to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: host_state::next_step(
            action,
            error.message(),
            crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko,
        ),
        data: None,
    }
}

fn read_installed_manifest(
    root: &Dir,
    relative: &Path,
    host: UserHost,
) -> Result<Option<UserOwnershipManifest>, InstallError> {
    let Some(bytes) = read_optional_regular(root, relative, MAX_USER_FILE_BYTES)? else {
        return Ok(None);
    };
    let manifest = serde_json::from_slice::<UserOwnershipManifest>(&bytes).map_err(|_| {
        InstallError::Conflict(format!(
            "installed ownership manifest is malformed: {}",
            relative.display()
        ))
    })?;
    if manifest.schema_version != 1
        || manifest.host != host
        || !recognized_host_version_range(host, &manifest.host_version_range)
        || !valid_sha256(&manifest.source_release_digest)
        || !valid_sha256(&manifest.plan_digest)
        || manifest.entries.is_empty()
        || validate_relative(Path::new(&manifest.guidance_path)).is_err()
        || !permissions_match_managed_mode(file_permissions(root, relative)?, false)
    {
        return Err(InstallError::Conflict(format!(
            "installed ownership manifest binding is invalid: {}",
            relative.display()
        )));
    }
    let mut previous = None;
    for entry in &manifest.entries {
        let path = Path::new(&entry.path);
        validate_relative(path)?;
        if previous.is_some_and(|value: &str| value >= entry.path.as_str())
            || !valid_sha256(&entry.digest)
            || entry.unix_mode != installed_unix_mode(entry.executable)
            || entry.ownership.is_empty()
        {
            return Err(InstallError::Conflict(format!(
                "installed ownership manifest inventory is invalid: {}",
                relative.display()
            )));
        }
        previous = Some(entry.path.as_str());
    }
    Ok(Some(manifest))
}

fn recognized_host_version_range(host: UserHost, range: &str) -> bool {
    range == host.version_range()
        || (host == UserHost::Antigravity
            && matches!(
                range,
                ">=1.1.7 <1.2.0" | ">=1.1.7 <2.0.0" | ">=2.3.1 <3.0.0"
            ))
}

fn valid_sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn read_optional_regular(
    root: &Dir,
    relative: &Path,
    maximum: u64,
) -> Result<Option<Vec<u8>>, InstallError> {
    validate_relative(relative)?;
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(None);
    };
    let metadata = match parent.symlink_metadata(&name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_internal("inspect", relative, error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > maximum {
        return Err(InstallError::Conflict(format!(
            "user installation path must be a bounded no-follow regular file: {}",
            relative.display()
        )));
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let mut file = parent
        .open_with(&name, &options)
        .map_err(|error| io_internal("open", relative, error))?;
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    Read::by_ref(&mut file)
        .take(maximum.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| io_internal("read", relative, error))?;
    if bytes.len() as u64 != metadata.len() || bytes.len() as u64 > maximum {
        return Err(InstallError::Conflict(format!(
            "user installation path changed during no-follow read: {}",
            relative.display()
        )));
    }
    Ok(Some(bytes))
}

fn read_optional_regular_tree(
    root: &Dir,
    relative: &Path,
) -> Result<Option<RegularTree>, InstallError> {
    let Some((tree, other)) = read_optional_tree(root, relative)? else {
        return Ok(None);
    };
    match other.first() {
        None => Ok(Some(tree)),
        Some(entry) => Err(InstallError::Conflict(format!(
            "Antigravity plugin stage contains a non-regular entry: {}",
            entry.display()
        ))),
    }
}

/// The same, with the links, special files and oversized files beside the tree. They are never
/// read or followed.
fn read_optional_tree(
    root: &Dir,
    relative: &Path,
) -> Result<Option<(RegularTree, Vec<PathBuf>)>, InstallError> {
    validate_relative(relative)?;
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(None);
    };
    let metadata = match parent.symlink_metadata(&name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_internal("inspect tree", relative, error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(InstallError::Conflict(format!(
            "Antigravity plugin stage must be a no-follow directory: {}",
            relative.display()
        )));
    }
    let directory = parent.open_dir_nofollow(&name).map_err(|error| {
        InstallError::Conflict(format!(
            "cannot pin Antigravity plugin stage {}: {error}",
            relative.display()
        ))
    })?;
    let mut tree = RegularTree::default();
    let mut other = Vec::new();
    let mut total_bytes = 0_u64;
    read_regular_tree(
        &directory,
        Path::new(""),
        0,
        &mut tree,
        &mut other,
        &mut total_bytes,
    )?;
    Ok(Some((tree, other)))
}

fn read_regular_tree(
    directory: &Dir,
    prefix: &Path,
    depth: usize,
    tree: &mut RegularTree,
    other: &mut Vec<PathBuf>,
    total_bytes: &mut u64,
) -> Result<(), InstallError> {
    let entries = directory.entries().map_err(|error| {
        InstallError::Internal(format!(
            "cannot enumerate Antigravity plugin stage: {error}"
        ))
    })?;
    for entry in entries {
        let name = entry
            .map_err(|error| {
                InstallError::Internal(format!(
                    "cannot read Antigravity plugin stage entry: {error}"
                ))
            })?
            .file_name();
        let relative = prefix.join(&name);
        let metadata = directory.symlink_metadata(&name).map_err(|error| {
            InstallError::Internal(format!(
                "cannot inspect Antigravity plugin stage entry {}: {error}",
                relative.display()
            ))
        })?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            if tree.directories.len() >= MAX_ANTIGRAVITY_STAGE_DIRECTORIES {
                return Err(InstallError::Conflict(format!(
                    "Antigravity plugin stage exceeds {MAX_ANTIGRAVITY_STAGE_DIRECTORIES} directories"
                )));
            }
            if depth >= MAX_ANTIGRAVITY_STAGE_DEPTH {
                return Err(InstallError::Conflict(format!(
                    "Antigravity plugin stage exceeds depth {MAX_ANTIGRAVITY_STAGE_DEPTH}"
                )));
            }
            tree.directories.insert(relative.clone());
            let child = directory.open_dir_nofollow(&name).map_err(|error| {
                InstallError::Conflict(format!(
                    "cannot pin Antigravity plugin stage directory {}: {error}",
                    relative.display()
                ))
            })?;
            read_regular_tree(&child, &relative, depth + 1, tree, other, total_bytes)?;
            continue;
        }
        if tree.files.len() + other.len() >= MAX_ANTIGRAVITY_STAGE_FILES {
            return Err(InstallError::Conflict(format!(
                "Antigravity plugin stage exceeds {MAX_ANTIGRAVITY_STAGE_FILES} files"
            )));
        }
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > MAX_USER_FILE_BYTES
        {
            other.push(relative);
            continue;
        }
        let bytes = read_optional_regular(directory, Path::new(&name), MAX_USER_FILE_BYTES)?
            .ok_or_else(|| {
                InstallError::Conflict(format!(
                    "Antigravity plugin stage changed during inspection: {}",
                    relative.display()
                ))
            })?;
        *total_bytes = total_bytes
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| InstallError::Conflict("Antigravity stage size overflow".to_owned()))?;
        if *total_bytes > MAX_ANTIGRAVITY_STAGE_BYTES {
            return Err(InstallError::Conflict(format!(
                "Antigravity plugin stage exceeds {MAX_ANTIGRAVITY_STAGE_BYTES} bytes"
            )));
        }
        tree.files.insert(relative, bytes);
    }
    Ok(())
}

fn write_atomic(
    root: &Dir,
    relative: &Path,
    bytes: &[u8],
    executable: bool,
    expected: Option<&[u8]>,
    expected_permissions: Option<FilePermissions>,
) -> Result<(), InstallError> {
    cas_activate(
        root,
        relative,
        expected.map(|bytes| ExpectedFile {
            bytes,
            permissions: expected_permissions.expect("existing file requires permission token"),
        }),
        Some(bytes),
        FilePermissions {
            executable,
            unix_mode: None,
        },
    )
}

fn write_atomic_with_permissions(
    root: &Dir,
    relative: &Path,
    bytes: &[u8],
    permissions: FilePermissions,
    expected: Option<&[u8]>,
    expected_permissions: Option<FilePermissions>,
) -> Result<(), InstallError> {
    cas_activate(
        root,
        relative,
        expected.map(|bytes| ExpectedFile {
            bytes,
            permissions: expected_permissions.expect("existing file requires permission token"),
        }),
        Some(bytes),
        permissions,
    )
}

fn capability_parent(
    root: &Dir,
    relative: &Path,
    create: bool,
) -> Result<Option<(Dir, OsString)>, InstallError> {
    validate_relative(relative)?;
    let name = relative
        .file_name()
        .ok_or_else(|| InstallError::Input("user path has no file name".to_owned()))?
        .to_os_string();
    let mut current = root
        .try_clone()
        .map_err(|error| InstallError::Internal(format!("cannot clone user root: {error}")))?;
    if let Some(parent) = relative.parent() {
        for component in parent.components() {
            let component = component.as_os_str();
            match current.symlink_metadata(component) {
                Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                Ok(_) => {
                    return Err(InstallError::Conflict(format!(
                        "user installation ancestor is not a no-follow directory: {}",
                        relative.display()
                    )))
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
                    match current.create_dir(component) {
                        Ok(()) => {}
                        // Another command created it just now; it is opened and checked below.
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => {
                            return Err(InstallError::Conflict(format!(
                                "cannot create user installation ancestor {}: {error}",
                                relative.display()
                            )))
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(io_internal("inspect ancestor", relative, error)),
            }
            current = current.open_dir_nofollow(component).map_err(|error| {
                InstallError::Conflict(format!(
                    "cannot pin user installation ancestor {}: {error}",
                    relative.display()
                ))
            })?;
        }
    }
    Ok(Some((current, name)))
}

fn validate_relative(path: &Path) -> Result<(), InstallError> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(InstallError::Input(format!(
            "unsafe user-relative path: {}",
            path.display()
        )));
    }
    Ok(())
}

fn cas_activate(
    root: &Dir,
    relative: &Path,
    expected: Option<ExpectedFile<'_>>,
    desired: Option<&[u8]>,
    permissions: FilePermissions,
) -> Result<(), InstallError> {
    cas_activate_with_barrier(root, relative, expected, desired, permissions, None)
}

#[derive(Clone, Copy)]
struct ExpectedFile<'a> {
    bytes: &'a [u8],
    permissions: FilePermissions,
}

type CasBarrier<'a> = Option<&'a dyn Fn(&Dir, &OsStr, &Dir)>;

#[allow(clippy::too_many_lines)]
fn cas_activate_with_barrier(
    root: &Dir,
    relative: &Path,
    expected: Option<ExpectedFile<'_>>,
    desired: Option<&[u8]>,
    permissions: FilePermissions,
    after_claim: CasBarrier<'_>,
) -> Result<(), InstallError> {
    if expected.is_none() {
        return match desired {
            Some(bytes) => create_new_exclusive(root, relative, bytes, permissions),
            None => match read_optional_regular(root, relative, MAX_USER_FILE_BYTES)? {
                None => Ok(()),
                Some(_) => Err(InstallError::Conflict(format!(
                    "user installation path appeared before exclusive deletion: {}",
                    relative.display()
                ))),
            },
        };
    }
    let expected = expected.expect("checked");
    let (parent, name) = capability_parent(root, relative, false)?.ok_or_else(|| {
        InstallError::Conflict(format!(
            "user installation path disappeared before atomic claim: {}",
            relative.display()
        ))
    })?;
    let quarantine_name = claim_name(relative);
    parent.create_dir(&quarantine_name).map_err(|error| {
        InstallError::Conflict(format!(
            "prior user installation claim requires recovery at {}: {error}",
            recovery_locator(relative).display()
        ))
    })?;
    step(relative);
    let quarantine = parent
        .open_dir_nofollow(&quarantine_name)
        .map_err(|error| {
            InstallError::Internal(format!("cannot open user installation claim: {error}"))
        })?;
    if let Err(error) = parent.rename(&name, &quarantine, OsStr::new("claimed.bin")) {
        drop(quarantine);
        let _ = remove_emptied_dir(&parent, quarantine_name.as_ref());
        return Err(InstallError::Conflict(format!(
            "user installation path changed before atomic claim at {}: {error}",
            relative.display()
        )));
    }
    step(relative);
    if let Some(barrier) = after_claim {
        barrier(&parent, &name, &quarantine);
    }
    let claimed_maximum = u64::try_from(expected.bytes.len())
        .unwrap_or(u64::MAX)
        .max(MAX_USER_FILE_BYTES);
    let claimed = read_optional_regular(&quarantine, Path::new("claimed.bin"), claimed_maximum)?
        .ok_or_else(|| {
            InstallError::Verification(format!(
                "claimed user installation object is missing at {}",
                recovery_locator(relative).display()
            ))
        })?;
    let claimed_permissions = file_permissions(&quarantine, Path::new("claimed.bin"))?;
    if claimed != expected.bytes || claimed_permissions != expected.permissions {
        restore_claim(&parent, &name, quarantine, &quarantine_name, relative)?;
        return Err(InstallError::Conflict(format!(
            "user installation claimed concurrently changed bytes or permissions: {}",
            relative.display()
        )));
    }
    match desired {
        Some(bytes) => {
            stage_file(&quarantine, "replacement.bin", bytes, permissions, relative).map_err(
                |error| {
                    InstallError::Verification(format!(
                        "{}; exact prior object retained at {}",
                        error.message(),
                        recovery_locator(relative).display()
                    ))
                },
            )?;
            step(relative);
            publish_exclusive(&quarantine, OsStr::new("replacement.bin"), &parent, &name)
                .map_err(|error| retained_claim_error(relative, "publish replacement", error))?;
            step(relative);
            quarantine.remove_file("replacement.bin").map_err(|error| {
                retained_claim_error(relative, "clean staged replacement", error)
            })?;
            step(relative);
        }
        None => match parent.symlink_metadata(&name) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(retained_claim_error(
                    relative,
                    "publish deletion because destination was reoccupied",
                    "destination occupied",
                ))
            }
            Err(error) => return Err(retained_claim_error(relative, "inspect deletion", error)),
        },
    }
    quarantine
        .remove_file("claimed.bin")
        .map_err(|error| retained_claim_error(relative, "clean prior bytes", error))?;
    step(relative);
    drop(quarantine);
    remove_emptied_dir(&parent, quarantine_name.as_ref())
        .map_err(|error| retained_claim_error(relative, "clean claim directory", error))
}

fn create_new_exclusive(
    root: &Dir,
    relative: &Path,
    bytes: &[u8],
    permissions: FilePermissions,
) -> Result<(), InstallError> {
    let (parent, name) = capability_parent(root, relative, true)?.ok_or_else(|| {
        InstallError::Internal("created user installation parent disappeared".to_owned())
    })?;
    let quarantine_name = claim_name(relative);
    parent.create_dir(&quarantine_name).map_err(|error| {
        InstallError::Conflict(format!(
            "prior user installation claim requires recovery at {}: {error}",
            recovery_locator(relative).display()
        ))
    })?;
    step(relative);
    let quarantine = parent
        .open_dir_nofollow(&quarantine_name)
        .map_err(|error| {
            InstallError::Internal(format!("cannot open user installation claim: {error}"))
        })?;
    if let Err(error) = stage_file(&quarantine, "replacement.bin", bytes, permissions, relative) {
        let _ = quarantine.remove_file("replacement.bin");
        drop(quarantine);
        if let Err(cleanup) = remove_emptied_dir(&parent, quarantine_name.as_ref()) {
            return Err(InstallError::Verification(format!(
                "{}; empty creation claim cleanup failed at {}: {cleanup}",
                error.message(),
                recovery_locator(relative).display()
            )));
        }
        return Err(error);
    }
    step(relative);
    if let Err(error) =
        publish_exclusive(&quarantine, OsStr::new("replacement.bin"), &parent, &name)
    {
        let _ = quarantine.remove_file("replacement.bin");
        drop(quarantine);
        let _ = remove_emptied_dir(&parent, quarantine_name.as_ref());
        return Err(InstallError::Conflict(format!(
            "user installation destination appeared before exclusive activation at {}: {error}",
            relative.display()
        )));
    }
    step(relative);
    quarantine
        .remove_file("replacement.bin")
        .map_err(|error| retained_claim_error(relative, "clean staged creation", error))?;
    step(relative);
    drop(quarantine);
    remove_emptied_dir(&parent, quarantine_name.as_ref())
        .map_err(|error| retained_claim_error(relative, "clean creation claim", error))
}

fn stage_file(
    directory: &Dir,
    name: &str,
    bytes: &[u8],
    permissions: FilePermissions,
    relative: &Path,
) -> Result<(), InstallError> {
    hive_core::file_ops::stage(directory, OsStr::new(name), bytes, |file| {
        set_file_permissions(file, permissions, relative)
    })
    .map_err(|error| match error {
        hive_core::file_ops::StageError::Create(error) => io_internal("stage", relative, error),
        hive_core::file_ops::StageError::Configure(error) => error,
        hive_core::file_ops::StageError::Write(error) => {
            io_internal("write staged", relative, error)
        }
    })
}

fn restore_claim(
    parent: &Dir,
    name: &OsStr,
    quarantine: Dir,
    quarantine_name: &OsStr,
    relative: &Path,
) -> Result<(), InstallError> {
    publish_exclusive(&quarantine, OsStr::new("claimed.bin"), parent, name)
        .map_err(|error| retained_claim_error(relative, "restore claimed bytes", error))?;
    quarantine
        .remove_file("claimed.bin")
        .map_err(|error| retained_claim_error(relative, "clean restored claim", error))?;
    drop(quarantine);
    remove_emptied_dir(parent, quarantine_name)
        .map_err(|error| retained_claim_error(relative, "clean restored claim directory", error))
}

pub(crate) fn claim_name(relative: &Path) -> OsString {
    let digest = sha256_digest(portable(relative).as_bytes());
    OsString::from(format!(
        ".hive-user-claim-{}",
        digest.trim_start_matches("sha256:")
    ))
}

fn recovery_locator(relative: &Path) -> PathBuf {
    relative
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(claim_name(relative))
        .join("claimed.bin")
}

fn retained_claim_error(
    relative: &Path,
    operation: &str,
    error: impl std::fmt::Display,
) -> InstallError {
    InstallError::Verification(format!(
        "cannot {operation} for {}; exact prior object retained at {}: {error}",
        relative.display(),
        recovery_locator(relative).display()
    ))
}

fn capability_metadata(
    root: &Dir,
    relative: &Path,
) -> Result<Result<cap_std::fs::Metadata, io::Error>, InstallError> {
    let Some((parent, name)) = capability_parent(root, relative, false)? else {
        return Ok(Err(io::Error::from(io::ErrorKind::NotFound)));
    };
    Ok(parent.symlink_metadata(name))
}

fn io_internal(operation: &str, relative: &Path, error: impl std::fmt::Display) -> InstallError {
    InstallError::Internal(format!(
        "cannot {operation} user installation path {}: {error}",
        relative.display()
    ))
}

#[cfg(unix)]
fn set_file_permissions(
    file: &cap_std::fs::File,
    permissions: FilePermissions,
    relative: &Path,
) -> Result<(), InstallError> {
    let mode = permissions
        .unix_mode
        .unwrap_or(if permissions.executable { 0o755 } else { 0o644 });
    file.set_permissions(cap_primitives::fs::Permissions::from_mode(mode))
        .map_err(|error| io_internal("set permissions on", relative, error))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_file_permissions(
    _file: &cap_std::fs::File,
    _permissions: FilePermissions,
    _relative: &Path,
) -> Result<(), InstallError> {
    Ok(())
}

#[cfg(unix)]
fn is_executable(root: &Dir, relative: &Path) -> Result<bool, InstallError> {
    match capability_metadata(root, relative)? {
        Ok(metadata) => Ok(metadata.permissions().mode() & 0o111 != 0),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(InstallError::Internal(format!(
            "cannot inspect permissions for {}: {error}",
            relative.display()
        ))),
    }
}

#[cfg(unix)]
fn file_permissions(root: &Dir, relative: &Path) -> Result<FilePermissions, InstallError> {
    capability_metadata(root, relative)?
        .map(|metadata| {
            let mode = metadata.permissions().mode() & 0o7777;
            FilePermissions {
                executable: mode & 0o111 != 0,
                unix_mode: Some(mode),
            }
        })
        .map_err(|error| {
            InstallError::Internal(format!(
                "cannot inspect permissions for {}: {error}",
                relative.display()
            ))
        })
}

#[cfg(not(unix))]
fn is_executable(root: &Dir, relative: &Path) -> Result<bool, InstallError> {
    Ok(capability_metadata(root, relative)?.is_ok())
}

#[cfg(not(unix))]
fn file_permissions(root: &Dir, relative: &Path) -> Result<FilePermissions, InstallError> {
    Ok(FilePermissions {
        executable: is_executable(root, relative)?,
        unix_mode: None,
    })
}

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn json_line(value: &impl Serialize) -> Result<Vec<u8>, InstallError> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| InstallError::Internal(format!("cannot encode JSON: {error}")))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn unix_seconds() -> Result<u64, InstallError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| InstallError::Internal("system clock is before Unix epoch".to_owned()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    mod app_copies;
    mod check_drift;
    mod check_record;
    mod knowledge_notes;
    mod own_files;
    mod plugin_damage;
    pub(crate) mod plugin_switch;
    mod uninstall_repair;
    mod user_files;

    #[test]
    fn relative_dot_user_root_is_accepted() {
        open_user_root(Path::new(".")).expect("relative user root resolves");
    }

    #[cfg(unix)]
    #[test]
    fn private_setup_records_use_owner_only_modes_and_recover_old_public_records() {
        use std::os::unix::fs::PermissionsExt;
        for published in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = Dir::open_ambient_dir(temp.path(), ambient_authority()).unwrap();
            for relative in [
                ".hive/config/setup-progress/recovery/test.projection.json",
                ".hive/history/lifecycle/test.json",
            ] {
                let relative = Path::new(relative);
                replace_user_setup_file(&root, relative, None, Some(b"before")).unwrap();
                assert_eq!(host_policy_mode(&root, relative).unwrap(), Some(0o600));
                fs::set_permissions(
                    temp.path().join(relative),
                    fs::Permissions::from_mode(0o644),
                )
                .unwrap();
                interrupt_setup_replace(&root, relative, b"before", b"after", published);
                recover_user_setup_file(
                    &root,
                    relative,
                    &sha256_digest(b"before"),
                    &sha256_digest(b"after"),
                    Some(0o644),
                )
                .unwrap();
                let expected = if published {
                    b"after".as_slice()
                } else {
                    b"before".as_slice()
                };
                assert_eq!(
                    read_user_setup_file(&root, relative, 64).unwrap().unwrap(),
                    expected
                );
                replace_user_setup_file(&root, relative, Some(expected), Some(b"final")).unwrap();
                assert_eq!(host_policy_mode(&root, relative).unwrap(), Some(0o600));
            }
        }
        assert_eq!(
            setup_file_mode(Path::new(".hive/config/harness.toml")),
            Some(0o644)
        );
    }

    #[cfg(unix)]
    #[test]
    fn widening_published_recovery_record_permissions_refuses_recovery() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(temp.path(), ambient_authority()).unwrap();
        let relative = Path::new(".hive/config/setup-progress/user.yml");
        interrupt_setup_creation(&root, relative, Some(b"pending"), true);
        fs::set_permissions(
            temp.path().join(relative),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(recover_user_setup_file(
            &root,
            relative,
            "absent",
            &sha256_digest(b"pending"),
            None
        )
        .is_err());
        assert_eq!(fs::read(temp.path().join(relative)).unwrap(), b"pending");
    }
    use crate::usage::{CommandOutput, QualifiedExecutable, SensorError};
    use crate::user_setup::DiscordNoticePreferences;
    use std::sync::Mutex;
    use tempfile::tempdir;

    #[test]
    fn setup_recovery_restores_a_claimed_file_before_resuming_its_replace() {
        let temporary = tempdir().unwrap();
        let (_, root) = open_canonical_user_root_for_setup(temporary.path()).unwrap();
        let relative = Path::new(".agents/directives/00-hive-user.md");
        replace_user_setup_file(&root, relative, None, Some(b"old directive")).unwrap();
        let permissions = file_permissions(&root, relative).unwrap();
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = cas_activate_with_barrier(
                &root,
                relative,
                Some(ExpectedFile {
                    bytes: b"old directive",
                    permissions,
                }),
                Some(b"new directive"),
                FilePermissions {
                    executable: false,
                    unix_mode: None,
                },
                Some(&|_, _, _| panic!("injected interruption after claim")),
            );
        }));
        assert!(interrupted.is_err());
        assert!(!temporary.path().join(relative).exists());
        recover_user_setup_file(
            &root,
            relative,
            &sha256_digest(b"old directive"),
            &sha256_digest(b"new directive"),
            permissions.unix_mode,
        )
        .unwrap();
        assert_eq!(
            read_user_setup_file(&root, relative, 1024).unwrap(),
            Some(b"old directive".to_vec())
        );
        replace_user_setup_file(
            &root,
            relative,
            Some(b"old directive"),
            Some(b"new directive"),
        )
        .unwrap();
        assert_eq!(
            read_user_setup_file(&root, relative, 1024).unwrap(),
            Some(b"new directive".to_vec())
        );
    }

    struct FakeRunner {
        calls: Mutex<Vec<String>>,
    }

    impl FakeRunner {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    struct UnavailableRunner;

    struct VersionRunner {
        stdout: Vec<u8>,
        success: bool,
    }

    impl CommandRunner for VersionRunner {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            Ok(QualifiedExecutable::synthetic(program))
        }

        fn run(
            &self,
            _program: &QualifiedExecutable,
            arguments: &[&str],
            _timeout: Duration,
            _output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            assert_eq!(arguments, ["--version"]);
            Ok(CommandOutput {
                stderr: Vec::new(),
                exit_code: None,
                success: self.success,
                stdout: self.stdout.clone(),
            })
        }
    }

    impl CommandRunner for UnavailableRunner {
        fn qualify(&self, _program: &str) -> Result<QualifiedExecutable, SensorError> {
            Err(SensorError::Unavailable)
        }

        fn run(
            &self,
            _program: &QualifiedExecutable,
            _arguments: &[&str],
            _timeout: Duration,
            _output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            panic!("unavailable runner must not execute a command")
        }
    }

    #[derive(Clone, Copy)]
    enum HostSabotage {
        None,
        LatentCodexPluginActivation,
        StaleCodexHivePluginActivation,
        FailBeforeMarketplaceMutation,
        FailAfterMarketplaceMutation,
        FailBeforePluginMutation,
        FailAfterPluginMutation,
        DeleteInstalledSkill,
        TamperGuidanceAfterActivation,
        CrashAfterPluginInverse,
        FailAfterPluginMutationAndCompensation,
        DriftBeforeFirstMutation,
        DriftBeforeSecondMutation,
        DriftBeforeLaterCompensation,
        ForeignAfterFailedForward,
        ForeignAfterFailedCompensation,
        DanglingCodexMarketplace,
        DanglingClaudeMarketplace,
        RejectClaudeMarketplaceSource,
    }

    struct StatefulHostRunner {
        root: PathBuf,
        calls: Mutex<Vec<String>>,
        qualified_host: Mutex<String>,
        marketplace_installed: Mutex<bool>,
        codex_marketplace_added: Mutex<bool>,
        claude_marketplace_dangling: Mutex<bool>,
        claude_dangling_path: Mutex<PathBuf>,
        plugin_installed: Mutex<bool>,
        plugin_stale: Mutex<bool>,
        plugin_enabled: Mutex<bool>,
        marketplace_probe_count: Mutex<usize>,
        compensation_failures: Mutex<usize>,
        sabotage: HostSabotage,
    }

    impl StatefulHostRunner {
        fn assert_claude_marketplace_source(&self, arguments: &[&str]) {
            if self.qualified_host.lock().expect("host").as_str() != "claude" {
                return;
            }
            #[cfg(windows)]
            assert!(
                !arguments[3].starts_with(r"\\?\"),
                "Claude marketplace registration rejects verbatim Windows paths"
            );
            let root = Path::new(arguments[3]);
            let marketplace: serde_json::Value = serde_json::from_slice(
                &fs::read(root.join(".claude-plugin/marketplace.json"))
                    .expect("marketplace exists before registration"),
            )
            .expect("valid marketplace JSON");
            assert_eq!(marketplace["name"], "aigent-hive");
            assert_eq!(marketplace["plugins"][0]["source"], "./plugins/aigent-hive");
            let plugin: serde_json::Value = serde_json::from_slice(
                &fs::read(root.join("plugins/aigent-hive/.claude-plugin/plugin.json"))
                    .expect("plugin exists before registration"),
            )
            .expect("valid plugin JSON");
            assert_eq!(plugin["name"], "aigent-hive");
            assert_eq!(plugin["version"], env!("HIVE_PACKAGE_VERSION"));
            assert!(root
                .join("plugins/aigent-hive/skills/user-setup/SKILL.md")
                .is_file());
        }

        fn new(root: &Path, sabotage: HostSabotage) -> Self {
            Self {
                root: root.canonicalize().expect("canonical fake host root"),
                calls: Mutex::new(Vec::new()),
                qualified_host: Mutex::new(String::new()),
                marketplace_installed: Mutex::new(matches!(
                    sabotage,
                    HostSabotage::DanglingClaudeMarketplace
                )),
                codex_marketplace_added: Mutex::new(false),
                claude_marketplace_dangling: Mutex::new(matches!(
                    sabotage,
                    HostSabotage::DanglingClaudeMarketplace
                )),
                claude_dangling_path: Mutex::new(
                    root.canonicalize()
                        .expect("canonical fake host root")
                        .join("deleted-temp/marketplaces/claude"),
                ),
                plugin_installed: Mutex::new(matches!(
                    sabotage,
                    HostSabotage::LatentCodexPluginActivation
                        | HostSabotage::StaleCodexHivePluginActivation
                        | HostSabotage::DanglingClaudeMarketplace
                )),
                plugin_stale: Mutex::new(matches!(
                    sabotage,
                    HostSabotage::StaleCodexHivePluginActivation
                )),
                plugin_enabled: Mutex::new(true),
                marketplace_probe_count: Mutex::new(0),
                compensation_failures: Mutex::new(usize::from(matches!(
                    sabotage,
                    HostSabotage::FailAfterPluginMutationAndCompensation
                ))),
                sabotage,
            }
        }

        fn external_state(&self) -> (bool, bool) {
            (
                *self.marketplace_installed.lock().expect("marketplace"),
                *self.plugin_installed.lock().expect("plugin"),
            )
        }

        fn seed_installed_codex_state(&self) {
            *self.marketplace_installed.lock().expect("marketplace") = true;
            *self.plugin_installed.lock().expect("plugin") = true;
        }

        fn clear_codex_state(&self) {
            *self.marketplace_installed.lock().expect("marketplace") = false;
            *self.plugin_installed.lock().expect("plugin") = false;
        }

        fn seed_marketplace_only(&self) {
            *self.marketplace_installed.lock().expect("marketplace") = true;
            *self.plugin_installed.lock().expect("plugin") = false;
        }

        fn inject_probe_drift(&self, command: &str) {
            if command == "plugin marketplace list --json" {
                let mut count = self.marketplace_probe_count.lock().expect("probe count");
                *count += 1;
                if matches!(self.sabotage, HostSabotage::DriftBeforeFirstMutation) && *count == 2 {
                    *self.marketplace_installed.lock().expect("marketplace") = true;
                }
                if matches!(self.sabotage, HostSabotage::DriftBeforeSecondMutation) && *count == 4 {
                    *self.plugin_installed.lock().expect("plugin") = true;
                }
                if matches!(self.sabotage, HostSabotage::DriftBeforeLaterCompensation)
                    && *count == 10
                {
                    *self.plugin_installed.lock().expect("plugin") = true;
                }
            }
        }

        #[allow(clippy::too_many_lines)]
        fn probe_output(&self, command: &str) -> Option<CommandOutput> {
            let claude = self.qualified_host.lock().expect("host").as_str() == "claude";
            self.inject_probe_drift(command);
            if command == "plugin marketplace list --json"
                && !claude
                && matches!(self.sabotage, HostSabotage::DanglingCodexMarketplace)
                && *self.marketplace_installed.lock().expect("marketplace")
            {
                return Some(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: false,
                    stdout: Vec::new(),
                });
            }
            // Real Codex refuses to list marketplaces when a root it registered lost its manifest.
            if command == "plugin marketplace list --json"
                && !claude
                && *self.marketplace_installed.lock().expect("marketplace")
                && *self.codex_marketplace_added.lock().expect("added")
                && !self
                    .root
                    .join(".hive/marketplaces/codex/.agents/plugins/marketplace.json")
                    .is_file()
            {
                return Some(CommandOutput {
                    stderr: b"marketplace root does not contain a supported manifest".to_vec(),
                    exit_code: Some(1),
                    success: false,
                    stdout: Vec::new(),
                });
            }
            match (command, claude) {
                ("plugin marketplace list --json", true) => {
                    let path = if *self.claude_marketplace_dangling.lock().expect("dangling") {
                        self.claude_dangling_path
                            .lock()
                            .expect("dangling path")
                            .clone()
                    } else {
                        self.root.join(".hive/marketplaces/claude")
                    };
                    let entries = if *self.marketplace_installed.lock().expect("marketplace") {
                        vec![json!({
                            "name": "aigent-hive",
                            "source": "directory",
                            "path": path,
                            "installLocation": self.root.join(".claude/plugins/marketplaces/aigent-hive")
                        })]
                    } else {
                        Vec::new()
                    };
                    Some(CommandOutput {
                        stderr: Vec::new(),
                        exit_code: None,
                        success: true,
                        stdout: serde_json::to_vec(&entries).expect("Claude marketplace JSON"),
                    })
                }
                ("plugin list --json", true) => {
                    let entries = if *self.plugin_installed.lock().expect("plugin") {
                        vec![json!({
                            "id": "aigent-hive@aigent-hive",
                            "version": if *self.claude_marketplace_dangling.lock().expect("dangling") {
                                "0.7.0"
                            } else {
                                env!("HIVE_PACKAGE_VERSION")
                            },
                            "scope": "user",
                            "enabled": *self.plugin_enabled.lock().expect("enabled"),
                            "status": "enabled"
                        })]
                    } else {
                        Vec::new()
                    };
                    Some(CommandOutput {
                        stderr: Vec::new(),
                        exit_code: None,
                        success: true,
                        stdout: serde_json::to_vec(&entries).expect("Claude plugin JSON"),
                    })
                }
                ("plugin marketplace list --json", false) => {
                    let entries = if *self.marketplace_installed.lock().expect("marketplace") {
                        vec![json!({
                            "name": "aigent-hive",
                            "root": self.root.join(".hive/marketplaces/codex"),
                            "marketplaceSource": {
                                "sourceType": "local",
                                "source": self.root.join(".hive/marketplaces/codex")
                            }
                        })]
                    } else {
                        Vec::new()
                    };
                    Some(CommandOutput {
                        stderr: Vec::new(),
                        exit_code: None,
                        success: true,
                        stdout: serde_json::to_vec(&json!({"marketplaces": entries}))
                            .expect("Codex marketplace JSON"),
                    })
                }
                ("plugin list --json --marketplace aigent-hive", false)
                    if !*self.marketplace_installed.lock().expect("marketplace") =>
                {
                    Some(CommandOutput {
                        stderr: b"marketplace `aigent-hive` is not registered".to_vec(),
                        exit_code: Some(1),
                        success: false,
                        stdout: Vec::new(),
                    })
                }
                ("plugin list --json --marketplace aigent-hive" | "plugin list --json", false) => {
                    let plugin_visible = *self.plugin_installed.lock().expect("plugin")
                        && (*self.marketplace_installed.lock().expect("marketplace")
                            || !matches!(
                                self.sabotage,
                                HostSabotage::LatentCodexPluginActivation
                                    | HostSabotage::StaleCodexHivePluginActivation
                            ));
                    let entries = if plugin_visible {
                        vec![json!({
                            "pluginId": "aigent-hive@aigent-hive",
                            "name": "aigent-hive",
                            "marketplaceName": "aigent-hive",
                            "version": if *self.plugin_stale.lock().expect("stale plugin") {
                                "0.7.0"
                            } else {
                                env!("CARGO_PKG_VERSION")
                            },
                            "installed": true,
                            "enabled": true,
                            "source": {
                                "source": "local",
                                "path": self.root.join(
                                    ".hive/marketplaces/codex/plugins/aigent-hive"
                                )
                            },
                            "marketplaceSource": {
                                "sourceType": "local",
                                "source": self.root.join(".hive/marketplaces/codex")
                            }
                        })]
                    } else {
                        Vec::new()
                    };
                    Some(CommandOutput {
                        stderr: Vec::new(),
                        exit_code: None,
                        success: true,
                        stdout: serde_json::to_vec(&json!({
                            "installed": entries,
                            "available": []
                        }))
                        .expect("Codex plugins JSON"),
                    })
                }
                _ => None,
            }
        }

        fn run_codex_plugin_add(&self) -> Result<CommandOutput, SensorError> {
            if matches!(self.sabotage, HostSabotage::FailBeforePluginMutation) {
                return Err(SensorError::Failed);
            }
            *self.plugin_installed.lock().expect("plugin") = true;
            match self.sabotage {
                HostSabotage::FailAfterPluginMutation => {
                    return Err(SensorError::Failed);
                }
                HostSabotage::DeleteInstalledSkill
                | HostSabotage::CrashAfterPluginInverse
                | HostSabotage::FailAfterPluginMutationAndCompensation => {
                    fs::remove_file(self.root.join(
                        ".hive/marketplaces/codex/plugins/aigent-hive/skills/user-setup/SKILL.md",
                    ))
                    .expect("delete installed skill");
                }
                HostSabotage::TamperGuidanceAfterActivation => {
                    fs::write(self.root.join(".codex/AGENTS.md"), b"tampered guidance\n")
                        .expect("tamper guidance");
                }
                HostSabotage::None
                | HostSabotage::LatentCodexPluginActivation
                | HostSabotage::StaleCodexHivePluginActivation
                | HostSabotage::FailBeforeMarketplaceMutation
                | HostSabotage::FailAfterMarketplaceMutation
                | HostSabotage::FailBeforePluginMutation
                | HostSabotage::DriftBeforeFirstMutation
                | HostSabotage::DriftBeforeSecondMutation
                | HostSabotage::DriftBeforeLaterCompensation
                | HostSabotage::ForeignAfterFailedForward
                | HostSabotage::ForeignAfterFailedCompensation
                | HostSabotage::DanglingCodexMarketplace
                | HostSabotage::DanglingClaudeMarketplace
                | HostSabotage::RejectClaudeMarketplaceSource => {}
            }
            Ok(CommandOutput {
                stderr: Vec::new(),
                exit_code: None,
                success: true,
                stdout: Vec::new(),
            })
        }

        fn remove_plugin(&self) -> Result<CommandOutput, SensorError> {
            let mut failures = self.compensation_failures.lock().expect("failures");
            if *failures > 0 {
                *failures -= 1;
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: false,
                    stdout: Vec::new(),
                });
            }
            let mut installed = self.plugin_installed.lock().expect("plugin");
            if !*installed {
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: false,
                    stdout: Vec::new(),
                });
            }
            *installed = false;
            *self.plugin_stale.lock().expect("stale plugin") = false;
            if matches!(
                self.sabotage,
                HostSabotage::CrashAfterPluginInverse
                    | HostSabotage::ForeignAfterFailedCompensation
            ) {
                return Err(SensorError::Failed);
            }
            Ok(successful_output())
        }
    }

    impl CommandRunner for FakeRunner {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            self.calls
                .lock()
                .expect("calls")
                .push(format!("qualify:{program}"));
            Ok(QualifiedExecutable::synthetic(program))
        }

        fn run(
            &self,
            _program: &QualifiedExecutable,
            arguments: &[&str],
            _timeout: Duration,
            _output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            self.calls.lock().expect("calls").push(arguments.join(" "));
            if arguments == ["--version"] {
                let stdout = match self
                    .calls
                    .lock()
                    .expect("calls")
                    .iter()
                    .find_map(|call| call.strip_prefix("qualify:"))
                {
                    Some("codex") => b"codex-cli 0.145.0\n".to_vec(),
                    Some("claude") => b"2.1.0 (Claude Code)\n".to_vec(),
                    Some("agy") => b"1.1.7\n".to_vec(),
                    _ => Vec::new(),
                };
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: true,
                    stdout,
                });
            }
            Ok(CommandOutput {
                stderr: Vec::new(),
                exit_code: None,
                success: true,
                stdout: Vec::new(),
            })
        }
    }

    struct AntigravityRunner {
        root: PathBuf,
        calls: Mutex<Vec<String>>,
        plugin_installed: Mutex<bool>,
        plugin_probe_count: Mutex<usize>,
        stage_drift_on_probe: Option<usize>,
        deny_install: Mutex<bool>,
        program_missing: Mutex<bool>,
        old_version: Mutex<bool>,
        /// What `plugin list` reports for the registered plugin; `plugin install` resets it to
        /// the current stage. Tests set an earlier release's registration here.
        listed: Mutex<(&'static str, Vec<&'static str>)>,
        /// `Some(enabled)` answers like Antigravity 1.5: a human `plugin list` and a
        /// `plugin list --json` array with the enabled flag, which `plugin install` keeps.
        listed_1_5_enabled: Mutex<Option<bool>>,
        /// The 1.5 array without its enabled flag.
        listed_1_5_omits_flag: Mutex<bool>,
        /// One `plugin install` leaves a stray file in its stage, so the update fails after
        /// activation and rolls back.
        stray_stage_file_on_install: Mutex<bool>,
    }

    impl AntigravityRunner {
        fn new(root: &Path) -> Self {
            Self {
                root: root
                    .canonicalize()
                    .expect("canonical fake Antigravity root"),
                calls: Mutex::new(Vec::new()),
                plugin_installed: Mutex::new(false),
                plugin_probe_count: Mutex::new(0),
                stage_drift_on_probe: None,
                deny_install: Mutex::new(false),
                program_missing: Mutex::new(false),
                old_version: Mutex::new(false),
                listed: Mutex::new(("antigravity", vec!["skills", "hooks"])),
                listed_1_5_enabled: Mutex::new(None),
                listed_1_5_omits_flag: Mutex::new(false),
                stray_stage_file_on_install: Mutex::new(false),
            }
        }

        fn with_stage_drift_on_probe(root: &Path, probe: usize) -> Self {
            Self {
                stage_drift_on_probe: Some(probe),
                ..Self::new(root)
            }
        }

        fn copy_tree(source: &Path, destination: &Path) {
            if destination.exists() {
                fs::remove_dir_all(destination).expect("remove prior Antigravity staging");
            }
            fs::create_dir_all(destination).expect("create Antigravity staging");
            for entry in fs::read_dir(source).expect("read Antigravity source") {
                let entry = entry.expect("Antigravity source entry");
                let source_path = entry.path();
                let destination_path = destination.join(entry.file_name());
                if entry.file_type().expect("Antigravity source type").is_dir() {
                    Self::copy_tree(&source_path, &destination_path);
                } else {
                    fs::copy(&source_path, &destination_path)
                        .expect("copy Antigravity source file");
                }
            }
        }
    }

    impl CommandRunner for AntigravityRunner {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            assert_eq!(program, "agy");
            self.calls
                .lock()
                .expect("calls")
                .push(format!("qualify:{program}"));
            if *self.program_missing.lock().expect("program missing") {
                return Err(SensorError::Failed);
            }
            Ok(QualifiedExecutable::synthetic(program))
        }

        #[allow(clippy::too_many_lines)]
        fn run(
            &self,
            _program: &QualifiedExecutable,
            arguments: &[&str],
            _timeout: Duration,
            _output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            let command = arguments.join(" ");
            self.calls.lock().expect("calls").push(command.clone());
            if arguments == ["--version"] {
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: true,
                    stdout: if *self.old_version.lock().expect("old version") {
                        b"1.0.0\n".to_vec()
                    } else {
                        b"1.1.7\n".to_vec()
                    },
                });
            }
            if arguments == ["plugin", "list", "--json"] {
                let enabled = self
                    .listed_1_5_enabled
                    .lock()
                    .expect("1.5 list")
                    .expect("--json only after the 1.5 human list");
                let installed = *self.plugin_installed.lock().expect("plugin");
                let (source, components) = self.listed.lock().expect("listed").clone();
                let mut entry = json!({
                    "name": "aigent-hive",
                    "enabled": enabled,
                    "version": "0.17.0",
                    "source": source,
                    "path": "/fixture/plugins/aigent-hive",
                });
                if *self.listed_1_5_omits_flag.lock().expect("omits flag") {
                    entry.as_object_mut().expect("entry").remove("enabled");
                }
                for component in components {
                    entry[component] = json!(["fixture"]);
                }
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: true,
                    stdout: serde_json::to_vec(&if installed { json!([entry]) } else { json!([]) })
                        .expect("Antigravity 1.5 list JSON"),
                });
            }
            if arguments == ["plugin", "list"]
                && self.listed_1_5_enabled.lock().expect("1.5").is_some()
            {
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: true,
                    stdout: b"Installed plugins:\n- aigent-hive\n".to_vec(),
                });
            }
            if arguments == ["plugin", "list"] {
                let mut probe_count = self.plugin_probe_count.lock().expect("probe count");
                *probe_count += 1;
                if self.stage_drift_on_probe == Some(*probe_count) {
                    let foreign = self
                        .root
                        .join(ANTIGRAVITY_STAGE_RELATIVE)
                        .join("foreign-race.txt");
                    fs::create_dir_all(foreign.parent().expect("foreign stage parent"))
                        .expect("foreign stage parent");
                    fs::write(foreign, b"foreign racing stage bytes\n")
                        .expect("foreign racing stage");
                }
                let installed = *self.plugin_installed.lock().expect("plugin");
                let (source, components) = self.listed.lock().expect("listed").clone();
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: true,
                    stdout: if installed {
                        serde_json::to_vec(&json!({
                            "imports": [{
                                "name": "aigent-hive",
                                "source": source,
                                "importedAt": "2026-07-26T00:00:00Z",
                                "components": components
                            }]
                        }))
                        .expect("Antigravity import JSON")
                    } else {
                        b"No imported plugins.\n".to_vec()
                    },
                });
            }
            if arguments.len() == 3 && arguments[0] == "plugin" && arguments[1] == "validate" {
                return Ok(successful_output());
            }
            if arguments.len() == 3 && arguments[0] == "plugin" && arguments[1] == "install" {
                if *self.deny_install.lock().expect("deny install") {
                    return Ok(CommandOutput {
                        stderr: b"Access is denied. (os error 5)\n".to_vec(),
                        exit_code: Some(1),
                        success: false,
                        stdout: Vec::new(),
                    });
                }
                let stage = self.root.join(ANTIGRAVITY_STAGE_RELATIVE);
                Self::copy_tree(Path::new(arguments[2]), &stage);
                let mut stray = self.stray_stage_file_on_install.lock().expect("stray");
                if std::mem::take(&mut *stray) {
                    fs::write(stage.join("stray.txt"), b"stray\n").expect("stray stage file");
                }
                *self.plugin_installed.lock().expect("plugin") = true;
                // Like Antigravity, the registration lists hooks only when the source has them.
                let components = if Path::new(arguments[2]).join("hooks.json").is_file() {
                    vec!["skills", "hooks"]
                } else {
                    vec!["skills"]
                };
                *self.listed.lock().expect("listed") = ("antigravity", components);
                return Ok(successful_output());
            }
            if arguments == ["plugin", "uninstall", "aigent-hive"] {
                let stage = self.root.join(ANTIGRAVITY_STAGE_RELATIVE);
                if stage.exists() {
                    fs::remove_dir_all(stage).expect("remove Antigravity staging");
                }
                *self.plugin_installed.lock().expect("plugin") = false;
                return Ok(successful_output());
            }
            panic!("unexpected Antigravity command: {command}")
        }
    }

    impl CommandRunner for StatefulHostRunner {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            *self.qualified_host.lock().expect("host") = program.to_owned();
            Ok(QualifiedExecutable::synthetic(program))
        }

        #[allow(clippy::too_many_lines)]
        fn run(
            &self,
            _program: &QualifiedExecutable,
            arguments: &[&str],
            _timeout: Duration,
            _output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            let command = arguments.join(" ");
            self.calls.lock().expect("calls").push(command.clone());
            if command == "--version" {
                let stdout = match self.qualified_host.lock().expect("host").as_str() {
                    "codex" => b"codex-cli 0.145.0\n".to_vec(),
                    "claude" => b"2.1.0 (Claude Code)\n".to_vec(),
                    "agy" => b"1.1.7\n".to_vec(),
                    _ => Vec::new(),
                };
                return Ok(CommandOutput {
                    stderr: Vec::new(),
                    exit_code: None,
                    success: true,
                    stdout,
                });
            }
            if let Some(output) = self.probe_output(&command) {
                return Ok(output);
            }
            match command.as_str() {
                command if command.starts_with("plugin marketplace add ") => {
                    if matches!(self.sabotage, HostSabotage::RejectClaudeMarketplaceSource) {
                        return Ok(CommandOutput {
                            success: false, exit_code: Some(1), stdout: Vec::new(),
                            stderr: b"Invalid marketplace source format. Try: owner/repo, https://..., or ./path\nsecret=not-for-display".to_vec(),
                        });
                    }
                    self.assert_claude_marketplace_source(arguments);
                    if matches!(self.sabotage, HostSabotage::ForeignAfterFailedForward) {
                        *self.marketplace_installed.lock().expect("marketplace") = true;
                        return Err(SensorError::Failed);
                    }
                    if matches!(self.sabotage, HostSabotage::FailBeforeMarketplaceMutation) {
                        return Err(SensorError::Failed);
                    }
                    *self.marketplace_installed.lock().expect("marketplace") = true;
                    *self.codex_marketplace_added.lock().expect("added") =
                        self.qualified_host.lock().expect("host").as_str() == "codex";
                    if matches!(self.sabotage, HostSabotage::FailAfterMarketplaceMutation) {
                        return Err(SensorError::Failed);
                    }
                }
                "plugin marketplace update aigent-hive" => {
                    if matches!(self.sabotage, HostSabotage::FailBeforeMarketplaceMutation) {
                        return Err(SensorError::Failed);
                    }
                    if matches!(self.sabotage, HostSabotage::FailAfterMarketplaceMutation) {
                        return Err(SensorError::Failed);
                    }
                }
                "plugin install aigent-hive@aigent-hive --scope user" => {
                    if matches!(self.sabotage, HostSabotage::FailBeforePluginMutation) {
                        return Err(SensorError::Failed);
                    }
                    *self.plugin_installed.lock().expect("plugin") = true;
                    if matches!(
                        self.sabotage,
                        HostSabotage::FailAfterPluginMutation
                            | HostSabotage::CrashAfterPluginInverse
                    ) {
                        return Err(SensorError::Failed);
                    }
                }
                "plugin update aigent-hive@aigent-hive --scope user" => {
                    if matches!(self.sabotage, HostSabotage::FailBeforePluginMutation) {
                        return Err(SensorError::Failed);
                    }
                    if matches!(self.sabotage, HostSabotage::FailAfterPluginMutation) {
                        return Err(SensorError::Failed);
                    }
                }
                "plugin add aigent-hive@aigent-hive --json" => {
                    return self.run_codex_plugin_add();
                }
                "plugin remove aigent-hive@aigent-hive --json"
                | "plugin uninstall aigent-hive@aigent-hive --scope user" => {
                    return self.remove_plugin();
                }
                "plugin marketplace remove aigent-hive --scope user"
                    if *self.claude_marketplace_dangling.lock().expect("dangling") => {}
                "plugin marketplace remove aigent-hive --json"
                | "plugin marketplace remove aigent-hive"
                | "plugin marketplace remove aigent-hive --scope user" => {
                    let mut installed = self.marketplace_installed.lock().expect("marketplace");
                    if !*installed {
                        return Ok(CommandOutput {
                            stderr: Vec::new(),
                            exit_code: None,
                            success: false,
                            stdout: Vec::new(),
                        });
                    }
                    *installed = false;
                    *self.claude_marketplace_dangling.lock().expect("dangling") = false;
                }
                "plugin disable aigent-hive@aigent-hive --scope user" => {
                    *self.plugin_enabled.lock().expect("enabled") = false;
                }
                _ => {}
            }
            Ok(successful_output())
        }
    }

    fn successful_output() -> CommandOutput {
        CommandOutput {
            stderr: Vec::new(),
            exit_code: None,
            success: true,
            stdout: Vec::new(),
        }
    }

    fn args(root: &Path, host: UserHost, mode: UserMode) -> UserArguments {
        let user_root = root.canonicalize().expect("canonical user root");
        UserArguments {
            host,
            mode,
            root_cap: open_user_root(&user_root).expect("pinned user root"),
            user_root,
            setup_override: None,
        }
    }

    fn uninstall_args(root: &Path) -> UserUninstallArguments {
        let user_root = root.canonicalize().expect("canonical user root");
        UserUninstallArguments {
            root_cap: open_user_root(&user_root).expect("pinned user root"),
            user_root,
        }
    }

    #[test]
    fn uninstall_refuses_to_orphan_an_enabled_usage_monitor() {
        let temporary = tempdir().expect("tempdir");
        let config = temporary
            .path()
            .join(".hive/runtime/usage-monitor/config.json");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, br#"{"enabled":true}"#).unwrap();
        let runner = FakeRunner::new();
        let error = execute_uninstall(&uninstall_args(temporary.path()), &runner)
            .err()
            .expect("enabled monitor must block uninstall");
        assert!(error.message().contains("disable the usage monitor"));
        assert!(runner.calls.lock().unwrap().is_empty());
        assert!(config.exists());
    }

    /// OV170-045: the preserving reinstall shares this removal and must keep the user's
    /// consented host settings and their ledger; only `hive uninstall` reverts them.
    #[test]
    fn preserving_removal_keeps_host_settings_and_their_ledger() {
        let temporary = tempdir().expect("tempdir");
        let settings =
            crate::user_setup::host_settings_ledger::seed_both_owners_for_test(temporary.path());
        let ledger = temporary
            .path()
            .join(crate::user_setup::host_settings_ledger::LEDGER_PATH);
        let saved_ledger = fs::read(&ledger).unwrap();
        let runner = FakeRunner::new();
        let removed =
            execute_uninstall(&uninstall_args(temporary.path()), &runner).expect("removal");
        assert!(removed.data.unwrap().get("host_settings").is_none());
        assert_eq!(
            fs::read_to_string(temporary.path().join(".claude/settings.json")).unwrap(),
            settings
        );
        assert_eq!(fs::read(&ledger).unwrap(), saved_ledger);
    }

    #[test]
    fn cli_parse_uses_the_physical_user_root_after_no_follow_validation() {
        let temporary = tempdir().expect("tempdir");
        let requested = temporary.path().to_path_buf();
        let expected = requested.canonicalize().expect("canonical user root");
        let arguments = vec![
            "--scope".to_owned(),
            "user".to_owned(),
            "--host".to_owned(),
            "codex".to_owned(),
            "--user-root".to_owned(),
            requested.display().to_string(),
            "--dry-run".to_owned(),
            "--output".to_owned(),
            "json".to_owned(),
        ];

        let parsed = parse(&arguments).expect("parse user installation arguments");

        assert_eq!(parsed.user_root, expected);
    }

    fn parse_host_selection(
        root: &Path,
        selection: &[&str],
    ) -> Result<UserCommandArguments, InstallError> {
        let mut arguments = vec!["--scope".to_owned(), "user".to_owned()];
        arguments.extend(selection.iter().map(ToString::to_string));
        arguments.extend([
            "--user-root".to_owned(),
            root.display().to_string(),
            "--dry-run".to_owned(),
            "--output".to_owned(),
            "json".to_owned(),
        ]);
        parse(&arguments)
    }

    #[test]
    fn cli_parse_accepts_csv_and_repeated_multi_host_forms_in_request_order() {
        let temporary = tempdir().expect("tempdir");
        let csv = parse_host_selection(temporary.path(), &["--hosts", "codex,claude"])
            .expect("CSV hosts");
        let spaced_csv = parse_host_selection(temporary.path(), &["--hosts", "codex, claude"])
            .expect("CSV hosts with whitespace");
        let repeated =
            parse_host_selection(temporary.path(), &["--host", "codex", "--host", "claude"])
                .expect("repeated hosts");

        assert_eq!(csv.hosts, vec![UserHost::Codex, UserHost::Claude]);
        assert_eq!(spaced_csv.hosts, csv.hosts);
        assert_eq!(repeated.hosts, csv.hosts);
    }

    #[test]
    fn cli_parse_allows_mixed_multi_host_forms_and_rejects_duplicate_hosts() {
        let temporary = tempdir().expect("tempdir");
        let mixed = parse_host_selection(
            temporary.path(),
            &["--hosts", "codex,claude", "--host", "antigravity"],
        )
        .expect("mixed hosts");
        assert_eq!(
            mixed.hosts,
            vec![UserHost::Codex, UserHost::Claude, UserHost::Antigravity]
        );

        let duplicate = parse_host_selection(
            temporary.path(),
            &["--hosts", "codex,claude", "--host", "codex"],
        )
        .expect_err("duplicate host");
        assert_eq!(duplicate.message(), "duplicate host selection: codex");
    }

    #[test]
    fn cli_parse_rejects_empty_unknown_and_repeated_hosts_options() {
        let temporary = tempdir().expect("tempdir");
        for (selection, expected) in [
            (
                vec!["--hosts", "codex,,claude"],
                "--hosts must contain a comma-separated list without empty entries",
            ),
            (
                vec!["--hosts", "codex,other"],
                "--hosts values must be codex, claude, or antigravity",
            ),
            (
                vec!["--hosts", "codex", "--hosts", "claude"],
                "duplicate option: --hosts",
            ),
        ] {
            let error = parse_host_selection(temporary.path(), &selection)
                .expect_err("invalid host selection");
            assert_eq!(error.message(), expected);
        }
    }

    #[test]
    fn multi_host_dry_run_aggregates_results_in_request_order() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let command = UserCommandArguments {
            hosts: vec![UserHost::Codex, UserHost::Claude],
            mode: UserMode::DryRun,
            user_root: temporary.path().canonicalize().expect("canonical root"),
        };
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);

        let result = execute_command(UserOperation::Install, &command, &runner);

        assert_eq!(result.status, "success");
        assert_eq!(result.code, "hive.user-install-multi-host-dry-run-complete");
        assert_eq!(
            result.data.expect("aggregate data")["hosts"],
            json!(["codex", "claude"])
        );
        assert!(!temporary.path().join(".hive/install/codex.json").exists());
        assert!(!temporary.path().join(".hive/install/claude.json").exists());
    }

    #[test]
    fn multi_host_apply_preflights_every_host_before_mutation() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let command = UserCommandArguments {
            hosts: vec![UserHost::Codex, UserHost::Claude],
            mode: UserMode::Apply,
            user_root: temporary.path().canonicalize().expect("canonical root"),
        };
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);

        let result = execute_command(UserOperation::Install, &command, &runner);

        assert_eq!(result.status, "conflict");
        assert!(result
            .message
            .contains("multi-host preflight failed for claude before mutation"));
        let data = result.data.expect("failure data");
        assert_eq!(data["preflight"], json!(true));
        assert_eq!(data["completed_hosts"], json!([]));
        assert!(!temporary.path().join(".hive/install/codex.json").exists());
    }

    #[test]
    fn multi_host_apply_activates_every_selected_host_after_preflight() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let command = UserCommandArguments {
            hosts: vec![UserHost::Codex, UserHost::Claude],
            mode: UserMode::Apply,
            user_root: temporary.path().canonicalize().expect("canonical root"),
        };
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);

        let result = execute_command(UserOperation::Install, &command, &runner);

        assert_eq!(result.status, "success", "{}", result.message);
        assert_eq!(result.code, "hive.user-install-multi-host-complete");
        assert!(temporary.path().join(".hive/install/codex.json").is_file());
        assert!(temporary.path().join(".hive/install/claude.json").is_file());
        assert_eq!(
            result.data.expect("aggregate data")["preflight_completed"],
            json!(true)
        );
    }

    #[test]
    fn only_an_older_updater_gets_success_while_a_host_refresh_is_pending() {
        // OV170-117: an older updater runs `--validate` after the update skipped a host whose
        // program was gone; Hive set its older plugin copy aside, so a check would fail.
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let user_root = temporary.path().canonicalize().expect("canonical root");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = UserCommandArguments {
            hosts: vec![UserHost::Codex, UserHost::Claude],
            mode: UserMode::Apply,
            user_root: user_root.clone(),
        };
        let installed = execute_command(UserOperation::Install, &install, &runner);
        assert_eq!(installed.status, "success", "{}", installed.message);
        pending_host::park(
            &user_root,
            crate::user_setup::SelectedHost::Claude,
            "claude executable is unavailable",
            "reinstall claude",
        )
        .expect("pending marker");
        let plugin = temporary
            .path()
            .join(".hive/marketplaces/claude/plugins/aigent-hive");
        fs::rename(&plugin, temporary.path().join("set-aside")).expect("set the copy aside");

        for hosts in [
            vec![UserHost::Claude],
            vec![UserHost::Codex, UserHost::Claude],
        ] {
            let validate = UserCommandArguments {
                hosts,
                mode: UserMode::Validate,
                user_root: user_root.clone(),
            };
            let shown = execute_command(UserOperation::Install, &validate, &runner);
            assert_eq!(shown.action, "ValidateHiveUser");
            assert_eq!(
                (shown.status, shown.exit_code),
                ("verification-failed", 5),
                "OV170-330: a host that was not checked is no success"
            );
            assert!(verdict::is_unverified(&shown), "{}", shown.code);
            let data = shown.data.expect("data");
            assert_eq!(data["host_states"]["claude"], "unverified");
            assert_eq!(data["unverified_hosts"], json!(["claude"]));

            let result = validate_for_older_updater(UserOperation::Update, &validate, &runner);
            assert_eq!(result.action, "ValidateHiveUser");
            assert_eq!(result.status, "success", "{}", result.message);
            let data = result.data.expect("data");
            assert_eq!(data["unverified_hosts"], json!(["claude"]));
            assert!(data["hosts"]
                .as_array()
                .is_some_and(|hosts| hosts.contains(&json!("claude"))));
        }

        let codex_broken = temporary.path().join(".hive/install/codex.json");
        fs::remove_file(&codex_broken).expect("break codex");
        let both = UserCommandArguments {
            hosts: vec![UserHost::Codex, UserHost::Claude],
            mode: UserMode::Validate,
            user_root,
        };
        let checked = execute_command(UserOperation::Update, &both, &runner);
        assert!(!verdict::is_unverified(&checked), "{}", checked.code);
        let states = &checked.data.expect("data")["host_states"];
        assert_eq!(
            states,
            &json!({"codex": "invalid", "claude": "unverified"}),
            "the other hosts are still checked"
        );
        assert_ne!(
            validate_for_older_updater(UserOperation::Update, &both, &runner).status,
            "success"
        );
    }

    /// A runner whose `program` cannot be found; every other call goes to `inner`.
    struct WithoutProgram<'a, R> {
        inner: &'a R,
        program: &'static str,
    }

    impl<R: CommandRunner> CommandRunner for WithoutProgram<'_, R> {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            if program == self.program {
                return Err(SensorError::Failed);
            }
            self.inner.qualify(program)
        }

        fn run(
            &self,
            program: &QualifiedExecutable,
            arguments: &[&str],
            timeout: Duration,
            output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            self.inner.run(program, arguments, timeout, output_limit)
        }
    }

    #[test]
    fn plain_user_apply_finishes_without_a_removed_host_and_records_it_pending() {
        // OV170-089: after its binary update a 0.11.0 updater on Linux or macOS runs
        // `update --scope user`, and a 0.10.1 updater runs `install --scope user`. A host app
        // the user removed must fail neither.
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let user_root = temporary.path().canonicalize().expect("canonical root");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let both = vec![UserHost::Codex, UserHost::Claude];
        let install = UserCommandArguments {
            hosts: both.clone(),
            mode: UserMode::Apply,
            user_root: user_root.clone(),
        };
        let installed = execute_command(UserOperation::Install, &install, &runner);
        assert_eq!(installed.status, "success", "{}", installed.message);
        let claude_record = fs::read(temporary.path().join(".hive/install/claude.json"))
            .expect("claude ownership record");
        let gone = WithoutProgram {
            inner: &runner,
            program: "claude",
        };

        for (operation, action, hosts) in [
            (UserOperation::Update, "UpdateHiveUser", both.clone()),
            (
                UserOperation::Update,
                "UpdateHiveUser",
                vec![UserHost::Claude],
            ),
            (UserOperation::Install, "InstallHiveUser", both.clone()),
            (
                UserOperation::Install,
                "InstallHiveUser",
                vec![UserHost::Claude],
            ),
        ] {
            let update = UserCommandArguments {
                hosts: hosts.clone(),
                mode: UserMode::Apply,
                user_root: user_root.clone(),
            };
            let result = execute_command(operation, &update, &gone);
            assert_eq!(result.action, action);
            assert_eq!(result.status, "success", "{}", result.message);
            assert_eq!(result.exit_code, 0);
            let data = result.data.expect("data");
            assert_eq!(data["unverified_hosts"], json!(["claude"]));
            assert_eq!(
                data["pending_host_refresh"]["claude"]["marker"],
                json!(".hive/install/pending-host-refresh.json")
            );
            assert_eq!(
                data["hosts"],
                json!(hosts.iter().map(|host| host.as_str()).collect::<Vec<_>>())
            );
            assert!(result
                .next_action
                .as_deref()
                .is_some_and(|next| next.contains("reinstall claude")));
            assert_eq!(
                pending_host::pending(&user_root)
                    .into_iter()
                    .map(|(host, _)| host)
                    .collect::<Vec<_>>(),
                vec![crate::user_setup::SelectedHost::Claude]
            );
            assert_eq!(
                fs::read(temporary.path().join(".hive/install/claude.json"))
                    .expect("claude ownership record kept"),
                claude_record,
                "nothing of the removed host changes"
            );
            // The older updater's `--validate` then reports the host pending, not failed.
            let validate = UserCommandArguments {
                hosts,
                mode: UserMode::Validate,
                user_root: user_root.clone(),
            };
            let checked = validate_for_older_updater(operation, &validate, &gone);
            assert_eq!(checked.action, "ValidateHiveUser");
            assert_eq!(checked.status, "success", "{}", checked.message);
            let checked = execute_command(operation, &validate, &gone);
            assert_eq!(checked.exit_code, 5);
            assert_eq!(
                checked.data.expect("data")["unverified_causes"],
                json!({"claude": "host-program-missing"})
            );
        }
    }

    #[test]
    fn plain_user_apply_still_fails_for_a_never_installed_host_without_a_program() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let user_root = temporary.path().canonicalize().expect("canonical root");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let gone = WithoutProgram {
            inner: &runner,
            program: "claude",
        };
        let update = UserCommandArguments {
            hosts: vec![UserHost::Claude],
            mode: UserMode::Apply,
            user_root: user_root.clone(),
        };
        for operation in [UserOperation::Update, UserOperation::Install] {
            let result = execute_command(operation, &update, &gone);
            assert_ne!(result.status, "success");
            assert!(
                is_missing_host_executable(&result.message),
                "{}",
                result.message
            );
            assert_eq!(pending_host::pending(&user_root), Vec::new());
        }
    }

    #[test]
    fn multi_host_failure_reports_completed_and_failed_hosts() {
        let result = multi_host_failure(
            UserOperation::Install,
            UserMode::Apply,
            &InstallError::Verification("simulated second-host failure".to_owned()),
            &["codex", "claude"],
            &["codex"],
            UserHost::Claude,
            false,
            vec![".hive/install/codex.json".to_owned()],
            Vec::new(),
        );

        assert_eq!(result.status, "verification-failed");
        assert!(result.message.contains("after completed hosts [codex]"));
        assert_eq!(
            result.changed_paths,
            vec![".hive/install/codex.json".to_owned()]
        );
        let data = result.data.expect("failure data");
        assert_eq!(data["completed_hosts"], json!(["codex"]));
        assert_eq!(data["failed_host"], json!("claude"));
        assert_eq!(data["preflight"], json!(false));
    }

    #[test]
    fn uninstall_refuses_removed_destructive_flags() {
        for flag in ["--full", "-f"] {
            assert!(matches!(
                parse_uninstall(&[flag.to_owned()]),
                Err(InstallError::Input(_))
            ));
        }
    }

    fn seed_test19_retired_empty_agent_dirs(root: &Path) -> Vec<PathBuf> {
        let projection_manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(root.join(".hive/install/codex.json")).expect("user projection manifest"),
        )
        .expect("user projection manifest JSON");
        let projected_plugin_agents = projection_manifest["entries"]
            .as_array()
            .expect("projection entries")
            .iter()
            .filter_map(|entry| entry["path"].as_str())
            .filter(|path| path.ends_with("/agents/openai.yaml"))
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        assert!(
            !projected_plugin_agents.is_empty(),
            "the all-Skill installation must project plugin agent metadata"
        );
        let projected_plugin_agent_count = projected_plugin_agents.len();
        let generic_projection_present = root.join(".agents/skills/user-setup/SKILL.md").is_file();
        let mut retired_empty_agents = projected_plugin_agents
            .iter()
            .filter(|_| generic_projection_present)
            .filter_map(|relative| {
                relative
                    .components()
                    .skip_while(|component| component.as_os_str() != "skills")
                    .nth(1)
                    .map(|name| {
                        PathBuf::from(".agents/skills")
                            .join(name)
                            .join("agents/openai.yaml")
                    })
            })
            .collect::<Vec<_>>();
        retired_empty_agents.extend(projected_plugin_agents);
        assert_eq!(
            retired_empty_agents.len(),
            projected_plugin_agent_count * if generic_projection_present { 2 } else { 1 },
            "each projected agent metadata file must have both retired empty-directory shapes"
        );
        for relative in &retired_empty_agents {
            if relative.starts_with(".agents/skills/") {
                fs::create_dir_all(
                    root.join(relative)
                        .parent()
                        .expect("generic projected agent parent"),
                )
                .expect("generic projected agent parent");
            }
            if root.join(relative).is_file() {
                fs::remove_file(root.join(relative)).expect("remove projected agent file");
            }
            let empty_leaf = root
                .join(relative)
                .parent()
                .expect("projected agent parent")
                .to_path_buf();
            assert!(empty_leaf.is_dir());
            assert_eq!(
                fs::read_dir(&empty_leaf)
                    .expect("empty projected agent directory")
                    .count(),
                0
            );
        }
        retired_empty_agents
    }

    fn assert_retired_empty_agent_dirs_removed(root: &Path, paths: &[PathBuf]) {
        for relative in paths {
            assert!(
                !root
                    .join(relative)
                    .parent()
                    .expect("retired projected agent parent")
                    .exists(),
                "retired empty agent directory must converge away: {}",
                relative.display()
            );
        }
    }

    #[test]
    fn uninstall_preserves_saved_setup_and_knowledge_then_reinstalls_without_setup_questions() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let setup = temporary.path().join(".hive/config/user-setup.yml");
        let all_skills_setup = fs::read_to_string(&setup)
            .expect("operational setup")
            .replace(
                "skills:\n  mode: individual\n  selected:\n    - setup-hive\n    - hive-update\n",
                "skills:\n  mode: all\n",
            );
        fs::write(&setup, all_skills_setup).expect("all-Skill operational setup");
        let saved_setup = fs::read(&setup).expect("saved setup");
        let feature_answers = temporary
            .path()
            .join(".hive/config/user-feature-answers.yml");
        let saved_feature_answers = b"schema_version: 1\nvector_search: \"no\"\nintroduced_in: \"0.10.0\"\nanswered_at_unix: 1\n";
        fs::write(&feature_answers, saved_feature_answers).expect("feature answers");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install");
        let knowledge = temporary.path().join(".hive/knowledge/Wiki/user-note.md");
        fs::write(
            &knowledge,
            b"---\nschema_version: 1\nid: user-note\nkind: concept\nsummary: user note\ntags: [test]\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: 2026-08-10T00:00:00Z\nupdated_at: 2026-08-10T00:00:00Z\n---\n\nUser knowledge\n",
        )
        .expect("knowledge note");

        let retired_empty_agents = seed_test19_retired_empty_agent_dirs(temporary.path());

        let removed = execute_uninstall(&uninstall_args(temporary.path()), &runner)
            .expect("preserving uninstall");

        assert_eq!(removed.code, "hive.user-uninstall-complete");
        assert_eq!(fs::read(&setup).expect("saved setup retained"), saved_setup);
        assert_eq!(
            fs::read(&feature_answers).expect("saved feature answers retained"),
            saved_feature_answers
        );
        assert!(knowledge.is_file());
        assert!(!temporary.path().join(".hive/install/codex.json").exists());
        assert!(!temporary.path().join(".hive/marketplaces/codex").exists());
        assert!(!temporary.path().join(".codex/AGENTS.md").exists());
        assert!(!temporary.path().join(".agents/skills").exists());
        assert!(!temporary.path().join(".hive/install-transactions").exists());
        assert_retired_empty_agent_dirs_removed(temporary.path(), &retired_empty_agents);
        assert_eq!(runner.external_state(), (false, false));

        execute(UserOperation::Install, &install, &runner).expect("saved preference reinstall");
        assert_eq!(
            fs::read(&setup).expect("saved setup unchanged"),
            saved_setup
        );
        assert_eq!(
            fs::read(&feature_answers).expect("saved feature answers unchanged"),
            saved_feature_answers
        );
        assert!(temporary.path().join(".hive/install/codex.json").is_file());
        assert!(temporary
            .path()
            .join(".hive/install/user-projection.json")
            .is_file());
        assert_eq!(runner.external_state(), (true, true));
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn authenticated_release_mismatch_automatically_preserves_and_reinstalls_user_scope() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let setup = temporary.path().join(".hive/config/user-setup.yml");
        let saved_setup = fs::read(&setup).expect("saved setup");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("initial install");
        let knowledge = temporary.path().join(".hive/knowledge/Wiki/user-note.md");
        let knowledge_bytes = b"---\nschema_version: 1\nid: user-note\nkind: concept\nsummary: user note\ntags: [test]\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: 2026-08-10T00:00:00Z\nupdated_at: 2026-08-10T00:00:00Z\n---\n\nUser knowledge\n";
        fs::write(&knowledge, knowledge_bytes).expect("knowledge note");

        let manifest_path = temporary.path().join(".hive/install/codex.json");
        let mut manifest: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("ownership manifest"))
                .expect("ownership manifest JSON");
        // Below the 0.9.0 floor of the location rule (OV170-024), so no branch authenticates it.
        manifest.product_version = "0.8.9".to_owned();
        manifest.plan_digest = inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        fs::write(&manifest_path, json_line(&manifest).expect("manifest JSON"))
            .expect("replace ownership manifest");

        let runtime = temporary.path().join(".hive/runtime/keep-runtime.json");
        fs::create_dir_all(runtime.parent().unwrap()).unwrap();
        fs::write(&runtime, b"user execution history").unwrap();
        for mode in [UserMode::DryRun, UserMode::Apply] {
            assert!(execute(
                UserOperation::Update,
                &args(temporary.path(), UserHost::Codex, mode),
                &runner
            )
            .is_err());
            assert_eq!(fs::read(&runtime).unwrap(), b"user execution history");
            assert_eq!(fs::read(&setup).unwrap(), saved_setup);
        }

        let dry_run = args(temporary.path(), UserHost::Codex, UserMode::DryRun);
        let preview = execute(UserOperation::Install, &dry_run, &runner)
            .expect("preserving reinstall preview");
        assert_eq!(
            preview.code,
            "hive.user-install-dry-run-preserving-reinstall-planned"
        );
        assert!(knowledge.is_file());
        assert_eq!(fs::read(&setup).expect("saved setup retained"), saved_setup);

        // OV160-016: user data outside the regenerable allowlist survives, and a backup is
        // written before anything is removed.
        let projects = temporary.path().join(".hive/config/projects.yml");
        let projects_bytes = b"schema_version: 1\nprojects: []\n# sentinel\n";
        fs::write(&projects, projects_bytes).unwrap();
        let mut sentinels = Vec::new();
        for relative in [
            ".hive/backups/manual/keep.txt",
            ".hive/claims/keep.json",
            ".hive/runtime/usage-readings/keep.json",
        ] {
            let path = temporary.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, relative.as_bytes()).unwrap();
            sentinels.push(path);
        }
        let backups = temporary.path().join("hive-backups");
        let set_aside = temporary.path().join("hive-backups-set-aside");
        if backups.exists() {
            fs::rename(&backups, &set_aside).unwrap();
        }
        fs::write(&backups, b"not a folder").unwrap();
        let manifest_before = fs::read(&manifest_path).unwrap();
        assert!(execute(UserOperation::Install, &install, &runner).is_err());
        assert_eq!(fs::read(&manifest_path).unwrap(), manifest_before);
        assert_eq!(fs::read(&projects).unwrap(), projects_bytes);
        fs::remove_file(&backups).unwrap();
        if set_aside.exists() {
            fs::rename(&set_aside, &backups).unwrap();
        }
        // OV170-392: the reinstall deletes the plugin folders, and the backup leaves them out.
        let added = temporary
            .path()
            .join(".hive/marketplaces/codex/mine/notes.txt");
        fs::create_dir_all(added.parent().unwrap()).unwrap();
        fs::write(&added, b"file of the user").unwrap();
        let repaired = execute(UserOperation::Install, &install, &runner)
            .expect("automatic preserving reinstall");
        assert_eq!(
            repaired.code,
            "hive.user-install-complete-after-preserving-reinstall"
        );
        let moved = &repaired.data.as_ref().unwrap()["plugin_folder_recovery"][0]["added"];
        let place = moved["moved"][0]["moved_to"].as_str().expect("moved item");
        assert_eq!(
            fs::read(temporary.path().join(place).join("notes.txt")).unwrap(),
            b"file of the user"
        );
        assert!(repaired.message.contains(".hive/marketplaces/codex/mine"));
        assert_eq!(fs::read(&projects).unwrap(), projects_bytes);
        assert_eq!(fs::read(&runtime).unwrap(), b"user execution history");
        for path in &sentinels {
            assert!(path.is_file(), "{} must survive", path.display());
        }
        let backup = repaired.data.as_ref().unwrap()["preinstall_backup"]
            .as_str()
            .expect("backup location reported")
            .to_owned();
        assert!(backup.starts_with("hive-backups/"), "{backup}");
        // OV170-405: the notice counts a path with a final slash as a folder, not as a file.
        assert!(repaired.changed_paths.contains(&format!("{backup}/")));
        for path in &repaired.changed_paths {
            assert_eq!(
                path.ends_with('/'),
                temporary.path().join(path).is_dir(),
                "{path}"
            );
        }
        assert_eq!(
            fs::read(
                temporary
                    .path()
                    .join(&backup)
                    .join("files/.hive/config/projects.yml")
            )
            .unwrap(),
            projects_bytes
        );
        assert_eq!(fs::read(&setup).expect("saved setup retained"), saved_setup);
        assert_eq!(
            fs::read(&knowledge).expect("knowledge retained"),
            knowledge_bytes
        );
        assert!(temporary.path().join(".hive/install/codex.json").is_file());
        assert!(temporary
            .path()
            .join(".hive/install/user-projection.json")
            .is_file());
        assert_eq!(runner.external_state(), (true, true));

        let validate = args(temporary.path(), UserHost::Codex, UserMode::Validate);
        execute(UserOperation::Install, &validate, &runner).expect("reinstalled user scope valid");
    }

    fn write_operational_setup(root: &Path, selected_hosts: &[&str]) {
        let path = root.join(".hive/config/user-setup.yml");
        fs::create_dir_all(path.parent().expect("setup parent")).expect("setup parent");
        let hosts = selected_hosts
            .iter()
            .map(|host| format!("  - {host}"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(
            path,
            format!(
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\nprofile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n{hosts}\nskills:\n  mode: individual\n  selected:\n    - setup-hive\n    - hive-update\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n"
            ),
        )
        .expect("user setup");
    }

    #[test]
    fn host_deactivation_preserves_user_bytes_sources_and_supports_reselection() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let root = tempdir().unwrap();
            write_operational_setup(root.path(), &["codex", "claude"]);
            let runner = StatefulHostRunner::new(root.path(), HostSabotage::None);
            let install = args(root.path(), host, UserMode::Apply);
            let guidance = guidance_path(host, &install.root_cap).unwrap();
            fs::create_dir_all(root.path().join(&guidance).parent().unwrap()).unwrap();
            fs::write(root.path().join(&guidance), b"User preface.\n").unwrap();
            execute(UserOperation::Install, &install, &runner).unwrap();
            let config = fs::read(root.path().join(".hive/config/user-setup.yml")).unwrap();
            let manifest_path = root
                .path()
                .join(format!(".hive/install/{}.json", host.as_str()));
            let manifest_bytes = fs::read(&manifest_path).unwrap();
            let manifest: UserOwnershipManifest = serde_json::from_slice(&manifest_bytes).unwrap();
            let source = manifest
                .entries
                .iter()
                .filter(|entry| is_managed_ownership(&entry.ownership))
                .map(|entry| {
                    (
                        entry.path.clone(),
                        fs::read(root.path().join(&entry.path)).unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            let selected = if host == UserHost::Codex {
                crate::user_setup::SelectedHost::Codex
            } else {
                crate::user_setup::SelectedHost::Claude
            };
            let plans = deactivation::preview_using(root.path(), &[selected], &runner).unwrap();
            assert!(runner.plugin_installed.lock().unwrap().to_owned());
            assert_eq!(
                deactivation::apply_using(root.path(), &plans, &runner).unwrap(),
                vec![portable(&guidance)]
            );
            assert_eq!(
                fs::read(root.path().join(&guidance)).unwrap(),
                b"User preface.\n"
            );
            assert_eq!(fs::read(&manifest_path).unwrap(), manifest_bytes);
            assert_eq!(
                fs::read(root.path().join(".hive/config/user-setup.yml")).unwrap(),
                config
            );
            for (path, bytes) in source {
                assert_eq!(fs::read(root.path().join(path)).unwrap(), bytes);
            }
            runner.calls.lock().unwrap().clear();
            assert_eq!(
                deactivation::apply_using(root.path(), &plans, &runner).unwrap(),
                Vec::<String>::new()
            );
            assert!(runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .all(|call| !call.contains("remove") && !call.contains("uninstall")));
            execute(UserOperation::Install, &install, &runner).unwrap();
            assert!(*runner.plugin_installed.lock().unwrap());
        }
    }

    #[test]
    fn host_deactivation_resumes_after_plugin_removal_and_preserves_external_edits() {
        let root = tempdir().unwrap();
        write_operational_setup(root.path(), &["codex"]);
        let runner = StatefulHostRunner::new(root.path(), HostSabotage::None);
        let install = args(root.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).unwrap();
        let plans = deactivation::preview_using(
            root.path(),
            &[crate::user_setup::SelectedHost::Codex],
            &runner,
        )
        .unwrap();
        *runner.plugin_installed.lock().unwrap() = false;
        runner.calls.lock().unwrap().clear();
        deactivation::apply_using(root.path(), &plans, &runner).unwrap();
        assert!(!runner
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| call == "plugin remove aigent-hive@aigent-hive --json"));
        assert!(runner
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| call == "plugin marketplace remove aigent-hive --json"));
        execute(UserOperation::Install, &install, &runner).unwrap();
        let plans = deactivation::preview_using(
            root.path(),
            &[crate::user_setup::SelectedHost::Codex],
            &runner,
        )
        .unwrap();
        let path = root
            .path()
            .join(guidance_path(UserHost::Codex, &install.root_cap).unwrap());
        let changed = [
            fs::read(&path).unwrap(),
            b"\nUser edit after preview.\n".to_vec(),
        ]
        .concat();
        fs::write(&path, &changed).unwrap();
        assert!(deactivation::apply_using(root.path(), &plans, &runner).is_err());
        assert!(*runner.plugin_installed.lock().unwrap());
        assert_eq!(fs::read(path).unwrap(), changed);
    }

    #[test]
    fn host_deactivation_rejects_missing_ownership_and_unsupported_native_versions() {
        let root = tempdir().unwrap();
        write_operational_setup(root.path(), &["codex"]);
        let runner = StatefulHostRunner::new(root.path(), HostSabotage::None);
        let install = args(root.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).unwrap();
        let selected = [crate::user_setup::SelectedHost::Codex];
        let unsupported = VersionRunner {
            stdout: b"codex-cli 0.1.0".to_vec(),
            success: true,
        };
        assert!(deactivation::preview_using(root.path(), &selected, &unsupported).is_err());
        fs::remove_file(root.path().join(".hive/install/codex.json")).unwrap();
        assert!(deactivation::preview_using(root.path(), &selected, &runner).is_err());
        assert!(*runner.plugin_installed.lock().unwrap());
    }

    #[test]
    fn authenticated_saved_projection_scope_uses_only_selected_exact_current_hosts() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        for host in [UserHost::Codex, UserHost::Claude] {
            let install = args(temporary.path(), host, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("install selected host");
        }

        let hosts = authenticated_saved_projection_hosts(temporary.path()).expect("scope");

        assert_eq!(hosts, ["codex", "claude"]);
    }

    #[test]
    fn a_tampered_or_malformed_record_stays_in_scope_as_damage() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install selected host");

        let manifest_path = temporary.path().join(".hive/install/codex.json");
        let manifest: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("manifest")).expect("JSON");
        let protected = manifest
            .entries
            .iter()
            .find(|entry| is_managed_ownership(&entry.ownership))
            .expect("managed entry");
        fs::write(temporary.path().join(&protected.path), b"tampered\n").expect("tamper");
        // OV170-309: a changed file stays in scope only while the record itself is intact.
        assert_eq!(
            authenticated_saved_projection_hosts(temporary.path()).expect("user edit"),
            ["codex"]
        );
        let mut forged = manifest;
        forged.plan_digest = sha256_digest(b"forged");
        fs::write(&manifest_path, json_line(&forged).expect("JSON")).expect("forged manifest");
        // OV170-314: the update completion rebuilds a record that cannot be used.
        for (bytes, damage) in [
            (None, record_recovery::Damage::Inconsistent),
            (
                Some(&b"not JSON\n"[..]),
                record_recovery::Damage::Unreadable,
            ),
        ] {
            if let Some(bytes) = bytes {
                fs::write(&manifest_path, bytes).expect("malformed manifest");
            }
            assert_eq!(
                authenticated_saved_projection_hosts(temporary.path()).expect("damaged record"),
                ["codex"]
            );
            let root = open_user_root(temporary.path()).expect("root");
            assert_eq!(
                record_recovery::damage(&root, UserHost::Codex),
                Some(damage)
            );
        }
    }

    #[test]
    fn one_broken_host_record_leaves_the_other_hosts_in_the_update_scope() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        for host in [UserHost::Codex, UserHost::Claude] {
            let install = args(temporary.path(), host, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("install selected host");
        }
        fs::write(
            temporary.path().join(".hive/install/claude.json"),
            b"not JSON\n",
        )
        .expect("corrupt one host record");

        // OV170-314: a damaged record is rebuilt, so its host stays in scope. A record of a
        // newer Hive is not taken over; only that host is left out.
        let scope = |expected: &[&str], rejections: usize| {
            let (hosts, rejected) = saved_projection_scope(temporary.path()).expect("scope");
            assert_eq!(hosts, expected);
            assert_eq!(rejected.len(), rejections, "{rejected:?}");
        };
        scope(&["codex", "claude"], 0);
        let newer = br#"{"schema_version":2,"product_version":"99.0.0"}"#;
        fs::write(temporary.path().join(".hive/install/claude.json"), newer).expect("newer");
        scope(&["codex"], 1);
        fs::write(temporary.path().join(".hive/install/codex.json"), newer).expect("newer");
        assert!(authenticated_saved_projection_hosts(temporary.path()).is_err());
    }

    #[test]
    fn authenticated_saved_projection_scope_accepts_authenticated_prior_release_hosts() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let historical = seed_historical_user_install(temporary.path(), UserHost::Codex);
        assert_ne!(historical.product_version, env!("CARGO_PKG_VERSION"));

        let hosts = authenticated_saved_projection_hosts(temporary.path()).expect("prior scope");
        assert_eq!(hosts, ["codex"]);

        let protected = historical
            .entries
            .iter()
            .find(|entry| is_managed_ownership(&entry.ownership))
            .expect("managed entry");
        fs::write(temporary.path().join(&protected.path), b"tampered\n").expect("tamper");
        // OV170-309: the update completion saves the user's change, so the host stays in scope.
        assert_eq!(
            authenticated_saved_projection_hosts(temporary.path()).expect("user edit"),
            ["codex"]
        );
    }

    struct ClaudeRefusingRunner<'a> {
        inner: &'a StatefulHostRunner,
        qualified: Mutex<String>,
    }

    impl CommandRunner for ClaudeRefusingRunner<'_> {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            *self.qualified.lock().expect("qualified") = program.to_owned();
            self.inner.qualify(program)
        }

        fn run(
            &self,
            program: &QualifiedExecutable,
            arguments: &[&str],
            timeout: Duration,
            output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            if *self.qualified.lock().expect("qualified") == "claude" {
                return Err(SensorError::Failed);
            }
            self.inner.run(program, arguments, timeout, output_limit)
        }
    }

    #[test]
    fn uninstall_keeps_every_hive_file_when_a_later_host_refuses_deactivation() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        for host in [UserHost::Codex, UserHost::Claude] {
            let install = args(temporary.path(), host, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("install selected host");
        }
        let refusing = ClaudeRefusingRunner {
            inner: &runner,
            qualified: Mutex::new(String::new()),
        };

        let error = execute_uninstall(&uninstall_args(temporary.path()), &refusing)
            .err()
            .expect("claude refusal must stop uninstall");

        assert!(error.message().contains(
            "restore the deactivated hosts with hive install --scope user --hosts codex --apply"
        ));
        assert!(temporary.path().join(".hive/install/codex.json").exists());
        assert!(temporary.path().join(".hive/install/claude.json").exists());
    }

    #[test]
    fn claude_activation_removal_clears_a_marketplace_known_only_outside_user_settings() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);

        remove_host_activation(UserHost::Claude, &runner).expect("known-list marketplace removed");

        assert!(!*runner.marketplace_installed.lock().expect("marketplace"));
    }

    fn rewrite_as_sibling_package(root: &Path, extra_path: Option<&str>) {
        let manifest_path = root.join(".hive/install/codex.json");
        let mut manifest: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("manifest")).expect("JSON");
        let index = manifest
            .entries
            .iter()
            .position(|entry| is_managed_ownership(&entry.ownership))
            .expect("managed entry");
        let bytes = b"earlier package of the same product\n";
        fs::write(root.join(&manifest.entries[index].path), bytes).expect("sibling bytes");
        manifest.entries[index].digest = sha256_digest(bytes);
        if let Some(path) = extra_path {
            let mut extra = manifest.entries[index].clone();
            extra.path = path.to_owned();
            fs::create_dir_all(root.join(path).parent().expect("parent")).expect("parent");
            fs::write(root.join(path), bytes).expect("extra bytes");
            manifest.entries.push(extra);
            manifest
                .entries
                .sort_by(|left, right| left.path.cmp(&right.path));
        }
        manifest.source_release_digest = source_release_digest_from_entries(&manifest.entries);
        manifest.plan_digest = inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        fs::write(&manifest_path, json_line(&manifest).expect("JSON")).expect("manifest");
    }

    #[test]
    fn authenticated_saved_projection_scope_accepts_sibling_package_of_the_same_product() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install selected host");
        rewrite_as_sibling_package(temporary.path(), None);

        let hosts = authenticated_saved_projection_hosts(temporary.path()).expect("sibling");
        assert_eq!(hosts, ["codex"]);
    }

    #[test]
    fn authenticated_saved_projection_scope_accepts_sibling_package_paths_dropped_from_hive_tree() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install selected host");
        rewrite_as_sibling_package(
            temporary.path(),
            Some(".hive/marketplaces/codex/plugins/aigent-hive/skills/retired/SKILL.md"),
        );

        let hosts = authenticated_saved_projection_hosts(temporary.path()).expect("dropped path");
        assert_eq!(hosts, ["codex"]);
    }

    #[test]
    fn authenticated_saved_projection_scope_rejects_sibling_package_claiming_knowledge() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install selected host");
        rewrite_as_sibling_package(temporary.path(), Some(".hive/knowledge/Claims/user.md"));

        assert!(authenticated_saved_projection_hosts(temporary.path()).is_err());
    }

    #[test]
    fn authenticated_saved_projection_scope_rejects_sibling_package_claiming_foreign_paths() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install selected host");
        rewrite_as_sibling_package(temporary.path(), Some("notes/user-owned.md"));

        assert!(authenticated_saved_projection_hosts(temporary.path()).is_err());
    }

    /// Rewrite the Codex record as a self-consistent record of an earlier public release
    /// (OV170-024): one managed file changes, optionally plus one extra entry.
    fn rewrite_as_prior_release(root: &Path, version: &str, extra_path: Option<&str>) -> String {
        let manifest_path = root.join(".hive/install/codex.json");
        let mut manifest: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("manifest")).expect("JSON");
        let index = manifest
            .entries
            .iter()
            .position(|entry| entry.path.starts_with(".hive/marketplaces/codex/"))
            .expect("marketplace entry");
        let bytes = b"earlier public release bytes\n";
        let changed = manifest.entries[index].path.clone();
        fs::write(root.join(&changed), bytes).expect("prior bytes");
        manifest.entries[index].digest = sha256_digest(bytes);
        if let Some(path) = extra_path {
            let mut extra = manifest.entries[index].clone();
            extra.path = path.to_owned();
            fs::create_dir_all(root.join(path).parent().expect("parent")).expect("parent");
            fs::write(root.join(path), bytes).expect("extra bytes");
            manifest.entries.push(extra);
            manifest
                .entries
                .sort_by(|left, right| left.path.cmp(&right.path));
        }
        manifest.product_version = version.to_owned();
        manifest.source_release_digest = source_release_digest_from_entries(&manifest.entries);
        manifest.plan_digest = inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        fs::write(&manifest_path, json_line(&manifest).expect("JSON")).expect("manifest");
        changed
    }

    fn installed_codex(root: &Path) -> StatefulHostRunner {
        write_operational_setup(root, &["codex"]);
        let runner = StatefulHostRunner::new(root, HostSabotage::None);
        let install = args(root, UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install selected host");
        runner
    }

    #[test]
    fn location_owned_prior_release_is_backed_up_then_replaced() {
        let temporary = tempdir().expect("tempdir");
        let runner = installed_codex(temporary.path());
        let changed = rewrite_as_prior_release(temporary.path(), "0.16.1", None);
        let hosts = authenticated_saved_projection_hosts(temporary.path()).expect("location");
        assert_eq!(hosts, ["codex"]);

        let install = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("replace prior release");
        assert_ne!(
            fs::read(temporary.path().join(&changed)).expect("replaced"),
            b"earlier public release bytes\n"
        );
        let backups = temporary.path().join(".hive/backups/user-install/codex");
        let saved = fs::read_dir(&backups)
            .expect("backups")
            .filter_map(Result::ok)
            .filter_map(|entry| fs::read(entry.path().join("files").join(&changed)).ok())
            .collect::<Vec<_>>();
        assert!(
            saved
                .iter()
                .any(|bytes| bytes == b"earlier public release bytes\n"),
            "the replaced prior bytes are backed up"
        );
    }

    #[test]
    fn update_from_a_release_before_the_guide_installs_it_and_points_to_it() {
        let temporary = tempdir().expect("tempdir");
        let runner = installed_codex(temporary.path());
        let guide = crate::migration::installed_copy("codex");
        let manifest_path = temporary.path().join(".hive/install/codex.json");
        let read_manifest = || -> UserOwnershipManifest {
            serde_json::from_slice(&fs::read(&manifest_path).expect("manifest")).expect("JSON")
        };
        // A current install holds the guide as a Hive-owned plugin package file.
        assert_eq!(
            fs::read(temporary.path().join(&guide)).expect("guide"),
            crate::migration::GUIDE.as_bytes()
        );
        let entry = read_manifest()
            .entries
            .into_iter()
            .find(|entry| Path::new(&entry.path) == guide)
            .expect("guide is owned");
        assert_eq!(entry.ownership, "immutable-plugin-package");
        assert!(!entry.executable);
        assert!(hive_exclusive_entry(UserHost::Codex, &entry));
        let validate = execute(
            UserOperation::Install,
            &args(temporary.path(), UserHost::Codex, UserMode::Validate),
            &runner,
        )
        .expect("valid");
        assert!(validate
            .data
            .expect("data")
            .get("migration_guide")
            .is_none());

        // A 0.16.1 record never had the guide: drop it, then mark the record as 0.16.1.
        let mut manifest = read_manifest();
        manifest
            .entries
            .retain(|entry| Path::new(&entry.path) != guide);
        fs::write(&manifest_path, json_line(&manifest).expect("JSON")).expect("manifest");
        fs::remove_file(temporary.path().join(&guide)).expect("remove guide");
        rewrite_as_prior_release(temporary.path(), "0.16.1", None);

        let dry_run = execute(
            UserOperation::Update,
            &args(temporary.path(), UserHost::Codex, UserMode::DryRun),
            &runner,
        )
        .expect("dry run");
        assert_eq!(
            dry_run.data.as_ref().expect("data")["migration_guide"]["from_version"],
            "0.16.1"
        );
        assert!(!dry_run
            .next_action
            .as_deref()
            .unwrap_or_default()
            .contains("migration guide"));
        let applied = execute(
            UserOperation::Update,
            &args(temporary.path(), UserHost::Codex, UserMode::Apply),
            &runner,
        )
        .expect("update from 0.16.1");
        let pointer = &applied.data.as_ref().expect("data")["migration_guide"];
        assert_eq!(pointer["command"], "hive migration guide --from 0.16.1");
        assert_eq!(
            pointer["path"],
            "~/.hive/marketplaces/codex/plugins/aigent-hive/docs/migrations/0.17.0.md"
        );
        assert!(applied
            .next_action
            .as_deref()
            .expect("next action")
            .contains("hive migration guide --from 0.16.1"));
        assert!(applied.changed_paths.contains(&portable(&guide)));
        assert_eq!(
            fs::read(temporary.path().join(&guide)).expect("guide"),
            crate::migration::GUIDE.as_bytes()
        );
        assert!(read_manifest()
            .entries
            .iter()
            .any(|entry| Path::new(&entry.path) == guide));
    }

    #[test]
    fn self_consistent_manifest_naming_user_file_refused() {
        for path in [
            "notes/user-owned.md",
            ".hive/config/projects.yml",
            ".hive/knowledge/Claims/user.md",
            ".codex/skills/user/SKILL.md",
        ] {
            let temporary = tempdir().expect("tempdir");
            installed_codex(temporary.path());
            rewrite_as_prior_release(temporary.path(), "0.16.1", Some(path));
            let error = authenticated_saved_projection_hosts(temporary.path()).expect_err(path);
            assert!(
                error.contains("does not match an authenticated Hive release"),
                "{path}: {error}"
            );
        }
    }

    #[test]
    fn self_consistent_manifest_naming_foreign_host_skill_refused() {
        for path in [
            ".hive/marketplaces/claude/plugins/aigent-hive/skills/athena/SKILL.md",
            ".gemini/config/skills/athena/SKILL.md",
        ] {
            let temporary = tempdir().expect("tempdir");
            installed_codex(temporary.path());
            rewrite_as_prior_release(temporary.path(), "0.16.1", Some(path));
            assert!(
                authenticated_saved_projection_hosts(temporary.path()).is_err(),
                "{path}"
            );
        }
        // Antigravity's own staged Skills: only current or retired built-in names.
        let entry = |path: &str| UserOwnershipEntry {
            path: path.to_owned(),
            digest: sha256_digest(b"x"),
            executable: false,
            unix_mode: installed_unix_mode(false),
            ownership: "host-skill-projection".to_owned(),
        };
        assert!(hive_exclusive_entry(
            UserHost::Antigravity,
            &entry(".gemini/config/skills/athena/SKILL.md")
        ));
        assert!(!hive_exclusive_entry(
            UserHost::Antigravity,
            &entry(".gemini/config/skills/user-made/SKILL.md")
        ));
        assert!(!hive_exclusive_entry(
            UserHost::Antigravity,
            &entry(".hive/marketplaces/antigravity/../codex/x")
        ));
        assert!(hive_exclusive_entry(
            UserHost::Antigravity,
            &entry(&format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json"))
        ));
        assert!(!hive_exclusive_entry(
            UserHost::Codex,
            &entry(&format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json"))
        ));
    }

    #[test]
    fn future_version_manifest_refused() {
        for version in ["0.17.1", "0.18.0", "1.0.0", "0.8.9", "0.17"] {
            let temporary = tempdir().expect("tempdir");
            installed_codex(temporary.path());
            rewrite_as_prior_release(temporary.path(), version, None);
            assert!(
                authenticated_saved_projection_hosts(temporary.path()).is_err(),
                "{version}"
            );
        }
    }

    #[test]
    fn earlier_install_is_adopted_instead_of_reinstalled() {
        let temporary = tempdir().expect("tempdir");
        let root = temporary.path();
        let runner = installed_codex(root);
        let legacy = ".codex/skills/legacy-hive/SKILL.md";
        let changed = rewrite_as_prior_release(root, "0.16.1", Some(legacy));
        // The record names a path outside Hive-only locations, so no branch authenticates it.
        assert!(authenticated_saved_projection_hosts(root).is_err());
        let projects = root.join(".hive/config/projects.yml");
        let projects_bytes = b"schema_version: 1\nprojects: []\n# sentinel\n";
        fs::write(&projects, projects_bytes).expect("projects");

        let preview = execute(
            UserOperation::Install,
            &args(root, UserHost::Codex, UserMode::DryRun),
            &runner,
        )
        .expect("adoption preview");
        assert_eq!(preview.code, "hive.user-install-dry-run-adoption-planned");
        let adoption = &preview.data.as_ref().expect("data")["adoption"];
        assert_eq!(adoption["prior_version"], "0.16.1");
        assert_eq!(adoption["left_in_place"], json!([legacy]));
        assert_eq!(adoption["reinstalled"], false);

        let applied = execute(
            UserOperation::Install,
            &args(root, UserHost::Codex, UserMode::Apply),
            &runner,
        )
        .expect("adoption apply");
        assert_eq!(applied.code, "hive.user-install-complete-after-adoption");
        assert_eq!(
            fs::read(root.join(legacy)).expect("left in place"),
            b"earlier public release bytes\n"
        );
        assert_ne!(
            fs::read(root.join(&changed)).expect("replaced"),
            b"earlier public release bytes\n"
        );
        assert_eq!(fs::read(&projects).expect("projects kept"), projects_bytes);
        let reinstall_backups = fs::read_dir(root.join("hive-backups")).map_or(0, |entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("reinstall-")
                })
                .count()
        });
        assert_eq!(reinstall_backups, 0, "no preserving reinstall ran");
        assert_eq!(
            authenticated_saved_projection_hosts(root).expect("current record"),
            ["codex"]
        );
    }

    #[test]
    fn adoption_refuses_changed_bytes_and_out_of_range_records() {
        // A changed adopted file refuses the whole adoption; the reinstall path stays.
        let temporary = tempdir().expect("tempdir");
        let root = temporary.path();
        let runner = installed_codex(root);
        let changed = rewrite_as_prior_release(root, "0.16.1", Some(".codex/skills/x/SKILL.md"));
        fs::write(root.join(&changed), b"edited after install\n").expect("edit");
        let dry_run = args(root, UserHost::Codex, UserMode::DryRun);
        let Err(error) = build_plan_with(&dry_run, true) else {
            panic!("changed bytes must not be adopted");
        };
        assert!(
            error.message().starts_with(NOT_ADOPTABLE),
            "{}",
            error.message()
        );
        let preview = execute(UserOperation::Install, &dry_run, &runner).expect("fallback");
        assert_eq!(
            preview.code,
            "hive.user-install-dry-run-preserving-reinstall-planned"
        );
        for version in ["0.18.0", "0.8.9"] {
            let temporary = tempdir().expect("tempdir");
            installed_codex(temporary.path());
            rewrite_as_prior_release(temporary.path(), version, Some(".codex/skills/x/SKILL.md"));
            let Err(error) = build_plan_with(
                &args(temporary.path(), UserHost::Codex, UserMode::DryRun),
                true,
            ) else {
                panic!("{version} must not be adopted");
            };
            assert!(error.message().starts_with(NOT_ADOPTABLE), "{version}");
        }
    }

    #[test]
    fn authenticated_saved_projection_scope_rejects_forged_prior_release_manifest() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let mut forged = seed_historical_user_install(temporary.path(), UserHost::Codex);
        forged.product_version = "0.5.9".to_owned();
        forged.plan_digest = inventory_digest(
            forged.host,
            &forged.product_version,
            &forged.host_version_range,
            Path::new(&forged.guidance_path),
            &forged.source_release_digest,
            &forged.entries,
        );
        fs::write(
            temporary.path().join(".hive/install/codex.json"),
            json_line(&forged).expect("forged manifest JSON"),
        )
        .expect("forged manifest");

        let error = authenticated_saved_projection_hosts(temporary.path()).expect_err("forged");
        assert!(error.contains("does not match an authenticated Hive release"));
    }

    fn seed_historical_user_install(root: &Path, host: UserHost) -> UserOwnershipManifest {
        let historical = historical_user_inventory(host);
        let mut manifest = UserOwnershipManifest {
            schema_version: 1,
            product_version: historical.product_version,
            host,
            host_version_range: historical.host_version_range,
            source_release_digest: historical.source_release_digest,
            plan_digest: String::new(),
            last_backup: None,
            guidance_path: historical.guidance_path,
            entries: historical.entries,
        };
        manifest.plan_digest = inventory_digest(
            host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        for (relative, file) in historical_user_files(host) {
            let target = root.join(relative);
            fs::create_dir_all(target.parent().expect("historical parent"))
                .expect("historical parent");
            fs::write(&target, &file.bytes).expect("historical bytes");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    &target,
                    fs::Permissions::from_mode(if file.executable { 0o755 } else { 0o644 }),
                )
                .expect("historical mode");
            }
        }
        let manifest_path = root.join(format!(".hive/install/{}.json", host.as_str()));
        fs::create_dir_all(manifest_path.parent().expect("manifest parent"))
            .expect("manifest parent");
        fs::write(
            &manifest_path,
            json_line(&manifest).expect("historical manifest JSON"),
        )
        .expect("historical manifest");
        manifest
    }

    fn seed_historical_080_user_install(root: &Path, host: UserHost) -> UserOwnershipManifest {
        let files = historical_080_managed_files(host);
        let guidance_path = match host {
            UserHost::Codex => ".codex/AGENTS.md",
            UserHost::Claude => ".claude/CLAUDE.md",
            UserHost::Antigravity => ".gemini/GEMINI.md",
        };
        let guidance_bytes = b"foreign prefix\n\n<!-- AIGENT-HIVE:USER:START -->\nfrozen 0.8 marker\n<!-- AIGENT-HIVE:USER:END -->\n";
        let mut entries = ownership_entries(&files);
        entries.push(UserOwnershipEntry {
            path: guidance_path.to_owned(),
            digest: sha256_digest(guidance_bytes),
            executable: false,
            unix_mode: installed_unix_mode(false),
            ownership: "shared-marker".to_owned(),
        });
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        let source_release_digest = source_release_digest_from_entries(&entries);
        let mut manifest = UserOwnershipManifest {
            schema_version: 1,
            product_version: "0.8.0".to_owned(),
            host,
            host_version_range: host.pre_0_15_2_version_range().to_owned(),
            source_release_digest,
            plan_digest: String::new(),
            last_backup: None,
            guidance_path: guidance_path.to_owned(),
            entries,
        };
        manifest.plan_digest = inventory_digest(
            host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        for (relative, file) in files {
            let target = root.join(relative);
            fs::create_dir_all(target.parent().expect("0.8 historical parent"))
                .expect("0.8 historical parent");
            fs::write(&target, &file.bytes).expect("0.8 historical bytes");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    &target,
                    fs::Permissions::from_mode(if file.executable { 0o755 } else { 0o644 }),
                )
                .expect("0.8 historical mode");
            }
        }
        let guidance = root.join(guidance_path);
        fs::create_dir_all(guidance.parent().expect("0.8 guidance parent"))
            .expect("0.8 guidance parent");
        fs::write(guidance, guidance_bytes).expect("0.8 guidance bytes");
        let manifest_path = root.join(format!(".hive/install/{}.json", host.as_str()));
        fs::create_dir_all(manifest_path.parent().expect("0.8 manifest parent"))
            .expect("0.8 manifest parent");
        fs::write(
            manifest_path,
            json_line(&manifest).expect("0.8 historical manifest JSON"),
        )
        .expect("0.8 historical manifest");
        manifest
    }

    fn assert_user_entries_equal(actual: &[UserOwnershipEntry], expected: &[UserOwnershipEntry]) {
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(expected) {
            assert_eq!(actual.path, expected.path);
            assert_eq!(actual.digest, expected.digest);
            assert_eq!(actual.executable, expected.executable);
            assert_eq!(actual.unix_mode, expected.unix_mode);
            assert_eq!(actual.ownership, expected.ownership);
        }
    }

    #[allow(clippy::too_many_lines)]
    fn seed_legacy_antigravity_directory_scan_install(root: &Path) {
        const LEGACY_MANIFEST: &[u8] = b"{\n  \"name\": \"aigent-hive\"\n}\n";
        const LEGACY_SKILLS: &[(&str, &[u8])] = &[
            (
                "hive-judge-package",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-judge-package/SKILL.md"),
            ),
            (
                "hive-knowledge-capture",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-knowledge-capture/SKILL.md"),
            ),
            (
                "hive-knowledge-maintenance",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-knowledge-maintenance/SKILL.md"),
            ),
            (
                "hive-knowledge-promote",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-knowledge-promote/SKILL.md"),
            ),
            (
                "hive-knowledge-query",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-knowledge-query/SKILL.md"),
            ),
            (
                "hive-migrate",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-migrate/SKILL.md"),
            ),
            (
                "hive-project-upgrade",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-project-upgrade/SKILL.md"),
            ),
            (
                "hive-prompt-refine",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-prompt-refine/SKILL.md"),
            ),
            (
                "hive-role-handoff",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-role-handoff/SKILL.md"),
            ),
            (
                "hive-run-checkpoint",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-run-checkpoint/SKILL.md"),
            ),
            (
                "hive-run-resume",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-run-resume/SKILL.md"),
            ),
            (
                "hive-simple-question",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-simple-question/SKILL.md"),
            ),
            (
                "hive-update",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-update/SKILL.md"),
            ),
            (
                "hive-usage-guard",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/hive-usage-guard/SKILL.md"),
            ),
            (
                "setup-harness",
                include_bytes!("../../../harness/project-bases/0.7.0/skills/setup-harness/SKILL.md"),
            ),
        ];
        let inventory = legacy_antigravity_directory_scan_inventory();
        let mut bytes_by_path = BTreeMap::new();
        bytes_by_path.insert(
            PathBuf::from(".gemini/config/plugins/aigent-hive/plugin.json"),
            LEGACY_MANIFEST.to_vec(),
        );
        for (name, bytes) in LEGACY_SKILLS {
            let skill_path = PathBuf::from(format!("skills/{name}/SKILL.md"));
            bytes_by_path.insert(
                Path::new(".gemini/config/plugins/aigent-hive").join(&skill_path),
                bytes.to_vec(),
            );
            bytes_by_path.insert(Path::new(".gemini/config").join(skill_path), bytes.to_vec());
        }
        for entry in inventory
            .entries
            .iter()
            .filter(|entry| is_managed_ownership(&entry.ownership))
        {
            let relative = PathBuf::from(&entry.path);
            let bytes = bytes_by_path
                .get(&relative)
                .expect("legacy authenticated bytes");
            assert_eq!(sha256_digest(bytes), entry.digest);
            let target = root.join(&relative);
            fs::create_dir_all(target.parent().expect("legacy parent")).expect("legacy parent");
            fs::write(&target, bytes).expect("legacy bytes");
        }
        let mut manifest = UserOwnershipManifest {
            schema_version: 1,
            product_version: inventory.product_version,
            host: inventory.host,
            host_version_range: inventory.host_version_range,
            source_release_digest: inventory.source_release_digest,
            plan_digest: String::new(),
            last_backup: None,
            guidance_path: inventory.guidance_path,
            entries: inventory.entries,
        };
        manifest.plan_digest = inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        let manifest_path = root.join(".hive/install/antigravity.json");
        fs::create_dir_all(manifest_path.parent().expect("legacy manifest parent"))
            .expect("legacy manifest parent");
        fs::write(
            manifest_path,
            json_line(&manifest).expect("legacy manifest JSON"),
        )
        .expect("legacy manifest");
    }

    fn transaction_backup(root: &Path, host: UserHost) -> UserBackupManifest {
        let journal: UserTransactionJournal = serde_json::from_slice(
            &fs::read(root.join(format!(".hive/install-transactions/{}.json", host.as_str())))
                .expect("transaction journal"),
        )
        .expect("journal JSON");
        serde_json::from_slice(
            &fs::read(root.join(journal.backup).join("manifest.json")).expect("backup manifest"),
        )
        .expect("backup JSON")
    }

    fn snapshot_user_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
        fn visit(root: &Path, current: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
            let mut entries = fs::read_dir(current)
                .expect("read snapshot directory")
                .collect::<Result<Vec<_>, _>>()
                .expect("snapshot entries");
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for entry in entries {
                let path = entry.path();
                let relative = path.strip_prefix(root).expect("relative snapshot path");
                let metadata = fs::symlink_metadata(&path).expect("snapshot metadata");
                if metadata.is_dir() {
                    output.insert(format!("{}/", portable(relative)), Vec::new());
                    visit(root, &path, output);
                } else if metadata.is_file() {
                    output.insert(portable(relative), fs::read(&path).expect("snapshot file"));
                } else {
                    output.insert(format!("{}:nonregular", portable(relative)), Vec::new());
                }
            }
        }
        let mut output = BTreeMap::new();
        visit(root, root, &mut output);
        output
    }

    #[test]
    fn user_marker_append_and_replace_preserve_foreign_bytes() {
        let foreign = b"before\r\n<!-- omx:block -->\r\nafter";
        let first = merge_user_marker(foreign, &render_user_guidance(UserHost::Codex, None, false));
        assert!(first.starts_with(foreign));
        let second =
            merge_user_marker(&first, &render_user_guidance(UserHost::Claude, None, false));
        let outside = [&second[..foreign.len()]];
        assert_eq!(outside[0], foreign);
        assert_eq!(find_all(&second, USER_MARKER_START).len(), 1);
    }

    fn operational_config(
        interface_language: crate::user_setup::InterfaceLanguage,
    ) -> crate::user_setup::UserSetupConfig {
        use crate::user_setup::{
            CatalogSelection, JudgeInvocation, SelectedHost, SkillPreferences, SkillSelectionMode,
            UpdateCheckPreferences, UsageMonitorPreferences, UserProfile, UserSetupConfig,
            WikiBackend, WikiLanguage, WikiPreferences,
        };
        UserSetupConfig {
            schema_version: 1,
            interface_language,
            wiki: WikiPreferences {
                enabled: true,
                language: WikiLanguage::Both,
                backend: WikiBackend::Markdown,
                notion: None,
                cloud: None,
            },
            profile: UserProfile {
                contexts: vec!["web-developer".to_owned()],
                description: None,
            },
            persona: CatalogSelection {
                id: "balanced".to_owned(),
                custom_description: None,
            },
            selected_hosts: vec![SelectedHost::Codex],
            skills: SkillPreferences {
                mode: SkillSelectionMode::Individual,
                selected: vec!["setup-hive".to_owned()],
            },
            update_check: UpdateCheckPreferences::default(),
            judge_invocation: JudgeInvocation::Explicit,
            ai_coauthor: crate::user_setup::AiCoauthor::default(),
            browser: crate::user_setup::BrowserPreferences::default(),
            design: crate::user_setup::DesignPreferences::default(),
            backup: crate::user_setup::BackupPreferences::default(),
            available_providers: None,
            worker_limit: crate::user_setup::WorkerLimitPreferences::default(),
            host_updates: crate::user_setup::HostUpdatePreferences::default(),
            work_style: None,
            usage_monitor: UsageMonitorPreferences {
                enabled: false,
                threshold_remaining_percent: 20,
                codexbar_fallback_enabled: false,
                quota_reset_enabled: true,
                popup_enabled: None,
                policy: None,
                discord: DiscordNoticePreferences::default(),
                project_overrides: BTreeMap::new(),
                host_windows: BTreeMap::new(),
                tools: BTreeMap::new(),
                relayed_max_slots: None,
                structural_exception_hours: None,
                wrap_up_reminder: None,
                advice_enabled: None,
                automatic_limit_enabled: None,
                auto: None,
            },
            preference_decisions: BTreeMap::new(),
        }
    }

    /// Always-read user guidance budget (OV170-076 S14): too many rules get read and ignored.
    /// Largest measured 2026-12-04 after S16/S20: 15,441 bytes (Korean, Claude, two hosts, Wiki on).
    /// The S12 lines (deprecated notes, cleanup notice; 2026-12-07) were cut to fit under it.
    /// Raised to 17,400 for the S14 phase 2 precedence line (about 230 bytes in Korean), the one
    /// behavior rule the plan requires in the always-read block.
    /// Raised to 18,200 for OV170-086 (2026-12-08): the user chose eleven guidance rules one by
    /// one and asked to compress existing lines first and raise only the shortfall. Before
    /// compression the largest render was 18,584 bytes; folding the duplicate result line into
    /// the work-completion block, shortening the question and multi-host Skill lines and moving
    /// the no-ask numbered-test sentence to the source AGENTS.md brought it to 18,122 bytes
    /// (Korean, Claude). Next time a line is added, shorten another line instead.
    /// OV170-339 (2026-12-25): the largest render is Korean Antigravity, whose notice line names
    /// the alert boxes. The size test prints every variant and also covers a chosen backup folder.
    const MAX_USER_GUIDANCE_BYTES: usize = 18_200;

    /// OV170-202: agents read the bare `<user-root>` placeholder as `~/.hive`. Every rendered
    /// guidance names `<home>` with its definition, and the update check needs no root at all.
    #[test]
    fn rendered_guidance_names_the_home_folder_and_never_the_user_root_placeholder() {
        use crate::user_setup::InterfaceLanguage;
        for language in [InterfaceLanguage::En, InterfaceLanguage::Ko] {
            for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
                let mut setup = operational_config(language);
                setup.update_check.enabled = true;
                let rendered = String::from_utf8(render_user_guidance(host, Some(&setup), true))
                    .expect("guidance");
                assert!(!rendered.contains("<user-root>"), "{rendered}");
                assert!(!rendered.contains("--user-root ~/.hive"), "{rendered}");
                assert!(rendered.contains("`<home>`"), "{rendered}");
                assert!(
                    rendered.contains("never `~/.hive`") || rendered.contains("`~/.hive`가 아닌")
                );
                assert!(
                    rendered.contains("`hive update --check --output json`"),
                    "{rendered}"
                );
                assert!(
                    rendered.contains("`hive update --non-interactive --confirm`"),
                    "{rendered}"
                );
            }
        }
    }

    #[test]
    fn reject_dot_hive_user_root_reports_home_directory_instead_of_missing_setup() {
        let home = tempdir().expect("tempdir");
        let dot_hive = home.path().join(".hive");
        fs::create_dir_all(dot_hive.join("config")).expect("config dir");
        fs::write(
            dot_hive.join("config").join("user-setup.yml"),
            b"schema_version: 1\n",
        )
        .expect("setup file");

        assert!(open_user_root(home.path()).is_ok());
        let error = open_user_root(&dot_hive).expect_err(".hive must be rejected as --user-root");
        assert!(
            error
                .message()
                .contains("--user-root must be the user's home directory"),
            "{}",
            error.message()
        );
        assert!(
            error.message().contains(&home.path().display().to_string()),
            "{}",
            error.message()
        );
    }

    #[test]
    fn user_guidance_stays_within_the_always_read_budget_and_keeps_decision_rules() {
        use crate::user_setup::{DesignBundle, InterfaceLanguage, SelectedHost, WorkStyle};
        for language in [InterfaceLanguage::En, InterfaceLanguage::Ko] {
            let mut config = operational_config(language);
            config.selected_hosts = vec![
                SelectedHost::Codex,
                SelectedHost::Claude,
                SelectedHost::Antigravity,
            ];
            config.browser.detected_default = Some("WhaleHTML.6ZRHBO2ZNP55TH".to_owned());
            config.design.bundle = DesignBundle::Blank;
            // OV170-339: a chosen backup folder replaces the default words. The longest path that
            // is still printed and a longer one, which is not printed, both stay within the limit.
            let limit = crate::user_install::backup::location::MAX_GUIDANCE_PATH_BYTES;
            for bytes in [limit, 4_000] {
                let mut chosen = config.clone();
                chosen.backup.location = Some(format!("/{}", "b".repeat(bytes - 1)));
                for host in [UserHost::Claude, UserHost::Codex, UserHost::Antigravity] {
                    let rendered = render_user_guidance(host, Some(&chosen), true);
                    println!(
                        "{host:?} {language:?}, backup path of {bytes} bytes: {} bytes",
                        rendered.len()
                    );
                    assert!(
                        rendered.len() <= MAX_USER_GUIDANCE_BYTES,
                        "{host:?} {language:?}"
                    );
                    let text = String::from_utf8(rendered).expect("utf-8");
                    assert_eq!(text.contains("/bbbb"), bytes == limit);
                    assert_eq!(text.contains("`hive storage`)"), bytes != limit);
                }
            }
            // OV170-436: every work style stays within the limit beside the longest backup path.
            for style in [WorkStyle::Entrust, WorkStyle::Together, WorkStyle::Short] {
                let mut styled = config.clone();
                styled.work_style = Some(style);
                styled.backup.location = Some(format!("/{}", "b".repeat(limit - 1)));
                for host in [UserHost::Claude, UserHost::Codex, UserHost::Antigravity] {
                    let length = render_user_guidance(host, Some(&styled), true).len();
                    println!("{host:?} {language:?} {style:?}: {length} bytes");
                    assert!(
                        length <= MAX_USER_GUIDANCE_BYTES,
                        "{host:?} {language:?} {style:?}: {length}"
                    );
                }
            }
            for host in [UserHost::Claude, UserHost::Codex, UserHost::Antigravity] {
                let rendered = render_user_guidance(host, Some(&config), true);
                println!("{host:?} {language:?}: {} bytes", rendered.len());
                assert!(
                    rendered.len() <= MAX_USER_GUIDANCE_BYTES,
                    "{host:?} {language:?}: {} bytes",
                    rendered.len()
                );
                let text = String::from_utf8(rendered).expect("utf-8");
                let intake = crate::user_directives::decision_rules_block(match language {
                    InterfaceLanguage::En => crate::user_directives::UserDirectiveLanguage::En,
                    InterfaceLanguage::Ko => crate::user_directives::UserDirectiveLanguage::Ko,
                });
                assert_eq!(text.matches(intake).count(), 1);
                assert!(!text.contains("optional refinement suggestion"));
                assert!(!text.contains("선택적 개선 제안"));
                assert!(text.contains("decision 25") || text.contains("결정 25"));
                // OV170-203: every host gets the same no-delegation rule.
                assert_eq!(
                    text.matches("Never hand the user a step you can do yourself")
                        .count()
                        + text.matches("사용자에게 넘기기 과잉 금지").count(),
                    1,
                    "{host:?} {language:?}"
                );
            }
        }
    }

    /// OV170-436: the chosen work style is one line in each app's guidance, in the user's
    /// language. Until it is answered, that line says how to ask (OV170-437).
    #[test]
    fn work_style_adds_one_line_and_an_unanswered_setup_asks_for_it() {
        use crate::user_setup::{InterfaceLanguage, WorkStyle};
        for (language, host, style, line) in [
            (
                InterfaceLanguage::En,
                UserHost::Claude,
                WorkStyle::Entrust,
                "- Work style `entrust`: `autonomous-workflow`; `orchestrator` for many tasks. A called Skill wins. A spoken change is for this chat; \"from now on\" saves it with `user-setup`.",
            ),
            (
                InterfaceLanguage::En,
                UserHost::Antigravity,
                WorkStyle::Entrust,
                "- Work style `entrust`: `autonomous-workflow` by default. A called Skill wins. A spoken change is for this chat; \"from now on\" saves it with `user-setup`.",
            ),
            (
                InterfaceLanguage::Ko,
                UserHost::Codex,
                WorkStyle::Together,
                "- 작업 방식 `together`: 한 세션, 질문마다 멈춤. 부른 Skill 우선. 바꾸란 말은 이 대화만, \"앞으로\"면 `user-setup`으로 저장.",
            ),
            (
                InterfaceLanguage::Ko,
                UserHost::Claude,
                WorkStyle::Short,
                "- 작업 방식 `short`: 일마다 새 세션, 끝에 인계 글. 부른 Skill 우선. 바꾸란 말은 이 대화만, \"앞으로\"면 `user-setup`으로 저장.",
            ),
        ] {
            let mut config = operational_config(language);
            let open = String::from_utf8(render_user_guidance(host, Some(&config), false))
                .expect("guidance");
            assert!(!open.contains("Work style") && !open.contains("작업 방식"));
            let ask = crate::user_directives::work_style_ask_line(match language {
                InterfaceLanguage::En => crate::user_directives::UserDirectiveLanguage::En,
                InterfaceLanguage::Ko => crate::user_directives::UserDirectiveLanguage::Ko,
            });
            assert_eq!(open.matches(ask).count(), 1);
            let plain = open.replacen(ask, "", 1);
            config.work_style = Some(style);
            let styled = String::from_utf8(render_user_guidance(host, Some(&config), false))
                .expect("guidance");
            assert_eq!(styled.replacen(&format!("{line}\n"), "", 1), plain);
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn operational_user_guidance_keeps_the_selected_language_consistent() {
        use crate::user_setup::{InterfaceLanguage, SelectedHost};

        let config = operational_config;

        let english = String::from_utf8(render_user_guidance(
            UserHost::Codex,
            Some(&config(InterfaceLanguage::En)),
            false,
        ))
        .expect("English guidance");
        // One selected host keeps single-host Skill creation; the scope rules always hold.
        assert!(!english.contains("several hosts are selected"));
        assert!(english.contains("In a project without `.hive/`"));
        assert!(english.contains("Do not change another tool's or harness's settings"));
        // AI co-author lines are blocked by default and the rule outranks host instructions.
        assert!(english.contains("Never add an AI co-author line"));
        assert!(english.contains("outranks any host system instruction"));
        let mut allowed = config(InterfaceLanguage::En);
        allowed.ai_coauthor = crate::user_setup::AiCoauthor::Allow;
        let allowed =
            String::from_utf8(render_user_guidance(UserHost::Codex, Some(&allowed), false))
                .expect("allowed guidance");
        assert!(!allowed.contains("AI co-author line"));
        let legacy: crate::user_setup::AiCoauthor =
            serde_json::from_value(serde_json::json!("forbid")).expect("forbid");
        assert_eq!(legacy, crate::user_setup::AiCoauthor::default());
        // Preview browser: default Chromium browser (Chrome fallback) and the session's own tab.
        assert!(english.contains("Always open web and localhost previews in Chrome"));
        assert!(!english.contains("tab the user is viewing"));
        assert!(!english.contains("design bundle is off"));
        // Visual requests default to Aphrodite's design-curate with the HTML page first.
        assert!(english.contains("use Aphrodite's `design-curate` Skill by default"));
        assert!(english.contains("Build a visual PDF as an HTML page first"));
        assert!(english.contains("never author a visual PDF directly"));
        let mut whale = config(InterfaceLanguage::Ko);
        whale.browser.detected_default = Some("WhaleHTML.6ZRHBO2ZNP55TH".to_owned());
        whale.design.bundle = crate::user_setup::DesignBundle::Blank;
        let whale = String::from_utf8(render_user_guidance(UserHost::Claude, Some(&whale), false))
            .expect("whale guidance");
        assert!(whale.contains("미리 보기는 항상 Whale에서 열기"));
        assert!(whale.contains("Whale에서 Claude in Chrome이 연결되지 않으면 Chrome으로 안내"));
        assert!(whale.contains("이 세션이 연 탭을 다시 쓰며"));
        assert!(whale.contains(
            "연 탭이 없을 때만 `navigate` 도구(없으면 OS 명령)로 그 브라우저에 첫 탭 열기"
        ));
        assert!(!whale.contains("보고 있는 탭"));
        // OV170-367: every host forbids the built-in browser; only Codex, which has no
        // `navigate` tool, gets the shell command, the same words as its session-start line.
        for (language, forbids) in [
            (InterfaceLanguage::Ko, "요청 없이는 앱 내장 브라우저 금지."),
            (
                InterfaceLanguage::En,
                "Never open them in the app's built-in browser unless the user names it.",
            ),
        ] {
            let mut setup = config(language);
            setup.browser.detected_default = Some("WhaleHTM".to_owned());
            let steps = crate::browser::codex_steps(
                Some("WhaleHTM"),
                true,
                language == InterfaceLanguage::Ko,
                std::env::consts::OS,
            );
            let first_tab = if language == InterfaceLanguage::Ko {
                "연 탭이 없을 때만 `navigate` 도구(없으면 OS 명령)로 그 브라우저에 첫 탭 열기"
            } else {
                "If none, open a first tab there with the `navigate` tool (else an OS command)"
            };
            for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
                let text = String::from_utf8(render_user_guidance(host, Some(&setup), false))
                    .expect("preview guidance");
                assert_eq!(
                    text.contains(first_tab),
                    host != UserHost::Codex,
                    "{host:?}"
                );
                let codex = host == UserHost::Codex;
                assert!(text.contains(forbids), "{host:?}");
                assert_eq!(text.contains(&steps), codex, "{host:?}");
                assert_eq!(text.contains("`navigate`"), !codex, "{host:?}");
                assert_eq!(text.contains("Claude in Chrome"), !codex, "{host:?}");
            }
        }
        assert!(!whale.contains("지원 미검증"));
        assert!(whale.contains("`design.bundle: blank`"));
        assert!(whale.contains("Aphrodite의 `design-curate` Skill을 기본 사용"));
        assert!(whale.contains("시각 PDF는 HTML 페이지를 먼저 만들어"));
        let mut in_app = config(InterfaceLanguage::En);
        in_app.browser.target = crate::user_setup::BrowserTarget::InApp;
        in_app.browser.reuse_active_tab = false;
        let in_app = String::from_utf8(render_user_guidance(UserHost::Codex, Some(&in_app), false))
            .expect("in-app guidance");
        assert!(in_app.contains("app's built-in browser"));
        assert!(!in_app.contains("reuse a tab this session already opened"));
        // OV170-339: an OS command opens an external browser, never the chosen built-in one.
        for (language, words) in [
            (
                InterfaceLanguage::En,
                "(an OS command only on a host without a built-in browser)",
            ),
            (
                InterfaceLanguage::Ko,
                "(내장 브라우저가 없는 호스트만 OS 명령)",
            ),
        ] {
            let mut reuse = config(language);
            reuse.browser.target = crate::user_setup::BrowserTarget::InApp;
            let reuse =
                String::from_utf8(render_user_guidance(UserHost::Codex, Some(&reuse), false))
                    .expect("in-app reuse guidance");
            assert!(reuse.contains(words), "{reuse}");
        }
        let legacy: crate::user_setup::BrowserPreferences =
            serde_json::from_value(serde_json::json!({})).expect("empty browser preferences");
        assert_eq!(legacy, crate::user_setup::BrowserPreferences::default());
        assert!(legacy.reuse_active_tab);
        let mut multi = config(InterfaceLanguage::Ko);
        multi.selected_hosts = vec![
            SelectedHost::Codex,
            SelectedHost::Claude,
            SelectedHost::Antigravity,
        ];
        let multi = String::from_utf8(render_user_guidance(UserHost::Claude, Some(&multi), false))
            .expect("multi-host guidance");
        assert!(multi.contains(
            "선택한 호스트 모두가 쓰게 작성: Codex·Antigravity `.agents/skills/<name>/`, Claude `.claude/skills/<name>/`."
        ));
        assert!(multi.contains("생성 전 한 번 질문"));
        assert!(!multi.contains("Antigravity 프로젝트 Skill 경로는 미검증"));
        assert!(multi.contains("`.hive/`가 없는 프로젝트에서는"));
        assert!(english.contains(
            "use English for every question and response unless the user explicitly requests another language for the current response"
        ));
        assert!(english.contains(
            "A message written in another language does not by itself change this preference"
        ));
        assert!(english.contains("so a five-year-old can follow them"));
        assert!(english.contains("write documents and product text for their own readers"));
        assert!(english.contains("write a plan that spans sessions or that the user will review"));
        assert!(english.contains("evidence limits, and safety or approval boundaries"));
        assert!(english.contains("without baby talk or forced analogies"));
        assert!(english.contains("For every passed, failed, skipped, deferred"));
        assert!(english.contains("Recording is off by default. Before the final response, record a fact only when every condition holds"));
        assert!(english.contains("record the new fact again under the same claim key"));
        assert!(english.contains("Never create a new key (such as `-v2`) to avoid a replacement"));
        assert!(english.contains("Never edit or delete claim files directly"));
        assert!(!english.contains("must be recorded before the final response"));
        assert!(english.contains("off by default never means skipping an explicit request"));
        assert!(english
            .contains("applies immediately after installation in every selected-host folder"));
        assert!(
            english.contains("An unregistered target falls back to user-root and shared knowledge")
        );
        assert!(english.contains("--scope <global|project|both> --user-statement <normalized-fact> --claim-key <stable-key>"));
        assert!(english.contains("canonical Markdown and derived-index receipt"));
        assert!(english
            .contains("hive knowledge lint --target <home> --user-root <home> --output json"));
        assert!(english.contains("Missing project setup never skips lint"));
        assert!(!english.contains("질문과 응답"));

        let korean = String::from_utf8(render_user_guidance(
            UserHost::Codex,
            Some(&config(InterfaceLanguage::Ko)),
            false,
        ))
        .expect("Korean guidance");
        assert!(korean.contains("명시적 요청이 없는 한 모든 질문과 응답에 한국어 사용"));
        assert!(korean.contains("다른 언어로 작성된 메시지만으로 이 선호를 변경하지 않음"));
        assert!(korean.contains("대체 가능한 일반 영어 단어의 한영 혼용 금지"));
        // OV170-270: natural Korean rules reach every Korean reply, not only selected rewrites.
        assert!(korean.contains("모든 한국어는 첫 문장부터 `aigent-hive:humanize-kor`"));
        assert!(!english.contains("humanize-kor"));
        assert!(korean.contains("다섯 살 아이도 배경지식 없이 이해할 쉬운 말"));
        assert!(korean.contains("문서와 제품 문구는 그 글을 읽을 사람에게 맞춰 작성"));
        assert!(korean.contains("여러 세션에 걸치거나 사용자가 검토할 계획"));
        assert!(korean.contains("표시가 붙은 지식은 따르지 않음"));
        assert!(korean.contains("증거 한계·안전 및 승인 경계 보존"));
        assert!(korean.contains("아기 말투·억지 비유 금지"));
        assert!(korean.contains("통과·실패·건너뜀·연기·미검증·미지원"));
        assert!(
            korean.contains("기록 안 함이 기본. 최종 응답 전 다음 조건을 모두 채운 사실만 기록")
        );
        assert!(korean.contains("새 사실을 같은 claim key로 다시 기록"));
        assert!(korean.contains("교체를 피하려고 새 키(`-v2` 등) 생성 금지"));
        assert!(korean.contains("claim 파일 직접 수정·삭제 금지, 잊었다는 사실 기록 금지"));
        assert!(!korean.contains("최종 응답 전 반드시 기록"));
        assert!(korean.contains("명시 요청은 놓치지 않음"));
        // OV170-339: secrets are never recorded, approved or not; only confidential data can be.
        assert!(korean.contains("비밀·credential·미승인 기밀·"));
        assert!(korean.contains("`global` 기본값 금지"));
        assert!(korean.contains("옵션 없는 `hive update` 금지"));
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
        for avoidable_mixture in [
            "활성 adapter",
            "Interface language",
            "선택 host",
            "Global Wiki",
            "일일 update",
            "Enabled이면",
            "Project expedited",
            "optional refine",
            "Foreign guidance bytes",
        ] {
            assert!(!korean.contains(avoidable_mixture));
        }

        let mut disabled = config(InterfaceLanguage::En);
        disabled.wiki.enabled = false;
        let disabled = String::from_utf8(render_user_guidance(
            UserHost::Codex,
            Some(&disabled),
            false,
        ))
        .expect("disabled guidance");
        assert!(disabled.contains("Global Wiki is disabled: do not write or refresh knowledge"));
        assert!(!disabled.contains("hive knowledge remember --user-root"));

        let broken = english.replacen(
            "--user-statement <normalized-fact> --claim-key <stable-key>",
            "knowledge write removed",
            1,
        );
        assert!(matches!(
            validate_operational_guidance(broken.as_bytes(), Some(&config(InterfaceLanguage::En))),
            Err(InstallError::Verification(_))
        ));

        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let guidance = render_user_guidance(host, Some(&config(InterfaceLanguage::En)), false);
            validate_operational_guidance(&guidance, Some(&config(InterfaceLanguage::En)))
                .expect("every host must retain the mandatory capture contract");
        }
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let pending = String::from_utf8(render_user_guidance(
                UserHost::Codex,
                Some(&config(language)),
                true,
            ))
            .unwrap();
            assert!(pending.contains("`operational`"));
            assert!(!pending.contains("setup-required"));
            assert!(pending.contains("hive setup --scope user"));
            assert!(!pending.contains("Until then only"));
        }
    }

    /// The workspace rule section of one rendered user block, up to the fixed footer.
    fn workspace_section(guidance: &str) -> &str {
        let start = guidance
            .find("- Session workspace folder, rule 1")
            .or_else(|| guidance.find("- 세션 작업 폴더 규칙 1"))
            .expect("workspace rules");
        let end = guidance
            .find("- Preserve foreign guidance bytes")
            .or_else(|| guidance.find("- 외부 지침 바이트 보존"))
            .expect("footer");
        &guidance[start..end]
    }

    #[test]
    fn workspace_rules_render_in_all_three_host_blocks() {
        use crate::user_setup::InterfaceLanguage;
        use std::fmt::Write as _;
        let mut snapshot = String::new();
        for (language, code) in [(InterfaceLanguage::En, "en"), (InterfaceLanguage::Ko, "ko")] {
            for host in [UserHost::Claude, UserHost::Codex, UserHost::Antigravity] {
                let guidance = String::from_utf8(render_user_guidance(
                    host,
                    Some(&operational_config(language)),
                    false,
                ))
                .expect("guidance");
                let section = workspace_section(&guidance);
                assert!(section.contains("hive workspace set --target"));
                assert!(section.contains("hive-workspace"));
                assert!(section.contains("`.git/info/exclude`"));
                assert!(section.contains("autonomous-workflow"));
                let hooked = section.contains("Claude Code");
                assert_eq!(hooked, host == UserHost::Claude, "{}", host.as_str());
                write!(snapshot, "=== {} ({code})\n{section}", host.as_str()).unwrap();
            }
        }
        // No workspace rules before setup completes.
        let pending =
            String::from_utf8(render_user_guidance(UserHost::Claude, None, false)).unwrap();
        assert!(!pending.contains("hive-workspace"));
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/user_install/workspace_rules.snap");
        if std::env::var_os("HIVE_WRITE_WORKSPACE_SNAPSHOT").is_some() {
            fs::write(&path, &snapshot).expect("write snapshot");
        }
        assert_eq!(snapshot, fs::read_to_string(&path).expect("snapshot"));
    }

    #[test]
    fn workspace_rules_name_a_chosen_backup_folder() {
        use crate::user_setup::InterfaceLanguage;
        let folder = if cfg!(windows) {
            r"F:\hive-backups"
        } else {
            "/Volumes/Backup/hive-backups"
        };
        for (language, words) in [
            (
                InterfaceLanguage::En,
                format!("`~/hive-backups/` (earlier backups) and the backup folder `{folder}` stay allowed"),
            ),
            (
                InterfaceLanguage::Ko,
                format!("`~/hive-backups/`(옛 백업)·백업 폴더 `{folder}`는 허용"),
            ),
        ] {
            let mut config = operational_config(language);
            let default = String::from_utf8(render_user_guidance(UserHost::Claude, Some(&config), false))
                .unwrap();
            config.backup = crate::user_setup::BackupPreferences {
                mode: Some(crate::user_setup::BackupMode::Custom),
                location: Some(folder.to_owned()),
            };
            let chosen = String::from_utf8(render_user_guidance(UserHost::Claude, Some(&config), false))
                .unwrap();
            assert!(workspace_section(&chosen).contains(&words), "{chosen}");
            assert_ne!(default, chosen);
            assert!(!workspace_section(&default).contains("backup folder `"));
        }
    }

    #[test]
    fn workspace_rules_keep_foreign_guidance_bytes() {
        use crate::user_setup::InterfaceLanguage;
        let before = b"# My own notes\r\nKeep this line exactly.\r\n".as_slice();
        let after = b"\n<!-- other-harness:start -->\nother rules\n<!-- other-harness:end -->\ntail without newline".as_slice();
        let old_block = render_user_guidance(UserHost::Claude, None, false);
        let existing = [before, &old_block, after].concat();
        for language in [InterfaceLanguage::En, InterfaceLanguage::Ko] {
            let block =
                render_user_guidance(UserHost::Claude, Some(&operational_config(language)), false);
            let merged = merge_user_marker(&existing, &block);
            assert!(merged.starts_with(before));
            assert!(merged.ends_with(after));
            assert_eq!(
                &merged[before.len()..before.len() + block.len()],
                block.as_slice()
            );
            assert_eq!(merged.len(), before.len() + block.len() + after.len());
            assert_eq!(find_all(&merged, USER_MARKER_START).len(), 1);
            let text = String::from_utf8(merged).expect("UTF-8");
            let inside = &text[text.find("<!-- AIGENT-HIVE:USER:START -->").unwrap()
                ..text.find("<!-- AIGENT-HIVE:USER:END -->").unwrap()];
            assert!(inside.contains("hive workspace set --target"));
            assert!(!text[..before.len()].contains("hive-workspace"));
        }
    }

    /// Released guidance files: the exact bytes the public 0.16.1 binary and the 0.17.0-test.14
    /// test binary wrote, wrapped in user text (see tests/fixtures/managed-blocks/README.md).
    const RELEASED_GUIDANCE: [(&str, UserHost, &[u8]); 4] = [
        (
            "0.16.1-claude",
            UserHost::Claude,
            include_bytes!("../../../tests/fixtures/managed-blocks/0.16.1-claude.md"),
        ),
        (
            "0.16.1-codex",
            UserHost::Codex,
            include_bytes!("../../../tests/fixtures/managed-blocks/0.16.1-codex.md"),
        ),
        (
            "0.17.0-test.14-claude",
            UserHost::Claude,
            include_bytes!("../../../tests/fixtures/managed-blocks/0.17.0-test.14-claude.md"),
        ),
        (
            "0.17.0-test.14-codex",
            UserHost::Codex,
            include_bytes!("../../../tests/fixtures/managed-blocks/0.17.0-test.14-codex.md"),
        ),
    ];

    /// `hive knowledge remember` commands that name no scope; a `--batch` file carries its own.
    fn unscoped_remember_commands(text: &str) -> Vec<String> {
        text.match_indices("hive knowledge remember")
            .map(|(at, _)| {
                let rest = &text[at..];
                rest[..rest.find(['`', '\n']).unwrap_or(rest.len())].to_owned()
            })
            // Built at run time so the CLI option registry does not read them as install options.
            .filter(|command| {
                ["scope", "batch"]
                    .iter()
                    .all(|flag| !command.contains(&format!("--{flag}")))
            })
            .collect()
    }

    /// The old block and the bytes before and after it (the old block's own last newline is
    /// part of the block, as `merge_user_marker` treats it).
    fn split_released(name: &str, bytes: &[u8]) -> (usize, usize) {
        let starts = find_all(bytes, USER_MARKER_START);
        let ends = find_all(bytes, USER_MARKER_END);
        assert_eq!((starts.len(), ends.len()), (1, 1), "{name}");
        let end = ends[0] + USER_MARKER_END.len();
        assert_eq!(bytes[end], b'\n', "{name}");
        (starts[0], end + 1)
    }

    /// Cross-project PR-B: updating from the released guidance adds `--scope` to every remember
    /// command inside the block and keeps every byte outside it.
    #[test]
    fn released_guidance_gains_scoped_remember_and_keeps_outside_bytes() {
        use crate::user_setup::InterfaceLanguage;
        for (name, host, bytes) in RELEASED_GUIDANCE {
            let (start, end) = split_released(name, bytes);
            let old_block = std::str::from_utf8(&bytes[start..end]).expect("UTF-8");
            assert!(old_block.contains("hive knowledge remember"), "{name}");
            assert!(
                !unscoped_remember_commands(old_block).is_empty(),
                "{name} must start unscoped"
            );
            for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
                let block = render_user_guidance(host, Some(&operational_config(language)), false);
                let merged = merge_user_marker(bytes, &block);
                let expected = [&bytes[..start], block.as_slice(), &bytes[end..]].concat();
                assert!(
                    merged == expected,
                    "{name} {language:?}: outside bytes changed"
                );
                let inside = std::str::from_utf8(&block).expect("UTF-8");
                assert!(inside.contains("hive knowledge remember"), "{name}");
                assert_eq!(
                    unscoped_remember_commands(inside),
                    Vec::<String>::new(),
                    "{name}"
                );
            }
        }
    }

    /// OV170-432: the disk line of 0.17.0-test.38 named the removed Hive loop. The markers, not
    /// the words, make a block Hive's, so an update replaces it and keeps the user's bytes.
    #[test]
    fn test38_guidance_that_names_the_removed_loop_is_replaced() {
        use crate::user_setup::InterfaceLanguage;
        for (language, new, old) in [
            (
                InterfaceLanguage::Ko,
                "작업자 자리·이어 하는 실행)",
                "작업자 자리·루프 반복·이어 하는 실행)",
            ),
            (
                InterfaceLanguage::En,
                "(worker slot, resumed run)",
                "(worker slot, loop iteration, resumed run)",
            ),
        ] {
            for host in [UserHost::Claude, UserHost::Codex, UserHost::Antigravity] {
                let block = render_user_guidance(host, Some(&operational_config(language)), false);
                let text = std::str::from_utf8(&block).expect("UTF-8");
                assert_eq!(text.matches(new).count(), 1);
                let released = format!("before\n{}after\n", text.replace(new, old));
                let expected = format!("before\n{text}after\n");
                assert_eq!(
                    merge_user_marker(released.as_bytes(), &block),
                    expected.as_bytes()
                );
            }
        }
    }

    #[test]
    fn pending_global_feature_question_renders_a_setup_required_gate() {
        let guidance =
            String::from_utf8(render_user_guidance(UserHost::Codex, None, true)).expect("guidance");
        assert!(guidance.contains("State / 상태: `setup-required`"));
        assert!(guidance.contains("Before setup completes"));
    }

    #[test]
    fn broken_user_markers_end_as_one_block_and_keep_every_user_line() {
        let block = render_user_guidance(UserHost::Codex, None, false);
        let text = std::str::from_utf8(&block).expect("UTF-8");
        let start = "<!-- AIGENT-HIVE:USER:START -->\n";
        let end = "<!-- AIGENT-HIVE:USER:END -->\n";
        let body = text
            .strip_prefix(start)
            .and_then(|rest| rest.strip_suffix(end))
            .expect("one block");
        let (above, below) = ("# Mine\r\n\r\nkeep  me\r\n\n", "\n\nmy tail\n\nno newline");
        let cases = [
            (
                "no end",
                format!("{above}{start}{body}{below}"),
                format!("{above}{text}{below}"),
            ),
            (
                "no start",
                format!("{above}{body}{end}{below}"),
                format!("{above}{text}{below}"),
            ),
            (
                "two blocks",
                format!("{above}{text}between\n{text}{below}"),
                format!("{above}{text}between\n{below}"),
            ),
            (
                "nested",
                format!("{above}{start}{text}{end}{below}"),
                format!("{above}{text}{below}"),
            ),
            (
                "reversed",
                format!("{above}{end}{start}{below}"),
                format!("{above}{text}{below}"),
            ),
            (
                "no end and a line of the user inside",
                format!("{above}{start}my line\n{body}{below}"),
                format!("{above}{text}my line\n{below}"),
            ),
            (
                "only a start",
                format!("{start}missing end"),
                format!("{text}missing end"),
            ),
        ];
        for (name, existing, expected) in cases {
            let merged = merge_user_marker(existing.as_bytes(), &block);
            assert_eq!(
                String::from_utf8(merged.clone()).expect("UTF-8"),
                expected,
                "{name}"
            );
            assert_eq!(merge_user_marker(&merged, &block), merged, "{name}");
        }
    }

    #[test]
    fn codex_plan_uses_supported_marketplace_manifest_location() {
        let temporary = tempdir().expect("tempdir");
        let plan =
            build_plan(&args(temporary.path(), UserHost::Codex, UserMode::DryRun)).expect("plan");
        let marketplace = Path::new(".hive/marketplaces/codex/.agents/plugins/marketplace.json");
        let bytes = &plan
            .files
            .get(marketplace)
            .expect("Codex marketplace manifest")
            .bytes;
        let value: serde_json::Value =
            serde_json::from_slice(bytes).expect("Codex marketplace JSON");
        assert_eq!(value["name"], "aigent-hive");
        assert_eq!(
            value["plugins"][0]["source"]["path"],
            "./plugins/aigent-hive"
        );
        assert!(!plan
            .files
            .contains_key(Path::new(".hive/marketplaces/codex/marketplace.json")));

        let plugin_root = Path::new(".hive/marketplaces/codex/plugins/aigent-hive");
        let plugin: serde_json::Value = serde_json::from_slice(
            &plan
                .files
                .get(&plugin_root.join(".codex-plugin/plugin.json"))
                .expect("Codex plugin manifest")
                .bytes,
        )
        .expect("Codex plugin JSON");
        assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(plugin["author"]["name"], "Hojin (Tom) Jeong");
        assert_eq!(plugin["interface"]["developerName"], "Hojin (Tom) Jeong");
        assert_eq!(plugin["interface"]["logo"], "./assets/hive-logo-plugin.png");
        assert_eq!(
            plugin["interface"]["composerIcon"],
            "./assets/hive-logo-plugin.png"
        );
        assert_eq!(
            plan.files
                .get(&plugin_root.join("assets/hive-logo-plugin.png"))
                .expect("Codex plugin logo")
                .bytes,
            CODEX_PLUGIN_LOGO
        );
    }

    #[test]
    fn one_antigravity_install_exposes_each_skill_once() {
        let temporary = tempdir().expect("tempdir");
        let plan = build_plan(&args(
            temporary.path(),
            UserHost::Antigravity,
            UserMode::DryRun,
        ))
        .expect("Antigravity plan");
        // OV170-083: the registered plugin is Antigravity's only Skill source.
        assert!(
            !plan
                .files
                .keys()
                .any(|path| path.starts_with(".gemini/config/skills")),
            "no second copy outside the plugin"
        );
        let mut seen = BTreeMap::new();
        for path in plan.files.keys() {
            if path.file_name().and_then(|name| name.to_str()) == Some("SKILL.md") {
                let skill = path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|name| name.to_str())
                    .expect("Skill folder")
                    .to_owned();
                *seen.entry(skill).or_insert(0_usize) += 1;
            }
        }
        assert!(seen.contains_key("user-setup"), "{seen:?}");
        assert!(seen.values().all(|count| *count == 1), "{seen:?}");
        // Copies earlier releases wrote there are retired by the next update.
        let stale = UserOwnershipEntry {
            path: ".gemini/config/skills/athena/SKILL.md".to_owned(),
            digest: sha256_digest(b"x"),
            executable: false,
            unix_mode: installed_unix_mode(false),
            ownership: "host-skill-projection".to_owned(),
        };
        assert!(retirable_hive_tree_entry(&stale));
    }

    #[test]
    fn user_plugin_plan_keeps_only_the_selected_host_skill_projection() {
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let temporary = tempdir().expect("tempdir");
            let plan =
                build_plan(&args(temporary.path(), host, UserMode::DryRun)).expect("host plan");
            let metadata = PathBuf::from(format!(
                ".hive/marketplaces/{}/plugins/aigent-hive/skills/user-setup/agents/openai.yaml",
                host.as_str()
            ));
            if host == UserHost::Claude {
                assert!(
                    !plan.files.contains_key(&metadata),
                    "Claude should not receive Codex metadata"
                );
            } else {
                let text = std::str::from_utf8(
                    &plan
                        .files
                        .get(&metadata)
                        .expect("host setup metadata")
                        .bytes,
                )
                .expect("host setup metadata should be UTF-8");
                assert!(
                    text.contains("allow_implicit_invocation: true"),
                    "{host:?} should preserve user-plugin invocation metadata"
                );
            }
        }
    }

    #[test]
    fn supported_host_version_ranges_enforce_floor_ceiling_and_shape() {
        for (host, floor, in_range, ceiling, malformed) in [
            (
                UserHost::Codex,
                "codex-cli 0.145.0\n",
                "codex-cli 0.999.9\n",
                "codex-cli 1.0.0\n",
                "codex-cli 0.145\n",
            ),
            (
                UserHost::Claude,
                "2.1.0 (Claude Code)\n",
                "2.99.1 (Claude Code)\n",
                "3.0.0 (Claude Code)\n",
                "Claude Code 2.1.0\n",
            ),
            (
                UserHost::Antigravity,
                "1.1.7\n",
                "2.0.0\n",
                "3.0.0\n",
                "agy 1.1.7\n",
            ),
        ] {
            let executable = QualifiedExecutable::synthetic(host.as_str());
            for accepted in [floor, in_range] {
                let runner = VersionRunner {
                    stdout: accepted.as_bytes().to_vec(),
                    success: true,
                };
                assert!(
                    probe_supported_host_version(host, &executable, &runner).is_ok(),
                    "{host:?} should accept {accepted:?}"
                );
            }
            for rejected in [ceiling, malformed] {
                let runner = VersionRunner {
                    stdout: rejected.as_bytes().to_vec(),
                    success: true,
                };
                assert!(
                    matches!(
                        probe_supported_host_version(host, &executable, &runner),
                        Err(InstallError::Unsupported(_))
                    ),
                    "{host:?} should reject {rejected:?}"
                );
            }
        }
    }

    #[test]
    fn antigravity_version_probe_accepts_actual_agy_shape() {
        let executable = QualifiedExecutable::synthetic("agy");
        let runner = VersionRunner {
            stdout: b"1.1.7\n".to_vec(),
            success: true,
        };
        assert_eq!(
            probe_supported_host_version(UserHost::Antigravity, &executable, &runner)
                .expect("supported agy"),
            "1.1.7"
        );
        let runner = VersionRunner {
            stdout: b"1.2.17\n".to_vec(),
            success: true,
        };
        assert_eq!(
            probe_supported_host_version(UserHost::Antigravity, &executable, &runner)
                .expect("supported agy 1.2.x"),
            "1.2.17"
        );
    }

    #[test]
    fn unsupported_host_version_stops_before_any_user_filesystem_mutation() {
        for (host, stdout) in [
            (UserHost::Codex, b"codex-cli 1.0.0\n".as_slice()),
            (UserHost::Claude, b"3.0.0 (Claude Code)\n".as_slice()),
            (UserHost::Antigravity, b"3.0.0\n".as_slice()),
        ] {
            let temporary = tempdir().expect("tempdir");
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let runner = VersionRunner {
                stdout: stdout.to_vec(),
                success: true,
            };
            let Err(error) = execute(UserOperation::Install, &arguments, &runner) else {
                panic!("unsupported version");
            };
            assert!(matches!(error, InstallError::Unsupported(_)));
            assert_eq!(
                fs::read_dir(temporary.path()).expect("root").count(),
                0,
                "{host:?} changed the user root before version rejection"
            );
        }
    }

    #[test]
    fn codex_uses_nonempty_override_without_touching_base_guidance() {
        let temporary = tempdir().expect("tempdir");
        fs::create_dir(temporary.path().join(".codex")).expect("codex dir");
        fs::write(
            temporary.path().join(".codex/AGENTS.override.md"),
            b"temporary override\n",
        )
        .expect("override");
        fs::write(
            temporary.path().join(".codex/AGENTS.md"),
            b"base guidance\n",
        )
        .expect("base");
        let plan =
            build_plan(&args(temporary.path(), UserHost::Codex, UserMode::DryRun)).expect("plan");
        assert!(plan
            .files
            .contains_key(Path::new(".codex/AGENTS.override.md")));
        assert!(!plan.files.contains_key(Path::new(".codex/AGENTS.md")));
        assert_eq!(
            fs::read(temporary.path().join(".codex/AGENTS.md")).expect("base"),
            b"base guidance\n"
        );
    }

    #[test]
    fn first_install_refuses_foreign_managed_projection_for_every_host() {
        for (host, relative) in [
            (
                UserHost::Codex,
                ".hive/marketplaces/codex/plugins/aigent-hive/skills/user-setup/SKILL.md",
            ),
            (
                UserHost::Claude,
                ".hive/marketplaces/claude/plugins/aigent-hive/skills/user-setup/SKILL.md",
            ),
            (
                UserHost::Antigravity,
                ".hive/marketplaces/antigravity/plugins/aigent-hive/skills/user-setup/SKILL.md",
            ),
        ] {
            let temporary = tempdir().expect("tempdir");
            let foreign = temporary.path().join(relative);
            fs::create_dir_all(foreign.parent().expect("foreign parent")).expect("foreign parent");
            fs::write(&foreign, b"foreign managed bytes\n").expect("foreign bytes");
            let error = build_plan(&args(temporary.path(), host, UserMode::DryRun))
                .err()
                .expect("foreign path must conflict");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_eq!(
                fs::read(foreign).expect("foreign bytes preserved"),
                b"foreign managed bytes\n"
            );
        }
    }

    #[test]
    fn occupied_manifest_without_complete_prior_ledger_is_not_ownership_proof() {
        let temporary = tempdir().expect("tempdir");
        let manifest = temporary.path().join(".hive/install/antigravity.json");
        fs::create_dir_all(manifest.parent().expect("manifest parent")).expect("manifest parent");
        fs::write(
            &manifest,
            br#"{
  "schema_version": 1,
  "product_version": "0.7.0",
  "host": "antigravity",
  "host_version_range": ">=2.3.1 <3.0.0",
  "source_release_digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "plan_digest": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "last_backup": null,
  "guidance_path": ".gemini/GEMINI.md",
  "entries": []
}
"#,
        )
        .expect("foreign manifest");
        let Err(error) = build_plan(&args(
            temporary.path(),
            UserHost::Antigravity,
            UserMode::DryRun,
        )) else {
            panic!("incomplete ledger must conflict");
        };
        assert!(matches!(error, InstallError::Conflict(_)));
    }

    #[test]
    fn forged_nonempty_ledgers_matching_foreign_bytes_fail_for_every_host() {
        for (host, relative, ownership) in [
            (
                UserHost::Codex,
                ".hive/marketplaces/codex/plugins/aigent-hive/skills/setup-hive/SKILL.md",
                "immutable-plugin-package",
            ),
            (
                UserHost::Claude,
                ".hive/marketplaces/claude/plugins/aigent-hive/skills/setup-hive/SKILL.md",
                "immutable-plugin-package",
            ),
            (
                UserHost::Antigravity,
                ".hive/marketplaces/antigravity/plugins/aigent-hive/skills/setup-hive/SKILL.md",
                "immutable-plugin-package",
            ),
        ] {
            let temporary = tempdir().expect("tempdir");
            let foreign = temporary.path().join(relative);
            fs::create_dir_all(foreign.parent().expect("foreign parent")).expect("foreign parent");
            fs::write(&foreign, b"foreign bytes with forged proof\n").expect("foreign");
            let manifest_relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
            let manifest_path = temporary.path().join(&manifest_relative);
            fs::create_dir_all(manifest_path.parent().expect("manifest parent"))
                .expect("manifest parent");
            let mut forged = UserOwnershipManifest {
                schema_version: 1,
                product_version: env!("CARGO_PKG_VERSION").to_owned(),
                host,
                host_version_range: host.version_range().to_owned(),
                source_release_digest:
                    "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        .to_owned(),
                plan_digest: String::new(),
                last_backup: None,
                guidance_path: portable(&match host {
                    UserHost::Codex => PathBuf::from(".codex/AGENTS.md"),
                    UserHost::Claude => PathBuf::from(".claude/CLAUDE.md"),
                    UserHost::Antigravity => PathBuf::from(".gemini/GEMINI.md"),
                }),
                entries: vec![UserOwnershipEntry {
                    path: relative.to_owned(),
                    digest: sha256_digest(b"foreign bytes with forged proof\n"),
                    executable: false,
                    unix_mode: installed_unix_mode(false),
                    ownership: ownership.to_owned(),
                }],
            };
            forged.plan_digest = inventory_digest(
                host,
                &forged.product_version,
                &forged.host_version_range,
                Path::new(&forged.guidance_path),
                &forged.source_release_digest,
                &forged.entries,
            );
            fs::write(&manifest_path, json_line(&forged).expect("forged JSON"))
                .expect("forged manifest");
            let Err(error) = build_plan(&args(temporary.path(), host, UserMode::DryRun)) else {
                panic!("forged manifest must conflict");
            };
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_eq!(
                fs::read(&foreign).expect("foreign preserved"),
                b"foreign bytes with forged proof\n"
            );
        }
    }

    #[test]
    fn authenticated_historical_inventory_upgrades_to_current_release_for_every_host() {
        assert_eq!(
            historical_user_inventory(UserHost::Antigravity).host_version_range,
            ">=2.3.1 <3.0.0"
        );
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let temporary = tempdir().expect("tempdir");
            let historical = historical_user_inventory(host);
            let historical_files = historical_user_files(host);
            let retired = historical_files
                .iter()
                .find(|(_, file)| file.executable)
                .map(|(path, _)| path.clone())
                .expect("retired executable");
            let manifest_relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
            seed_historical_user_install(temporary.path(), host);
            let manifest_path = temporary.path().join(&manifest_relative);

            let arguments = args(temporary.path(), host, UserMode::Apply);
            let plan = build_plan(&arguments).expect("historical upgrade plan");
            assert!(plan.retired_files.contains_key(&retired));
            assert!(plan.changed_paths.contains(&portable(&retired)));
            match host {
                UserHost::Codex | UserHost::Claude => {
                    let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
                    execute(UserOperation::Update, &arguments, &runner)
                        .expect("historical upgrade");
                }
                UserHost::Antigravity => {
                    execute(
                        UserOperation::Update,
                        &arguments,
                        &AntigravityRunner::new(temporary.path()),
                    )
                    .expect("historical upgrade");
                }
            }

            let upgraded: UserOwnershipManifest =
                serde_json::from_slice(&fs::read(&manifest_path).expect("upgraded manifest"))
                    .expect("upgraded manifest JSON");
            assert_eq!(upgraded.product_version, env!("CARGO_PKG_VERSION"));
            assert_ne!(
                upgraded.source_release_digest,
                historical.source_release_digest
            );
            assert_ne!(upgraded.entries.len(), historical.entries.len());
            assert!(!temporary.path().join(retired).exists());
            assert_eq!(
                fs::read(temporary.path().join(".hive/historical-shared-marker.md"))
                    .expect("shared marker preserved"),
                b"historical shared marker\n"
            );
            assert_eq!(
                fs::read(
                    temporary
                        .path()
                        .join(".hive/knowledge/historical-protected.md")
                )
                .expect("protected knowledge preserved"),
                b"historical protected knowledge\n"
            );
        }
    }

    #[test]
    fn historical_070_user_inventory_is_exact_and_rejects_wrong_bindings() {
        for (host, range, expected_entries) in [
            (UserHost::Codex, ">=0.145.0 <1.0.0", 25),
            (UserHost::Claude, ">=2.1.0 <3.0.0", 25),
            (UserHost::Antigravity, ">=1.1.7 <1.2.0", 37),
        ] {
            let guidance = Path::new(match host {
                UserHost::Codex => ".codex/AGENTS.md",
                UserHost::Claude => ".claude/CLAUDE.md",
                UserHost::Antigravity => ".gemini/GEMINI.md",
            });
            let inventory = historical_070_user_inventory(host, range, guidance)
                .expect("authenticated 0.7 inventory");
            assert_eq!(inventory.product_version, "0.7.0");
            assert_eq!(inventory.entries.len(), expected_entries);
            assert!(valid_sha256(&inventory.source_release_digest));
            assert!(inventory
                .entries
                .windows(2)
                .all(|pair| pair[0].path < pair[1].path));
            assert!(!inventory
                .entries
                .iter()
                .any(|entry| entry.path.contains("/skills/setup-hive/")));
            assert!(historical_070_user_inventory(host, ">=9.0.0 <10.0.0", guidance).is_none());
            assert!(
                historical_070_user_inventory(host, range, Path::new(".hive/foreign.md")).is_none()
            );
        }
    }

    #[test]
    fn historical_080_user_inventory_authenticates_exact_snapshots_for_every_host() {
        for (host, expected_entries) in [
            (UserHost::Codex, 39),
            (UserHost::Claude, 22),
            (UserHost::Antigravity, 70),
        ] {
            let temporary = tempdir().expect("tempdir");
            let manifest = seed_historical_080_user_install(temporary.path(), host);
            let inventory = historical_080_user_inventory(
                host,
                &manifest.host_version_range,
                Path::new(&manifest.guidance_path),
                &manifest.entries,
            )
            .expect("authenticated 0.8 inventory");
            assert_eq!(inventory.product_version, "0.8.0");
            assert_eq!(inventory.entries.len(), expected_entries);
            assert_user_entries_equal(&inventory.entries, &manifest.entries);
            assert_eq!(
                inventory.source_release_digest,
                manifest.source_release_digest
            );

            let authenticated = authenticated_user_inventory(
                host,
                &InventoryAuthentication {
                    product_version: "0.8.0",
                    installed_host_version_range: &manifest.host_version_range,
                    source_release_digest: &manifest.source_release_digest,
                    installed_entries: &manifest.entries,
                    installed_guidance_path: Path::new(&manifest.guidance_path),
                    current_guidance_path: Path::new(&manifest.guidance_path),
                    current_source_release_digest:
                        "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
                    current_entries: &[],
                    authenticated_prior: None,
                },
            )
            .expect("0.8 branch should authenticate independently of current bytes");
            assert_user_entries_equal(&authenticated.entries, &manifest.entries);

            let mut tampered = manifest.entries.clone();
            let managed = tampered
                .iter_mut()
                .find(|entry| is_managed_ownership(&entry.ownership))
                .expect("managed entry");
            managed.digest = format!("sha256:{}", "f".repeat(64));
            assert!(historical_080_user_inventory(
                host,
                &manifest.host_version_range,
                Path::new(&manifest.guidance_path),
                &tampered,
            )
            .is_none());
            assert!(historical_080_user_inventory(
                host,
                ">=9.0.0 <10.0.0",
                Path::new(&manifest.guidance_path),
                &manifest.entries,
            )
            .is_none());
        }
    }

    #[test]
    fn release_0_10_1_generated_judge_metadata_is_a_hive_original() {
        // OV170-114: 0.10.1 wrote the project-base Codex metadata for these retired Skills.
        for name in ["adversarial-judge", "judge-evidence"] {
            let relative = PathBuf::from(format!(".agents/skills/{name}/agents/openai.yaml"));
            let generated = fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../harness/project-bases/0.10.1/skills")
                    .join(name)
                    .join("agents/openai.yaml"),
            )
            .unwrap();
            assert!(authentic_historical_user_skill(
                "0.10.1", &relative, &generated
            ));
            let mut edited = generated.clone();
            edited.extend_from_slice(b"# my note\n");
            assert!(!authentic_historical_user_skill(
                "0.10.1", &relative, &edited
            ));
        }
    }

    #[test]
    fn retired_skill_inventory_covers_every_host_projection_surface() {
        for (host, expected_count) in [
            (UserHost::Codex, 2),
            (UserHost::Claude, 1),
            (UserHost::Antigravity, 4),
        ] {
            let paths = retired_skill_artifact_paths(host, "ralph-loop");
            assert_eq!(paths.len(), expected_count);
            assert!(paths
                .iter()
                .all(|path| path.contains("/skills/ralph-loop/")));
            assert!(paths.iter().all(|path| !path.contains("..")));
        }
    }

    #[test]
    fn historical_stable_plugin_bases_compile_as_exact_digest_tables() {
        assert_eq!(
            HISTORICAL_USER_PLUGIN_RELEASES
                .iter()
                .map(|(version, files)| (*version, files.len()))
                .collect::<Vec<_>>(),
            vec![
                ("0.9.0", 50),
                ("0.9.1", 51),
                ("0.9.2", 51),
                ("0.9.3", 59),
                ("0.9.4", 59),
                ("0.9.5", 59),
                ("0.10.0", 62),
                ("0.10.1", 62),
                ("0.10.2", 68),
                ("0.10.3", 68),
                ("0.11.0", 73),
                ("0.11.1", 74),
                ("0.12.0", 74),
                ("0.13.0", 74),
                ("0.13.1", 74),
                ("0.13.2", 74),
                ("0.14.0", 77),
                ("0.14.1", 77),
                ("0.14.2", 77),
                ("0.15.0", 95),
                ("0.15.1", 95),
                ("0.15.2", 95),
                ("0.15.3", 95),
                ("0.16.0", 93),
                ("0.16.1", 93),
            ]
        );
        assert!(HISTORICAL_USER_PLUGIN_RELEASES.iter().all(|(_, files)| {
            files
                .iter()
                .all(|(path, digest)| !path.contains("..") && valid_sha256(digest))
        }));
    }

    #[test]
    fn historical_stable_artifact_matcher_maps_every_host_root() {
        let expected = "sha256:8b802691751194fa332f440ce17e1e59b6c20d69b6f999af829217b053ee1764";
        for (host, path) in [
            (
                UserHost::Codex,
                ".hive/marketplaces/codex/plugins/aigent-hive/skills/ralph-loop/SKILL.md",
            ),
            (
                UserHost::Claude,
                ".hive/marketplaces/claude/plugins/aigent-hive/skills/ralph-loop/SKILL.md",
            ),
            (
                UserHost::Antigravity,
                ".hive/marketplaces/antigravity/plugins/aigent-hive/skills/ralph-loop/SKILL.md",
            ),
            (
                UserHost::Antigravity,
                ".gemini/config/skills/ralph-loop/SKILL.md",
            ),
        ] {
            assert_eq!(
                historical_user_artifact_digest("0.9.5", host, path),
                Some(expected)
            );
        }
        assert!(historical_user_artifact_digest(
            "0.9.5",
            UserHost::Codex,
            ".hive/foreign/SKILL.md"
        )
        .is_none());
        assert!(historical_user_artifact_digest(
            "0.9.6",
            UserHost::Codex,
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/ralph-loop/SKILL.md"
        )
        .is_none());
    }

    /// The fixture's own statement of the files a published installer wrote. It must not call
    /// the completeness rule under test, or a wrong rule would also write its own fixture.
    fn published_install_contains(host: UserHost, relative: &str) -> bool {
        if relative.starts_with("skills/") {
            return host != UserHost::Claude || !relative.ends_with("/agents/openai.yaml");
        }
        match host {
            UserHost::Codex | UserHost::Claude => [
                ".codex-plugin/plugin.json",
                ".claude-plugin/plugin.json",
                "bin/hive-claude-usage-capture",
            ]
            .contains(&relative),
            UserHost::Antigravity => relative == "plugin.json",
        }
    }

    #[test]
    fn completeness_requires_codex_metadata_only_where_the_installer_writes_it() {
        let relative = "skills/user-setup/agents/openai.yaml";
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let projection = compile_user_projection_localized(
                host.projection_host(),
                &["user-setup".to_owned()],
                &[],
                DescriptorLanguage::En,
            )
            .expect("user projection");
            let installed = projection
                .files
                .keys()
                .any(|path| path.ends_with("/user-setup/agents/openai.yaml"));
            assert_eq!(published_install_contains(host, relative), installed);
            assert_eq!(historical_user_artifact_required(host, relative), installed);
            // A selected Skill still needs its instructions and references on every host.
            for needed in [
                "skills/user-setup/SKILL.md",
                "skills/user-setup/references/workflow.md",
            ] {
                assert!(historical_user_artifact_required(host, needed));
            }
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn every_09_stable_user_inventory_authenticates_for_every_host() {
        for &(version, files) in HISTORICAL_USER_PLUGIN_RELEASES {
            for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
                let prefix = match host {
                    UserHost::Codex => ".hive/marketplaces/codex/plugins/aigent-hive/",
                    UserHost::Claude => ".hive/marketplaces/claude/plugins/aigent-hive/",
                    UserHost::Antigravity => ".hive/marketplaces/antigravity/plugins/aigent-hive/",
                };
                let mut entries = files
                    .iter()
                    .filter(|(relative, _)| published_install_contains(host, relative))
                    .map(|(relative, digest)| {
                        let executable = relative.starts_with("bin/");
                        UserOwnershipEntry {
                            path: format!("{prefix}{relative}"),
                            digest: (*digest).to_owned(),
                            executable,
                            unix_mode: installed_unix_mode(executable),
                            ownership: "immutable-plugin-package".to_owned(),
                        }
                    })
                    .collect::<Vec<_>>();
                if host != UserHost::Antigravity {
                    let (path, digest) = match host {
                        UserHost::Codex => (
                            ".hive/marketplaces/codex/.agents/plugins/marketplace.json",
                            USER_070_CODEX_MARKETPLACE_DIGEST.to_owned(),
                        ),
                        UserHost::Claude => (
                            ".hive/marketplaces/claude/.claude-plugin/marketplace.json",
                            published_claude_marketplace_digest(version).to_owned(),
                        ),
                        UserHost::Antigravity => unreachable!(),
                    };
                    entries.push(UserOwnershipEntry {
                        path: path.to_owned(),
                        digest: digest.clone(),
                        executable: false,
                        unix_mode: installed_unix_mode(false),
                        ownership: "host-adapter-metadata".to_owned(),
                    });
                }
                let guidance = historical_guidance_path(host);
                entries.push(UserOwnershipEntry {
                    path: guidance.clone(),
                    digest: sha256_digest(b"historical guidance"),
                    executable: false,
                    unix_mode: installed_unix_mode(false),
                    ownership: "shared-marker".to_owned(),
                });
                entries.push(UserOwnershipEntry {
                    path: ".hive/knowledge/Raw/README.md".to_owned(),
                    digest: sha256_digest(b"historical knowledge"),
                    executable: false,
                    unix_mode: installed_unix_mode(false),
                    ownership: "canonical-data-protected".to_owned(),
                });
                entries.sort_by(|left, right| left.path.cmp(&right.path));
                let source_release_digest = source_release_digest_from_entries(&entries);
                let request = InventoryAuthentication {
                    product_version: version,
                    installed_host_version_range: match host {
                        UserHost::Codex => ">=0.145.0 <1.0.0",
                        UserHost::Claude => ">=2.1.0 <3.0.0",
                        UserHost::Antigravity
                            if parse_three_part_version(version).expect("stable version")
                                >= (0, 15, 2) =>
                        {
                            ">=1.1.7 <2.0.0"
                        }
                        UserHost::Antigravity => ">=1.1.7 <1.2.0",
                    },
                    source_release_digest: &source_release_digest,
                    installed_entries: &entries,
                    installed_guidance_path: Path::new(&guidance),
                    current_guidance_path: Path::new(&guidance),
                    current_source_release_digest:
                        "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
                    current_entries: &[],
                    authenticated_prior: None,
                };
                let authenticated =
                    authenticated_user_inventory(host, &request).unwrap_or_else(|| {
                        panic!("stable user inventory must authenticate: {version} {host:?}")
                    });
                assert_user_entries_equal(&authenticated.entries, &entries);

                let mut tampered = entries.clone();
                let managed = tampered
                    .iter_mut()
                    .find(|entry| is_managed_ownership(&entry.ownership))
                    .expect("managed entry");
                managed.digest = format!("sha256:{}", "f".repeat(64));
                let tampered_digest = source_release_digest_from_entries(&tampered);
                let tampered_request = InventoryAuthentication {
                    source_release_digest: &tampered_digest,
                    installed_entries: &tampered,
                    ..request
                };
                // The release table refuses a changed digest. Only the location rule may still
                // accept it (OV170-024): then every entry lies in a Hive-only location, and the
                // live-byte check and the transaction backup still apply.
                assert!(historical_09x_user_inventory(host, &tampered_request).is_none());
                assert_eq!(
                    authenticated_user_inventory(host, &tampered_request)
                        .map(|inventory| inventory.entries.len()),
                    location_owned_user_inventory(host, &tampered_request)
                        .map(|inventory| inventory.entries.len()),
                );
            }
        }
    }

    // #407 결함 19 재현: 실제 태그 v0.9.0–v0.14.2의 render_claude_marketplace() 바이트
    // (각 릴리스의 CARGO_PKG_VERSION, 0.9.0만 owner "Aigent Hive maintainers")로 만든
    // Claude 기록이 릴리스 표 인증(historical_09x_user_inventory)을 통과해야 한다.
    #[test]
    fn issue_407_defect_19_real_09_to_014_claude_marketplace_authenticates_by_release_table() {
        let mut failures = Vec::new();
        for version in [
            "0.9.0", "0.9.1", "0.9.2", "0.9.3", "0.9.4", "0.9.5", "0.10.0", "0.10.1", "0.10.2",
            "0.10.3", "0.11.0", "0.11.1", "0.12.0", "0.13.0", "0.13.1", "0.14.0", "0.14.1",
            "0.14.2",
        ] {
            let owner = if version == "0.9.0" {
                "Aigent Hive maintainers"
            } else {
                "Hojin (Tom) Jeong"
            };
            // Byte-for-byte copy of the template in `git show v<version>:crates/hive-cli/src/user_install.rs`.
            let real_bytes = format!(
                "{{\n  \"name\": \"aigent-hive\",\n  \"owner\": {{\n    \"name\": \"{owner}\"\n  }},\n  \"plugins\": [\n    {{\n      \"name\": \"aigent-hive\",\n      \"source\": \"./plugins/aigent-hive\",\n      \"description\": \"Initialize and maintain project-local Aigent Hive harnesses.\",\n      \"version\": \"{version}\"\n    }}\n  ]\n}}\n"
            );
            let real_digest = sha256_digest(real_bytes.as_bytes());
            let files = HISTORICAL_USER_PLUGIN_RELEASES
                .iter()
                .find(|(candidate, _)| *candidate == version)
                .expect("historical release")
                .1;
            let prefix = ".hive/marketplaces/claude/plugins/aigent-hive/";
            let mut entries = files
                .iter()
                .filter(|(relative, _)| published_install_contains(UserHost::Claude, relative))
                .map(|(relative, digest)| {
                    let executable = relative.starts_with("bin/");
                    UserOwnershipEntry {
                        path: format!("{prefix}{relative}"),
                        digest: (*digest).to_owned(),
                        executable,
                        unix_mode: installed_unix_mode(executable),
                        ownership: "immutable-plugin-package".to_owned(),
                    }
                })
                .collect::<Vec<_>>();
            entries.push(UserOwnershipEntry {
                path: ".hive/marketplaces/claude/.claude-plugin/marketplace.json".to_owned(),
                digest: real_digest.clone(),
                executable: false,
                unix_mode: installed_unix_mode(false),
                ownership: "host-adapter-metadata".to_owned(),
            });
            let guidance = historical_guidance_path(UserHost::Claude);
            entries.push(UserOwnershipEntry {
                path: guidance.clone(),
                digest: sha256_digest(b"historical guidance"),
                executable: false,
                unix_mode: installed_unix_mode(false),
                ownership: "shared-marker".to_owned(),
            });
            entries.sort_by(|left, right| left.path.cmp(&right.path));
            let source_release_digest = source_release_digest_from_entries(&entries);
            let request = InventoryAuthentication {
                product_version: version,
                installed_host_version_range: ">=2.1.0 <3.0.0",
                source_release_digest: &source_release_digest,
                installed_entries: &entries,
                installed_guidance_path: Path::new(&guidance),
                current_guidance_path: Path::new(&guidance),
                current_source_release_digest:
                    "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
                current_entries: &[],
                authenticated_prior: None,
            };
            if published_claude_marketplace_digest(version) != real_digest
                || historical_09x_user_inventory(UserHost::Claude, &request).is_none()
            {
                failures.push(version);
            }
        }
        assert!(
            failures.is_empty(),
            "real Claude marketplace bytes fail release-table authentication: {failures:?}"
        );
    }

    #[test]
    fn every_historical_stable_plans_a_direct_jump_with_declared_cleanup() {
        for &(version, _) in HISTORICAL_USER_PLUGIN_RELEASES {
            for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
                let temporary = tempdir().expect("tempdir");
                seed_historical_09x_user_install(temporary.path(), version, host);
                let plan = build_plan(&args(temporary.path(), host, UserMode::DryRun))
                    .expect("direct stable upgrade plan");
                if matches!(
                    version,
                    "0.10.0"
                        | "0.10.1"
                        | "0.10.2"
                        | "0.10.3"
                        | "0.11.0"
                        | "0.11.1"
                        | "0.12.0"
                        | "0.13.0"
                        | "0.13.1"
                        | "0.13.2"
                        | "0.14.0"
                        | "0.14.1"
                        | "0.14.2"
                        | "0.15.0"
                        | "0.15.1"
                        | "0.15.2"
                        | "0.15.3"
                        | "0.16.0"
                        | "0.16.1"
                ) {
                    assert!(plan.retired_files.keys().all(|path| {
                        !path.to_string_lossy().contains("ralph-loop")
                            && !path.to_string_lossy().contains("package-review")
                            && !path.to_string_lossy().contains("iterative-execution")
                    }));
                    continue;
                }
                for retired in ["ralph-loop", "package-review"] {
                    let existing = retired_skill_artifact_paths(host, retired)
                        .iter()
                        .filter(|path| temporary.path().join(path).is_file())
                        .cloned()
                        .collect::<Vec<_>>();
                    assert_ne!(existing.len(), 0);
                    assert!(existing
                        .iter()
                        .all(|path| plan.retired_files.contains_key(Path::new(path))));
                }
                if matches!(version, "0.9.3" | "0.9.4" | "0.9.5") {
                    let existing = retired_skill_artifact_paths(host, "iterative-execution")
                        .iter()
                        .filter(|path| temporary.path().join(path).is_file())
                        .cloned()
                        .collect::<Vec<_>>();
                    assert_ne!(existing.len(), 0);
                    assert!(existing
                        .iter()
                        .all(|path| plan.retired_files.contains_key(Path::new(path))));
                }
            }
        }
    }

    #[test]
    fn v0_15_1_antigravity_manifest_with_pre_0_15_2_range_updates_and_validates() {
        let temporary = tempdir().expect("tempdir");
        seed_historical_09x_user_install(temporary.path(), "0.15.1", UserHost::Antigravity);
        let manifest_path = temporary.path().join(".hive/install/antigravity.json");
        let historical: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("0.15.1 manifest"))
                .expect("0.15.1 manifest JSON");
        assert_eq!(historical.host_version_range, ">=1.1.7 <1.2.0");
        let runner = AntigravityRunner::new(temporary.path());
        execute(
            UserOperation::Update,
            &args(temporary.path(), UserHost::Antigravity, UserMode::Apply),
            &runner,
        )
        .expect("0.15.1 antigravity upgrade");
        let upgraded: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("upgraded manifest"))
                .expect("upgraded manifest JSON");
        assert_eq!(upgraded.product_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(upgraded.host_version_range, ">=1.1.7 <3.0.0");
        execute(
            UserOperation::Update,
            &args(temporary.path(), UserHost::Antigravity, UserMode::Validate),
            &runner,
        )
        .expect("upgraded antigravity validates");
    }

    #[test]
    fn prior_0_15_3_user_install_updates_without_reinstall() {
        prior_published_user_install_updates_without_reinstall("0.15.3", |_| {});
    }

    #[test]
    fn prior_0_16_0_user_install_updates_without_reinstall() {
        // Every published stable needs its frozen Claude marketplace digest, or updating a real
        // installation of it fails authentication (found on the maintainer PC with 0.16.1-test.1).
        prior_published_user_install_updates_without_reinstall("0.16.0", |_| {});
    }

    #[test]
    fn prior_0_16_1_user_install_updates_without_reinstall() {
        prior_published_user_install_updates_without_reinstall("0.16.1", |_| {});
    }

    const DISCORD_GUIDE: &str = ".hive/guides/discord-usage-notifications.html";
    const DISCORD_GUIDE_0_16_1: &[u8] = include_bytes!(
        "../../../tests/fixtures/user-predecessors/0.16.1/discord-usage-notifications.html"
    );

    fn guide_after_update_from_0_16_1(guide: &[u8]) -> (tempfile::TempDir, Vec<u8>) {
        let root = prior_published_user_install_updates_without_reinstall("0.16.1", |root| {
            let path = root.join(DISCORD_GUIDE);
            fs::create_dir_all(path.parent().expect("guides folder")).expect("guides folder");
            fs::write(path, guide).expect("installed guide");
        });
        let updated = fs::read(root.path().join(DISCORD_GUIDE)).expect("updated guide");
        (root, updated)
    }

    #[test]
    fn an_update_replaces_the_published_discord_guide_and_backs_it_up() {
        // OV170-308: the guide 0.16.1 shipped stayed after the update to 0.17.0-test.29.
        assert_eq!(
            sha256_digest(DISCORD_GUIDE_0_16_1),
            PUBLISHED_DISCORD_USAGE_GUIDE_DIGESTS[0]
        );
        let (root, updated) = guide_after_update_from_0_16_1(DISCORD_GUIDE_0_16_1);
        assert_eq!(updated, ROOT_DISCORD_USAGE_GUIDE);
        let backups = backup::tree_files(
            &open_user_root(&root.path().canonicalize().expect("user root")).expect("user root"),
            Path::new(".hive/backups"),
        )
        .expect("backups");
        assert!(backups.iter().any(|path| {
            path.ends_with(DISCORD_GUIDE)
                && fs::read(root.path().join(path)).expect("backup") == DISCORD_GUIDE_0_16_1
        }));
    }

    #[test]
    fn an_update_keeps_a_discord_guide_the_user_edited() {
        let mut edited = DISCORD_GUIDE_0_16_1.to_vec();
        edited.extend_from_slice(b"<!-- my channel: #alerts -->\n");
        assert_eq!(guide_after_update_from_0_16_1(&edited).1, edited);
    }

    #[test]
    fn a_changed_seed_file_names_its_published_editions() {
        // Changing the guide without appending its digest would freeze it on updated installs.
        assert_eq!(
            PUBLISHED_DISCORD_USAGE_GUIDE_DIGESTS.last().copied(),
            Some(sha256_digest(ROOT_DISCORD_USAGE_GUIDE).as_str())
        );
        // An update never replaces these, and every release since 0.7.0 wrote the same bytes.
        // Before changing one, decide how existing installs receive the change.
        for (seed, digest) in [
            (ROOT_RAW_README, USER_070_CODEX_ONBOARDING_RAW_README_DIGEST),
            (ROOT_SCHEMA, USER_070_CODEX_ONBOARDING_SCHEMA_DIGEST),
            (ROOT_WIKI_INDEX, USER_070_CODEX_ONBOARDING_WIKI_INDEX_DIGEST),
            (ROOT_WIKI_LOG, USER_070_CODEX_ONBOARDING_WIKI_LOG_DIGEST),
            (
                ROOT_SUPPRESSION,
                USER_070_CODEX_ONBOARDING_SUPPRESSION_DIGEST,
            ),
        ] {
            assert_eq!(sha256_digest(seed), digest);
        }
    }

    fn prior_published_user_install_updates_without_reinstall(
        version: &str,
        prepare: impl Fn(&Path),
    ) -> tempfile::TempDir {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude", "antigravity"]);
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            seed_historical_09x_user_install(temporary.path(), version, host);
        }
        prepare(temporary.path());

        let manifest_path = temporary.path().join(".hive/install/claude.json");
        let mut manifest: UserOwnershipManifest =
            serde_json::from_slice(&fs::read(&manifest_path).expect("Claude manifest"))
                .expect("Claude manifest JSON");
        let marketplace_path = ".hive/marketplaces/claude/.claude-plugin/marketplace.json";
        let marketplace = render_claude_marketplace_for(version);
        assert_eq!(
            sha256_digest(&marketplace),
            published_claude_marketplace_digest(version),
            "the seed must be the published {version} bytes"
        );
        fs::create_dir_all(
            temporary
                .path()
                .join(marketplace_path)
                .parent()
                .expect("marketplace parent"),
        )
        .expect("marketplace parent");
        fs::write(temporary.path().join(marketplace_path), &marketplace)
            .expect("marketplace bytes");
        manifest.entries.push(UserOwnershipEntry {
            path: marketplace_path.to_owned(),
            digest: sha256_digest(&marketplace),
            executable: false,
            unix_mode: installed_unix_mode(false),
            ownership: "host-adapter-metadata".to_owned(),
        });
        manifest
            .entries
            .sort_by(|left, right| left.path.cmp(&right.path));
        manifest.source_release_digest = source_release_digest_from_entries(&manifest.entries);
        manifest.plan_digest = inventory_digest(
            manifest.host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        fs::write(
            &manifest_path,
            json_line(&manifest).expect("Claude manifest JSON"),
        )
        .expect("Claude manifest");

        let hosts = authenticated_saved_projection_hosts(temporary.path())
            .expect("prior published projections authenticate for update");
        assert_eq!(hosts, ["codex", "claude", "antigravity"]);

        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        for host in [UserHost::Codex, UserHost::Claude] {
            execute(
                UserOperation::Update,
                &args(temporary.path(), host, UserMode::Apply),
                &runner,
            )
            .expect("prior user projection updates without reinstall");
        }
        execute(
            UserOperation::Update,
            &args(temporary.path(), UserHost::Antigravity, UserMode::Apply),
            &AntigravityRunner::new(temporary.path()),
        )
        .expect("prior Antigravity projection updates without reinstall");
        temporary
    }

    fn plugin_file(host: UserHost, relative: &str) -> String {
        match host {
            UserHost::Antigravity => format!("{ANTIGRAVITY_SOURCE_RELATIVE}/{relative}"),
            _ => format!(
                ".hive/marketplaces/{}/plugins/aigent-hive/{relative}",
                host.as_str()
            ),
        }
    }

    fn append(path: &Path, line: &str) -> Vec<u8> {
        let mut bytes = fs::read(path).expect("installed file");
        bytes.extend_from_slice(format!("{line}\n").as_bytes());
        fs::write(path, &bytes).expect("user edit");
        bytes
    }

    fn copy_of(home: &Path, bytes: &[u8]) -> PathBuf {
        let digest = sha256_digest(bytes);
        let name = format!("{}-SKILL.md", &digest["sha256:".len()..][..16]);
        home.join(".hive/backups/user-edits").join(name)
    }

    fn update_every_host(root: &Path) {
        for host in [UserHost::Codex, UserHost::Claude] {
            execute(
                UserOperation::Update,
                &args(root, host, UserMode::Apply),
                &StatefulHostRunner::new(root, HostSabotage::None),
            )
            .unwrap_or_else(|error| panic!("{host:?}: {}", error.message()));
        }
        execute(
            UserOperation::Update,
            &args(root, UserHost::Antigravity, UserMode::Apply),
            &AntigravityRunner::new(root),
        )
        .unwrap_or_else(|error| panic!("Antigravity: {}", error.message()));
    }

    fn installed_0_16_1_everywhere() -> tempfile::TempDir {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "claude", "antigravity"]);
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            seed_historical_09x_user_install(temporary.path(), "0.16.1", host);
        }
        temporary
    }

    /// OV170-309: one Skill of every host was changed. The update finishes for every host, the
    /// user's bytes stay where they are and the files are listed as waiting.
    fn update_after_user_edits(keep_originals: bool) {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let hosts = [UserHost::Codex, UserHost::Claude, UserHost::Antigravity];
        let relative = "skills/product-update/SKILL.md";
        let skill = |host: UserHost| home.join(plugin_file(host, relative));
        let originals = hosts.map(|host| fs::read(skill(host)).expect("installed Skill"));
        if keep_originals {
            // The copy Claude Code made for itself when Hive registered the plugin.
            for (host, bytes) in hosts.iter().zip(&originals) {
                let cache = home.join(format!(
                    ".claude/plugins/cache/aigent-hive/aigent-hive/{}/skills/product-update",
                    host.as_str()
                ));
                fs::create_dir_all(&cache).expect("host cache");
                fs::write(cache.join("SKILL.md"), bytes).expect("host copy");
            }
        }
        let edited =
            hosts.map(|host| append(&skill(host), &format!("my line for {}", host.as_str())));
        assert_eq!(
            authenticated_saved_projection_hosts(home).expect("hosts stay in scope"),
            ["codex", "claude", "antigravity"]
        );
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
        let listed = user_edits::report(&root).expect("listed changes");
        // An interrupted update runs this step again.
        user_edits::settle(home, &root).expect("settle again");
        assert_eq!(user_edits::report(&root), Some(listed));

        // The second round stands for the next `hive update`.
        for _ in 0..2 {
            update_every_host(home);
            user_edits::settle(home, &root).expect("settle after the update");
            assert_eq!(
                authenticated_saved_projection_hosts(home).expect("current hosts"),
                ["codex", "claude", "antigravity"]
            );
            let listed = user_edits::report(&root).expect("waiting changes");
            assert_eq!(
                (&listed["count"], &listed["replaced"]),
                (&json!(3), &json!(0))
            );
            for (host, bytes) in hosts.iter().zip(&edited) {
                assert_eq!(&fs::read(skill(*host)).expect("kept Skill"), bytes);
                let manifest: UserOwnershipManifest = serde_json::from_slice(
                    &fs::read(home.join(format!(".hive/install/{}.json", host.as_str())))
                        .expect("manifest"),
                )
                .expect("manifest JSON");
                assert_eq!(manifest.product_version, env!("CARGO_PKG_VERSION"));
                assert!(!user_edits::has_drift(&root, &manifest), "{host:?}");
                assert!(listed["files"]
                    .as_array()
                    .expect("files")
                    .iter()
                    .any(|file| file["host"] == host.as_str()
                        && file["path"] == plugin_file(*host, relative)));
                assert_eq!(&fs::read(copy_of(home, bytes)).expect("copy"), bytes);
            }
        }
        for bytes in &originals {
            assert!(copy_of(home, bytes).is_file() || !keep_originals);
        }
    }

    #[test]
    fn an_update_keeps_user_edits_in_place_and_finishes_every_host() {
        update_after_user_edits(true);
    }

    #[test]
    fn an_update_finishes_every_host_when_no_original_copy_exists() {
        update_after_user_edits(false);
    }

    /// A change to a file whose Hive content stays the same needs no merge.
    #[test]
    fn a_change_stays_unlisted_while_hive_ships_the_same_content() {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["claude"]);
        let runner = StatefulHostRunner::new(home, HostSabotage::None);
        let update = |operation| {
            execute(
                operation,
                &args(home, UserHost::Claude, UserMode::Apply),
                &runner,
            )
            .expect("apply");
        };
        update(UserOperation::Install);
        let skill = home.join(plugin_file(
            UserHost::Claude,
            "skills/product-update/SKILL.md",
        ));
        let original = fs::read(&skill).expect("Skill");
        let root = open_user_root(home).expect("root");
        for line in ["first", "second"] {
            let edited = append(&skill, line);
            user_edits::settle(home, &root).expect("settle");
            update(UserOperation::Update);
            assert_eq!(fs::read(&skill).expect("kept"), edited);
            assert_eq!(user_edits::report(&root), None);
        }
        // Deleting the changed file, or putting Hive's bytes back, ends the change.
        fs::remove_file(&skill).expect("deletion");
        user_edits::settle(home, &root).expect("settle");
        update(UserOperation::Update);
        assert_eq!(fs::read(&skill).expect("Hive's file"), original);
        append(&skill, "third");
        user_edits::settle(home, &root).expect("settle");
        fs::write(&skill, &original).expect("reverted");
        user_edits::settle(home, &root).expect("settle");
        update(UserOperation::Update);
        assert_eq!(fs::read(&skill).expect("Hive's file"), original);
        let record =
            fs::read_to_string(home.join(".hive/backups/user-edits/record.json")).expect("record");
        assert!(!record.contains("SKILL.md"), "{record}");
    }

    /// The host checks a plugin manifest's version, so Hive's own file is installed there. A
    /// Skill this Hive dropped stays with the user's change.
    #[test]
    fn a_changed_manifest_is_replaced_and_a_changed_retired_skill_stays() {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let manifest = home.join(plugin_file(UserHost::Claude, ".claude-plugin/plugin.json"));
        let mine = append(&manifest, " ");
        let retired = home.join(plugin_file(UserHost::Codex, "skills/usage-guard/SKILL.md"));
        let kept = append(&retired, "my line");
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
        update_every_host(home);
        assert_ne!(fs::read(&manifest).expect("manifest"), mine);
        assert_eq!(fs::read(&retired).expect("retired Skill"), kept);
        let listed = user_edits::report(&root).expect("listed");
        assert_eq!(
            (&listed["count"], &listed["replaced"]),
            (&json!(2), &json!(1))
        );
        update_every_host(home);
        assert_eq!(fs::read(&retired).expect("retired Skill"), kept);
    }

    /// Answers for all three host programs, like a PC that has every app.
    struct EveryHostRunner {
        plugins: StatefulHostRunner,
        antigravity: AntigravityRunner,
        antigravity_asked: Mutex<bool>,
    }

    impl EveryHostRunner {
        fn new(root: &Path) -> Self {
            Self {
                plugins: StatefulHostRunner::new(root, HostSabotage::None),
                antigravity: AntigravityRunner::new(root),
                antigravity_asked: Mutex::new(false),
            }
        }
    }

    impl CommandRunner for EveryHostRunner {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            let antigravity = program == "agy";
            *self.antigravity_asked.lock().expect("asked host") = antigravity;
            if antigravity {
                self.antigravity.qualify(program)
            } else {
                self.plugins.qualify(program)
            }
        }

        fn run(
            &self,
            program: &QualifiedExecutable,
            arguments: &[&str],
            timeout: Duration,
            output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            if *self.antigravity_asked.lock().expect("asked host") {
                self.antigravity
                    .run(program, arguments, timeout, output_limit)
            } else {
                self.plugins.run(program, arguments, timeout, output_limit)
            }
        }
    }

    const EVERY_HOST: [UserHost; 3] = [UserHost::Codex, UserHost::Claude, UserHost::Antigravity];
    const PRODUCT_UPDATE: &str = "skills/product-update/SKILL.md";

    fn record_path(home: &Path, host: UserHost) -> PathBuf {
        home.join(format!(".hive/install/{}.json", host.as_str()))
    }

    /// The ways a record breaks: cut off, not JSON, another schema, one wrong digest, gone.
    const DAMAGES: [&str; 5] = ["cut", "not-json", "schema", "digest", "missing"];

    fn break_record(home: &Path, host: UserHost, damage: &str) {
        let path = record_path(home, host);
        let bytes = fs::read(&path).expect("record");
        let mut record: serde_json::Value = serde_json::from_slice(&bytes).expect("record JSON");
        let broken = match damage {
            "cut" => bytes[..bytes.len() / 2].to_vec(),
            "not-json" => b"{{{ damaged \x00\xff".to_vec(),
            "schema" => {
                record["schema_version"] = json!(99);
                json_line(&record).expect("JSON")
            }
            "digest" => {
                let skill = plugin_file(host, PRODUCT_UPDATE);
                for entry in record["entries"].as_array_mut().expect("entries") {
                    if entry["path"] == skill {
                        entry["digest"] = json!(sha256_digest(b"other"));
                    }
                }
                json_line(&record).expect("JSON")
            }
            _ => return fs::remove_file(&path).expect("remove record"),
        };
        fs::write(&path, broken).expect("break record");
    }

    fn apply_to(
        home: &Path,
        operation: UserOperation,
        hosts: &[UserHost],
        runner: &EveryHostRunner,
    ) -> ActionResult {
        let command = UserCommandArguments {
            hosts: hosts.to_vec(),
            mode: UserMode::Apply,
            user_root: home.canonicalize().expect("canonical root"),
        };
        execute_command(operation, &command, runner)
    }

    fn assert_record_owns(home: &Path, host: UserHost, path: &str, owned: bool) {
        let root = open_user_root(home).expect("root");
        let relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
        let manifest = read_installed_manifest(&root, &relative, host)
            .expect("readable record")
            .expect("record");
        assert_eq!(manifest.product_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(
            manifest.entries.iter().any(|entry| entry.path == path),
            owned,
            "{path}"
        );
        assert_eq!(record_recovery::damage(&root, host), None);
    }

    /// OV170-314: one `hive install --apply` gets out of every kind of damage, for one host and
    /// for all of them together. A changed file and a file of the user keep their bytes.
    fn install_rebuilds_records(broken: &[UserHost]) {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["codex", "claude", "antigravity"]);
        let runner = EveryHostRunner::new(home);
        let installed = apply_to(home, UserOperation::Install, &EVERY_HOST, &runner);
        assert_eq!(installed.exit_code, 0, "{}", installed.message);
        assert_eq!(record_recovery::damaged(home).len(), 0);
        let guide = |host| home.join(plugin_file(host, "skills/user-setup/SKILL.md"));
        let notes = ".hive/marketplaces/codex/my-notes.txt";
        fs::write(home.join(notes), b"my notes").expect("user file");

        let mut edited = Vec::new();
        for damage in DAMAGES {
            edited = broken
                .iter()
                .map(|host| (*host, append(&guide(*host), damage)))
                .collect::<Vec<_>>();
            for host in broken {
                break_record(home, *host, damage);
            }
            let named = record_recovery::damaged(home);
            assert_eq!(
                named.iter().map(|(host, _)| *host).collect::<Vec<_>>(),
                broken.iter().map(|host| host.as_str()).collect::<Vec<_>>()
            );
            assert_eq!(
                authenticated_saved_projection_hosts(home).expect("every host stays in scope"),
                ["codex", "claude", "antigravity"]
            );

            let result = apply_to(home, UserOperation::Install, broken, &runner);
            assert_eq!(result.exit_code, 0, "{damage}: {}", result.message);
            let data = result.data.expect("data");
            let report = data["record_recovery"].as_array().expect("report");
            assert_eq!(report.len(), broken.len(), "{data}");
            for (entry, (host, bytes)) in report.iter().zip(&edited) {
                assert_eq!(entry["host"], host.as_str());
                assert_eq!(entry["kept_as_user_changes"]["count"], 1, "{entry}");
                assert!(entry["recorded_files"].as_u64() > Some(5), "{entry}");
                assert_eq!(entry["backup"].is_null(), damage == "missing");
                if let Some(backup) = entry["backup"].as_str() {
                    assert!(home.join(backup).is_file(), "{backup}");
                }
                assert_eq!(&fs::read(guide(*host)).expect("changed Skill"), bytes);
                assert_record_owns(home, *host, &plugin_file(*host, PRODUCT_UPDATE), true);
            }
            assert_eq!(fs::read(home.join(notes)).expect("user file"), b"my notes");
            if broken.contains(&UserHost::Codex) {
                assert_eq!(report[0]["left_untouched"]["count"], 1);
                assert_record_owns(home, UserHost::Codex, notes, false);
            }
            assert_eq!(record_recovery::damaged(home).len(), 0);
        }

        // The next update has nothing left to rebuild, and the user's version stays.
        let again = apply_to(home, UserOperation::Update, &EVERY_HOST, &runner);
        assert_eq!(again.exit_code, 0, "{}", again.message);
        assert!(again.data.expect("data").get("record_recovery").is_none());
        for (host, bytes) in &edited {
            assert_eq!(&fs::read(guide(*host)).expect("changed Skill"), bytes);
        }
    }

    #[test]
    fn install_rebuilds_a_damaged_codex_record() {
        install_rebuilds_records(&[UserHost::Codex]);
    }

    #[test]
    fn install_rebuilds_a_damaged_claude_record() {
        install_rebuilds_records(&[UserHost::Claude]);
    }

    #[test]
    fn install_rebuilds_a_damaged_antigravity_record() {
        install_rebuilds_records(&[UserHost::Antigravity]);
    }

    #[test]
    fn install_rebuilds_every_damaged_record_at_once() {
        install_rebuilds_records(&EVERY_HOST);
    }

    /// The update completion of a new release: records of 0.16.1 are damaged, no install backup
    /// exists, and the tables of published releases prove Hive's files.
    #[test]
    fn an_update_rebuilds_damaged_records_of_an_older_release() {
        for damage in ["cut", "missing"] {
            let temporary = installed_0_16_1_everywhere();
            let home = temporary.path();
            let retired = plugin_file(UserHost::Codex, "skills/usage-guard/SKILL.md");
            assert!(home.join(&retired).is_file());
            let skill = |host| home.join(plugin_file(host, PRODUCT_UPDATE));
            let edited = EVERY_HOST.map(|host| append(&skill(host), "my line"));
            for host in EVERY_HOST {
                break_record(home, host, damage);
                assert_eq!(
                    pending_host::was_installed(home, selected_host(host)),
                    damage != "missing"
                );
            }
            let root = open_user_root(home).expect("root");
            let recovered = user_edits::settle(home, &root).expect("settle").recovered;
            let report = record_recovery::report(&recovered);
            assert_eq!(report.as_array().expect("report").len(), 3);
            for entry in report.as_array().expect("report") {
                assert_eq!(entry["kept_as_user_changes"]["count"], 1, "{entry}");
                assert_eq!(entry["left_untouched"]["count"], 0, "{entry}");
            }
            let text = record_recovery::sentence(&recovered, true);
            assert!(text.contains("codex, claude, antigravity"), "{text}");
            // A run that stops here and starts again rebuilds nothing twice.
            let again = user_edits::settle(home, &root).expect("again");
            assert!(again.recovered.is_empty());
            update_every_host(home);
            for (host, bytes) in EVERY_HOST.into_iter().zip(&edited) {
                assert_eq!(&fs::read(skill(host)).expect("kept Skill"), bytes);
                assert_record_owns(home, host, &plugin_file(host, PRODUCT_UPDATE), true);
            }
            assert!(
                !home.join(&retired).exists(),
                "a proven old file is retired"
            );
            assert_eq!(user_edits::report(&root).expect("waiting")["count"], 3);
        }
    }

    /// Bytes this program and the published tables do not know (an earlier numbered test) are
    /// Hive's only when an install backup names them.
    #[test]
    fn an_install_backup_proves_the_files_of_an_earlier_test_build() {
        for proven in [true, false] {
            let temporary = tempdir().expect("tempdir");
            let home = temporary.path();
            write_operational_setup(home, &["claude"]);
            let runner = EveryHostRunner::new(home);
            let hosts = [UserHost::Claude];
            let installed = apply_to(home, UserOperation::Install, &hosts, &runner);
            assert_eq!(installed.exit_code, 0, "{}", installed.message);
            let relative = plugin_file(UserHost::Claude, PRODUCT_UPDATE);
            let shipped = fs::read(home.join(&relative)).expect("shipped");
            let old = append(&home.join(&relative), "a line of an earlier test build");
            if proven {
                let folder = home.join(".hive/backups/user-install/claude");
                let backup = fs::read_dir(folder)
                    .expect("backups")
                    .next()
                    .expect("one backup")
                    .expect("entry")
                    .path()
                    .join("manifest.json");
                let text = fs::read_to_string(&backup).expect("backup manifest");
                let changed = text.replace(&sha256_digest(&shipped), &sha256_digest(&old));
                assert_ne!(text, changed);
                fs::write(&backup, changed).expect("backup of the earlier build");
            }
            break_record(home, UserHost::Claude, "cut");
            let result = apply_to(home, UserOperation::Install, &hosts, &runner);
            assert_eq!(result.exit_code, 0, "{}", result.message);
            let now = fs::read(home.join(&relative)).expect("Skill");
            assert_eq!(now, if proven { shipped } else { old });
            let report = &result.data.expect("data")["record_recovery"][0];
            assert_eq!(
                report["kept_as_user_changes"]["count"],
                i32::from(!proven),
                "{report}"
            );
        }
    }

    /// OV170-410: the hosts share most content. When the list is rebuilt, the saved original of
    /// one host's change never makes another host's untouched file the user's.
    #[test]
    fn a_rebuilt_list_never_names_an_untouched_file() {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["codex", "claude", "antigravity"]);
        let runner = EveryHostRunner::new(home);
        apply_to(home, UserOperation::Install, &EVERY_HOST, &runner);
        let skill = |host| home.join(plugin_file(host, PRODUCT_UPDATE));
        let shipped = fs::read(skill(UserHost::Codex)).expect("shipped");
        // As if an earlier numbered test had installed other content, which no table lists.
        let old = [shipped.as_slice(), b"a line of an earlier test build\n"].concat();
        for host in EVERY_HOST {
            assert_eq!(fs::read(skill(host)).expect("Skill"), shipped);
            fs::write(skill(host), &old).expect("old content");
            let folder = home.join(format!(".hive/backups/user-install/{}", host.as_str()));
            for backup in fs::read_dir(folder).expect("backups").flatten() {
                let path = backup.path().join("manifest.json");
                let text = fs::read_to_string(&path).expect("backup manifest");
                let text = text.replace(&sha256_digest(&shipped), &sha256_digest(&old));
                fs::write(&path, text).expect("backup of the earlier build");
            }
            let root = open_user_root(home).expect("root");
            let relative = PathBuf::from(format!(".hive/install/{}.json", host.as_str()));
            let mut record = read_installed_manifest(&root, &relative, host)
                .expect("readable record")
                .expect("record");
            for entry in &mut record.entries {
                if entry.path == plugin_file(host, PRODUCT_UPDATE) {
                    entry.digest = sha256_digest(&old);
                }
            }
            record.plan_digest = user_edits::plan_digest(&record);
            fs::write(home.join(relative), json_line(&record).expect("JSON")).expect("record");
        }
        let mine = append(&skill(UserHost::Codex), "mine");
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("list the change");
        fs::write(home.join(user_edits::RECORD), b"{{{ damaged").expect("damaged list");
        user_edits::list_repair::heal(home, &root)
            .expect("rebuild")
            .expect("a damaged list");
        let listed = user_edits::report(&root).expect("waiting changes");
        assert_eq!(listed["count"], 1, "{listed}");
        assert_eq!(listed["files"][0]["host"], "codex", "{listed}");
        assert_eq!(fs::read(skill(UserHost::Codex)).expect("Skill"), mine);
    }

    /// A write that stopped half-way leaves the old record in a claim folder and none in place.
    #[test]
    fn a_record_write_that_was_cut_off_is_finished_by_the_next_install() {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["codex"]);
        let runner = EveryHostRunner::new(home);
        let hosts = [UserHost::Codex];
        apply_to(home, UserOperation::Install, &hosts, &runner);
        let record = record_path(home, UserHost::Codex);
        let claim = home
            .join(".hive/install")
            .join(claim_name(Path::new(".hive/install/codex.json")));
        // Cut off before the new record was in place, and after it.
        for in_place in [false, true] {
            fs::create_dir(&claim).expect("claim");
            fs::copy(&record, claim.join("claimed.bin")).expect("claimed record");
            if !in_place {
                fs::remove_file(&record).expect("no record in place");
            }
            let result = apply_to(home, UserOperation::Install, &hosts, &runner);
            assert_eq!(result.exit_code, 0, "{}", result.message);
            assert!(!claim.exists());
            let report = result.data.expect("data")["record_recovery"][0].clone();
            assert_eq!(report["reason"], "unfinished-write");
            let backup = home.join(report["backup"].as_str().expect("backup"));
            assert_eq!(backup.join("claimed.bin").is_file(), !in_place);
            assert_record_owns(
                home,
                UserHost::Codex,
                &plugin_file(UserHost::Codex, PRODUCT_UPDATE),
                true,
            );
        }
    }

    /// A dry run only announces the rebuild; a record of a newer Hive is not damage.
    #[test]
    fn a_dry_run_keeps_the_damaged_record_and_a_newer_record_is_refused() {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["codex"]);
        let runner = EveryHostRunner::new(home);
        apply_to(home, UserOperation::Install, &[UserHost::Codex], &runner);
        let path = record_path(home, UserHost::Codex);
        let good = fs::read(&path).expect("record");
        break_record(home, UserHost::Codex, "cut");
        let broken = fs::read(&path).expect("broken record");
        let preview = execute(
            UserOperation::Install,
            &args(home, UserHost::Codex, UserMode::DryRun),
            &runner,
        )
        .expect("preview");
        assert_eq!(
            preview.code,
            "hive.user-install-dry-run-record-recovery-planned"
        );
        assert_eq!(fs::read(&path).expect("record"), broken);
        let line = |korean, agent| {
            record_recovery::notice(home, &record_recovery::damaged(home), korean, agent)
                .expect("notice")
        };
        assert!(line(true, true).contains("hive install --scope user --hosts codex --apply"));
        assert!(line(true, true).contains("사용자에게 실행을 부탁하지 마세요"));
        assert!(!line(true, false).contains("hive install"));
        // OV170-410: the text of `hive doctor` keeps the command for an agent.
        let text =
            record_recovery::doctor_notice(home, &record_recovery::damaged(home), true, false)
                .expect("notice");
        assert!(text.starts_with(&line(true, false)), "{text}");
        assert!(text.contains("hive install --scope user --hosts codex --apply"));
        assert!(user_edits::repair::next_line(home, true).contains("hive update repair"));
        assert!(pending_host::notice(home, true)
            .is_some_and(|notice| notice.contains(&line(true, true))));

        let mut newer: serde_json::Value = serde_json::from_slice(&good).expect("JSON");
        newer["product_version"] = json!("99.0.0");
        newer["schema_version"] = json!(2);
        let newer = json_line(&newer).expect("JSON");
        fs::write(&path, &newer).expect("newer record");
        assert_eq!(record_recovery::damaged(home).len(), 0);
        let refused = apply_to(home, UserOperation::Install, &[UserHost::Codex], &runner);
        assert_eq!(refused.exit_code, 3, "{}", refused.message);
        assert_eq!(fs::read(&path).expect("record"), newer);
    }

    fn install_for_repair(home: &Path, host: UserHost) -> Result<(), String> {
        let arguments = args(home, host, UserMode::Apply);
        if host == UserHost::Antigravity {
            execute(
                UserOperation::Install,
                &arguments,
                &AntigravityRunner::new(home),
            )
        } else {
            let runner = StatefulHostRunner::new(home, HostSabotage::None);
            execute(UserOperation::Install, &arguments, &runner)
        }
        .map(|_| ())
        .map_err(|error| error.message().to_owned())
    }

    /// OV170-309: an agent reads three versions per file and hands back the merged text. Wrong
    /// decisions and a failed host change nothing; a finished merge stays through later updates.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn an_agent_merges_new_hive_content_into_changed_files() {
        use user_edits::repair;
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let hosts = [UserHost::Codex, UserHost::Claude, UserHost::Antigravity];
        let relative = "skills/product-update/SKILL.md";
        for host in hosts {
            let skill = home.join(plugin_file(host, relative));
            // The copy a host made for itself is where the original comes from.
            let cache = home.join(format!(
                ".codex/plugins/cache/aigent-hive/aigent-hive/{}/{relative}",
                host.as_str()
            ));
            fs::create_dir_all(cache.parent().unwrap()).expect("host cache");
            fs::copy(&skill, cache).expect("host copy");
            append(&skill, "my line");
        }
        let retired = home.join(plugin_file(UserHost::Codex, "skills/usage-guard/SKILL.md"));
        let kept = append(&retired, "my line");
        let dropped = home.join(plugin_file(UserHost::Claude, "skills/usage-guard/SKILL.md"));
        append(&dropped, "my line");
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
        update_every_host(home);

        let line = repair::agent_line(home, true);
        assert!(line.contains("hive update repair --user-root"), "{line}");
        assert!(line.contains("사용자에게 실행을 부탁하지 마세요"));
        assert!(!repair::person_line(true).contains("hive update repair"));
        assert!(pending_host::notice(home, true).is_some_and(|notice| notice.contains(&line)));

        let decide = |id: &str, files: &serde_json::Value| {
            serde_json::from_value::<repair::Decisions>(json!({"repair_id": id, "files": files}))
                .expect("decisions")
        };
        let inspection = repair::inspect(home).expect("inspection");
        let needed = repair::materials(&inspection).expect("materials");
        assert_eq!(needed.code, "hive.update-repair-needed");
        let data = needed.data.expect("data");
        let files = data["files"].as_array().expect("files");
        assert_eq!(files.len(), 5);
        let id = data["repair_id"].as_str().expect("repair_id");
        let read = |copy: &serde_json::Value| {
            fs::read_to_string(home.join(copy["file"].as_str().expect("file"))).expect("copy")
        };
        let mut decisions = Vec::new();
        for file in files {
            let path = file["path"].as_str().expect("path");
            if path.contains("usage-guard") {
                assert!(file["incoming"].is_null());
                let take = if path.contains("codex") {
                    "current"
                } else {
                    "incoming"
                };
                decisions.push(json!({"path": path, "take": take}));
                continue;
            }
            assert!(!read(&file["before"]).contains("my line"));
            assert!(read(&file["current"]).ends_with("my line\n"));
            let merged = format!("{}my line\n", read(&file["incoming"]));
            decisions.push(json!({"path": path, "take": "merged", "content": merged}));
        }
        let decisions = json!(decisions);
        let apply = |_: &repair::Inspection, host| install_for_repair(home, host);
        let codex_before = fs::read(home.join(plugin_file(UserHost::Codex, relative))).unwrap();
        let mut short = decisions.clone();
        short.as_array_mut().unwrap().pop();
        let mut renamed = decisions.clone();
        for file in renamed.as_array_mut().unwrap() {
            if file["take"] == "merged" {
                file["content"] = json!("no header\n");
            }
        }
        for (id, files, problem) in [
            ("sha256:old", &decisions, "stale-repair-id"),
            (id, &short, "missing"),
            (id, &renamed, "skill-name-changed"),
        ] {
            let refused = repair::finish(&inspection, decide(id, files), &apply).expect("refused");
            assert_eq!(refused.code, "hive.update-repair-refused");
            assert_eq!(refused.data.unwrap()["problems"][0]["problem"], problem);
        }
        let failed = repair::finish(&inspection, decide(id, &decisions), &|_, _| {
            Err("host is busy".to_owned())
        })
        .expect("failed result");
        assert_eq!(
            (failed.exit_code, failed.code),
            (5, "hive.update-repair-failed")
        );
        assert_eq!(
            user_edits::report(&root).expect("still waiting")["count"],
            5
        );
        assert_eq!(
            fs::read(home.join(plugin_file(UserHost::Codex, relative))).unwrap(),
            codex_before
        );

        let done = repair::finish(&inspection, decide(id, &decisions), &apply).expect("finish");
        assert_eq!(done.code, "hive.update-repaired", "{}", done.message);
        drop(inspection);
        for _ in 0..2 {
            assert_eq!(user_edits::report(&root), None);
            for decision in decisions.as_array().unwrap() {
                if decision["take"] == "merged" {
                    let path = home.join(decision["path"].as_str().unwrap());
                    assert_eq!(
                        fs::read_to_string(path).expect("merged"),
                        decision["content"].as_str().unwrap()
                    );
                }
            }
            assert_eq!(fs::read(&retired).expect("kept Skill"), kept);
            assert!(!dropped.exists());
            update_every_host(home);
        }
        let inspection = repair::inspect(home).expect("inspection");
        let nothing = repair::materials(&inspection).expect("nothing left");
        assert_eq!(
            (nothing.exit_code, nothing.code),
            (0, "hive.update-repair-none")
        );
    }

    /// Antigravity loads its own copy of the plugin, so a user may change that one.
    #[test]
    fn a_change_in_the_copy_antigravity_loads_is_kept() {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        update_every_host(home);
        let relative = "skills/product-update/SKILL.md";
        let stage = home.join(ANTIGRAVITY_STAGE_RELATIVE).join(relative);
        let original = fs::read(&stage).expect("loaded copy");
        let edited = append(&stage, "my line");
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
        update_every_host(home);
        assert_eq!(fs::read(&stage).expect("loaded copy"), edited);
        assert_eq!(
            fs::read(home.join(plugin_file(UserHost::Antigravity, relative))).expect("source"),
            edited
        );
        // Hive ships the same content as before, so nothing waits.
        assert_eq!(user_edits::report(&root), None);
        // Hive's own content put back in the copy ends the change in both places.
        fs::write(&stage, &original).expect("reverted");
        user_edits::settle(home, &root).expect("settle");
        update_every_host(home);
        for file in [
            stage,
            home.join(plugin_file(UserHost::Antigravity, relative)),
        ] {
            assert_eq!(fs::read(file).expect("Hive's file"), original);
        }
    }

    /// What Claude Code and Codex do when Hive registers its plugin: drop their copy of that
    /// version and copy the plugin folder again. Returns the copy.
    fn host_copies_plugin(home: &Path, host: UserHost, version: &str) -> PathBuf {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir_all(to).expect("copy folder");
            for entry in fs::read_dir(from).expect("plugin folder") {
                let entry = entry.expect("entry");
                let target = to.join(entry.file_name());
                if entry.path().is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    fs::copy(entry.path(), target).expect("copy file");
                }
            }
        }
        let cache = home.join(format!(
            ".{}/plugins/cache/aigent-hive/aigent-hive/{version}",
            host.as_str()
        ));
        if cache.exists() {
            fs::remove_dir_all(&cache).expect("old copy");
        }
        copy(&home.join(plugin_file(host, "")), &cache);
        cache
    }

    const CACHE_HOSTS: [UserHost; 2] = [UserHost::Codex, UserHost::Claude];

    /// OV170-315: Claude Code and Codex load their own copy, so a user changes that one. The
    /// update puts the change into the plugin folder, and the host's next copy holds it.
    #[test]
    fn an_update_keeps_a_change_made_in_the_copy_a_host_loads() {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let relative = PRODUCT_UPDATE;
        let untouched = "skills/user-setup/SKILL.md";
        let caches = CACHE_HOSTS.map(|host| host_copies_plugin(home, host, "0.16.1"));
        let edited = [0, 1].map(|index| append(&caches[index].join(relative), "my line"));
        let root = open_user_root(home).expect("root");
        let before = CACHE_HOSTS.map(|host| {
            let record = fs::read(record_path(home, host)).expect("record");
            let skill = fs::read(home.join(plugin_file(host, relative))).expect("source");
            (record, skill)
        });
        user_edits::settle(home, &root).expect("settle");
        let listed = user_edits::report(&root).expect("listed");
        // A run that stopped after listing the change, before the plugin folder held it.
        for (host, (record, skill)) in CACHE_HOSTS.iter().zip(&before) {
            fs::write(record_path(home, *host), record).expect("old record");
            fs::write(home.join(plugin_file(*host, relative)), skill).expect("old source");
        }
        user_edits::settle(home, &root).expect("settle again");
        assert_eq!(user_edits::report(&root), Some(listed));

        for _ in 0..2 {
            update_every_host(home);
            for (host, bytes) in CACHE_HOSTS.iter().zip(&edited) {
                let current = host_copies_plugin(home, *host, env!("CARGO_PKG_VERSION"));
                assert_eq!(&fs::read(current.join(relative)).expect("kept"), bytes);
                assert_ne!(
                    fs::read(current.join(untouched)).expect("updated"),
                    fs::read(home.join(format!(
                        ".{}/plugins/cache/aigent-hive/aigent-hive/0.16.1/{untouched}",
                        host.as_str()
                    )))
                    .expect("old copy")
                );
                assert_eq!(&fs::read(copy_of(home, bytes)).expect("saved"), bytes);
            }
            let listed = user_edits::report(&root).expect("waits to be merged");
            assert_eq!(
                (&listed["count"], &listed["replaced"]),
                (&json!(2), &json!(0))
            );
            user_edits::settle(home, &root).expect("settle after the update");
        }
    }

    /// OV170-315: a session start saves the change while Hive's content is the same, so the
    /// host's own reinstall keeps it and nothing waits to be merged.
    #[test]
    fn a_session_start_saves_a_change_in_the_copy_a_host_loads() {
        for host in CACHE_HOSTS {
            let temporary = tempdir().expect("tempdir");
            let home = temporary.path();
            write_operational_setup(home, &[host.as_str()]);
            let runner = StatefulHostRunner::new(home, HostSabotage::None);
            let apply = |operation| {
                execute(operation, &args(home, host, UserMode::Apply), &runner).expect("apply")
            };
            apply(UserOperation::Install);
            let root = open_user_root(home).expect("root");
            let version = env!("CARGO_PKG_VERSION");
            let cache = host_copies_plugin(home, host, version);
            let record = fs::read(record_path(home, host)).expect("record");
            user_edits::host_copies::keep_at_session_start(home);
            assert_eq!(
                fs::read(record_path(home, host)).expect("record"),
                record,
                "an unchanged copy writes nothing"
            );
            for line in ["first", "second"] {
                let edited = append(&cache.join(PRODUCT_UPDATE), line);
                user_edits::host_copies::keep_at_session_start(home);
                assert_eq!(user_edits::report(&root), None);
                host_copies_plugin(home, host, version);
                assert_eq!(fs::read(cache.join(PRODUCT_UPDATE)).expect("kept"), edited);
                apply(UserOperation::Update);
                assert_eq!(user_edits::report(&root), None);
            }
            // A manifest the host could not load from the plugin folder waits for an install.
            let manifest = plugin_file(host, ".codex-plugin/plugin.json");
            let source = fs::read(home.join(&manifest)).expect("manifest");
            fs::write(cache.join(".codex-plugin/plugin.json"), b"{ broken").expect("break");
            user_edits::host_copies::keep_at_session_start(home);
            assert_eq!(fs::read(home.join(&manifest)).expect("manifest"), source);
        }
    }

    /// Opens a file like an app that refuses every other access while it runs.
    #[cfg(windows)]
    fn hold(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .expect("hold the file")
    }

    /// OV170-340: an open app holds back its own host only, a session start stays quiet, and the
    /// change made in the held copy is saved once the app is closed.
    #[cfg(windows)]
    #[test]
    fn a_held_host_copy_never_stops_the_other_hosts() {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["codex", "claude"]);
        let root = open_user_root(home).expect("root");
        let edited = CACHE_HOSTS.map(|host| {
            let runner = StatefulHostRunner::new(home, HostSabotage::None);
            let apply = args(home, host, UserMode::Apply);
            execute(UserOperation::Install, &apply, &runner).expect("install");
            let cache = host_copies_plugin(home, host, env!("CARGO_PKG_VERSION"));
            append(&cache.join(PRODUCT_UPDATE), "my line")
        });
        let source = |host| fs::read(home.join(plugin_file(host, PRODUCT_UPDATE))).expect("source");
        let cache = home.join(format!(
            ".claude/plugins/cache/aigent-hive/aigent-hive/{}",
            env!("CARGO_PKG_VERSION")
        ));
        for name in [PRODUCT_UPDATE, ".claude-plugin/plugin.json"] {
            let held = hold(&cache.join(name));
            user_edits::host_copies::keep_at_session_start(home);
            let settled = user_edits::settle(home, &root).expect("the run goes on");
            assert_eq!(
                settled.held,
                [crate::user_setup::SelectedHost::Claude],
                "{name}"
            );
            assert_eq!(source(UserHost::Codex), edited[0], "{name}");
            assert_ne!(source(UserHost::Claude), edited[1], "{name}");
            drop(held);
        }
        let settled = user_edits::settle(home, &root).expect("settle");
        assert_eq!(settled.held, []);
        assert_eq!(source(UserHost::Claude), edited[1]);

        // OV170-338: a skipped copy is not noted as settled, so what the user did in it while
        // the app was open still counts afterwards, also going back to Hive's own content.
        let noted = || fs::read(home.join(user_edits::host_copies::SEEN)).expect("noted copies");
        let before = noted();
        let shipped = edited[1]
            .strip_suffix(b"my line\n")
            .expect("Hive's own content")
            .to_vec();
        for bytes in [&shipped, &edited[1]] {
            fs::write(cache.join(PRODUCT_UPDATE), bytes).expect("the user's change");
            for name in [PRODUCT_UPDATE, ".claude-plugin/plugin.json"] {
                let known = noted();
                let held = hold(&cache.join(name));
                let settled = user_edits::settle(home, &root).expect("the run goes on");
                assert_eq!(settled.held, [crate::user_setup::SelectedHost::Claude]);
                assert_eq!(noted(), known, "{name}");
                drop(held);
            }
            user_edits::settle(home, &root).expect("settle");
            assert_eq!(&source(UserHost::Claude), bytes);
        }
        assert_eq!(noted(), before);
    }

    /// OV170-340: an install that was cut off keeps its transaction while the app is open, and
    /// the first install after it was closed finishes it.
    #[cfg(windows)]
    #[test]
    fn a_held_host_with_an_open_transaction_waits_for_the_app_to_close() {
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        write_operational_setup(home, &["antigravity"]);
        let runner = AntigravityRunner::new(home);
        let install = args(home, UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("install");
        *runner.deny_install.lock().expect("deny install") = true;
        execute(UserOperation::Update, &install, &runner)
            .err()
            .expect("the host refuses the refresh");
        *runner.deny_install.lock().expect("deny install") = false;
        assert!(has_open_transaction(&install).expect("transaction"));

        let run = |mode| {
            let command = UserCommandArguments {
                hosts: vec![UserHost::Antigravity],
                mode,
                user_root: home.to_path_buf(),
            };
            execute_command(UserOperation::Install, &command, &runner)
        };
        let held = hold(&home.join(ANTIGRAVITY_STAGE_RELATIVE).join(PRODUCT_UPDATE));
        for mode in [UserMode::Apply, UserMode::Recover] {
            let result = run(mode);
            assert_eq!(result.exit_code, 0, "{}", result.message);
            assert_eq!(
                pending_host::pending(home),
                [(
                    crate::user_setup::SelectedHost::Antigravity,
                    crate::user_setup::HOST_FOLDER_LOCKED.to_owned()
                )]
            );
            assert!(has_open_transaction(&install).expect("transaction"));
        }
        drop(held);
        let result = run(UserMode::Apply);
        assert_eq!(result.exit_code, 0, "{}", result.message);
        assert_eq!(pending_host::pending(home), []);
        assert!(!has_open_transaction(&install).expect("transaction"));
    }

    /// OV170-340: "Access is denied" counts as an open app only while a file really is open.
    #[test]
    fn a_missing_permission_is_not_an_open_app() {
        use crate::user_setup::SelectedHost::{Antigravity, Claude};
        let temporary = tempdir().expect("tempdir");
        let home = temporary.path();
        let file = home.join(ANTIGRAVITY_STAGE_RELATIVE).join(PRODUCT_UPDATE);
        fs::create_dir_all(file.parent().expect("folder")).expect("stage");
        fs::write(&file, b"skill").expect("file");
        let denied = "cannot rename: Access is denied. (os error 5)";
        assert!(pending_host::held_by_app(
            home,
            Claude,
            "in use (os error 32)"
        ));
        assert!(!pending_host::held_by_app(
            home,
            Antigravity,
            "gone (os error 2)"
        ));
        assert!(!pending_host::held_by_app(home, Antigravity, denied));
        #[cfg(windows)]
        {
            let held = hold(&file);
            assert!(pending_host::held_by_app(home, Antigravity, denied));
            assert!(!pending_host::held_by_app(home, Claude, denied));
            drop(held);
        }
    }

    /// OV170-315: a copy that is only old is not a change, and never undoes a newer one.
    #[test]
    fn an_old_host_copy_is_not_a_change() {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        for host in CACHE_HOSTS {
            host_copies_plugin(home, host, "0.16.1");
        }
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
        assert_eq!(user_edits::report(&root), None);
        update_every_host(home);
        user_edits::settle(home, &root).expect("only old copies");
        assert_eq!(user_edits::report(&root), None);

        // The host did not copy again after either change of the plugin folder.
        let skill = home.join(plugin_file(UserHost::Claude, PRODUCT_UPDATE));
        host_copies_plugin(home, UserHost::Claude, env!("CARGO_PKG_VERSION"));
        for line in ["first", "second"] {
            let edited = append(&skill, line);
            for _ in 0..2 {
                user_edits::settle(home, &root).expect("settle");
                assert_eq!(fs::read(&skill).expect("newest change"), edited);
            }
            if line == "first" {
                host_copies_plugin(home, UserHost::Claude, env!("CARGO_PKG_VERSION"));
            }
        }
    }

    /// OV170-338: what the host's copy holds now is the user's latest wish, also when the user
    /// had it before: Hive's own content ends the change, an earlier version is the change.
    #[test]
    fn a_change_taken_back_in_the_copy_a_host_loads_stays_taken_back() {
        #[derive(Clone, Copy, Debug)]
        enum Saved {
            SessionStart,
            Update,
        }
        for host in CACHE_HOSTS {
            for saved in [Saved::SessionStart, Saved::Update] {
                let temporary = tempdir().expect("tempdir");
                let home = temporary.path();
                write_operational_setup(home, &[host.as_str()]);
                let runner = StatefulHostRunner::new(home, HostSabotage::None);
                let update = |operation| {
                    let root = open_user_root(home).expect("root");
                    user_edits::settle(home, &root).expect("settle");
                    execute(operation, &args(home, host, UserMode::Apply), &runner).expect("apply");
                    host_copies_plugin(home, host, env!("CARGO_PKG_VERSION"))
                };
                let cache = update(UserOperation::Install).join(PRODUCT_UPDATE);
                let source = home.join(plugin_file(host, PRODUCT_UPDATE));
                let original = fs::read(&source).expect("Hive's content");
                let text = |line: &str| [&original[..], line.as_bytes()].concat();
                let (a, b) = (text("A\n"), text("B\n"));
                for (step, bytes) in [&a, &b, &a, &b, &original, &a, &original, &b, &a]
                    .into_iter()
                    .enumerate()
                {
                    fs::write(&cache, bytes).expect("the user's change");
                    for _ in 0..2 {
                        match saved {
                            // The host keeps its own copy until Hive registers again.
                            Saved::SessionStart => {
                                user_edits::host_copies::keep_at_session_start(home);
                            }
                            Saved::Update => {
                                update(UserOperation::Update);
                            }
                        }
                        let found = fs::read(&source).expect("source");
                        assert!(found == *bytes, "{host:?} {saved:?} step {step}");
                    }
                    let listed: serde_json::Value = serde_json::from_slice(
                        &fs::read(home.join(user_edits::RECORD)).expect("list"),
                    )
                    .expect("JSON");
                    assert_eq!(
                        listed["files"].as_array().expect("files").len(),
                        usize::from(*bytes != original),
                        "{host:?} {saved:?} step {step}"
                    );
                }
                assert_eq!(
                    user_edits::report(&open_user_root(home).expect("root")),
                    None
                );
            }
        }
    }

    /// OV170-338: a change taken back in the plugin folder is not undone by the host's old copy,
    /// and once the host copied again, its copy counts again.
    #[test]
    fn an_old_host_copy_does_not_bring_a_removed_change_back() {
        for host in CACHE_HOSTS {
            let temporary = tempdir().expect("tempdir");
            let home = temporary.path();
            write_operational_setup(home, &[host.as_str()]);
            let runner = StatefulHostRunner::new(home, HostSabotage::None);
            execute(
                UserOperation::Install,
                &args(home, host, UserMode::Apply),
                &runner,
            )
            .expect("install");
            let version = env!("CARGO_PKG_VERSION");
            let source = home.join(plugin_file(host, PRODUCT_UPDATE));
            let original = fs::read(&source).expect("Hive's content");
            let root = open_user_root(home).expect("root");
            let settled = |expected: &[u8], step: &str| {
                for _ in 0..2 {
                    user_edits::settle(home, &root).expect("settle");
                    user_edits::host_copies::keep_at_session_start(home);
                    let found = fs::read(&source).expect("source");
                    assert!(found == expected, "{host:?} {step}");
                }
            };
            let a = append(&source, "A");
            settled(&a, "changed");
            let cache = host_copies_plugin(home, host, version).join(PRODUCT_UPDATE);
            settled(&a, "copied");
            fs::write(&source, &original).expect("taken back in the plugin folder");
            settled(&original, "taken back");
            let b = append(&source, "B");
            settled(&b, "changed again");
            host_copies_plugin(home, host, version);
            user_edits::host_copies::keep_at_session_start(home);
            fs::write(&cache, &a).expect("the user's earlier version");
            settled(&a, "earlier version in the copy");
            // An install notes the host's new copy too, before any session starts.
            let c = append(&source, "C");
            user_edits::settle(home, &root).expect("settle");
            host_copies_plugin(home, host, version);
            execute(
                UserOperation::Update,
                &args(home, host, UserMode::Apply),
                &runner,
            )
            .expect("update");
            assert!(fs::read(&source).expect("source") == c);
            fs::write(&cache, &a).expect("the user's earlier version");
            settled(&a, "earlier version after an update");
            assert_eq!(user_edits::report(&root), None);
        }
    }

    /// OV170-315 with OV170-328: an update dies at any file operation on one Skill, with and
    /// without its journal left. The old copy the host still loads is no change of the user; a
    /// change the user makes in it before the next update stays and waits to be merged.
    fn interrupted_update_with_a_host_copy(host: UserHost, journal_lost: bool) {
        let installed = || {
            let temporary = tempdir().expect("tempdir");
            write_operational_setup(temporary.path(), &[host.as_str()]);
            seed_historical_09x_user_install(temporary.path(), "0.16.1", host);
            let cache = host_copies_plugin(temporary.path(), host, "0.16.1");
            (temporary, cache)
        };
        let update = |home: &Path| {
            let root = open_user_root(home).expect("root");
            user_edits::settle(home, &root).expect("settle");
            execute(
                UserOperation::Update,
                &args(home, host, UserMode::Apply),
                &StatefulHostRunner::new(home, HostSabotage::None),
            )
            .unwrap_or_else(|error| panic!("{host:?}: {}", error.message()));
        };
        let path = plugin_file(host, PRODUCT_UPDATE);
        let (clean, _) = installed();
        update(clean.path());
        let shipped = fs::read(clean.path().join(&path)).expect("new Skill");
        let mut stops = 0;
        for stop in 1.. {
            for edits in [false, true] {
                let (temporary, cache) = installed();
                let home = temporary.path();
                claim_recovery::stop_at(Some((&path, stop)));
                let killed = std::panic::catch_unwind(|| update(home)).is_err();
                claim_recovery::stop_at(None);
                if !killed {
                    assert!(stops > 3, "{host:?}: {stops} stops");
                    return;
                }
                stops = stop;
                if journal_lost {
                    let _ = fs::remove_dir_all(home.join(".hive/install-transactions"));
                    let _ = fs::remove_dir_all(home.join(".hive/backups/user-install"));
                }
                let expected = if edits {
                    append(&cache.join(PRODUCT_UPDATE), "my line")
                } else {
                    shipped.clone()
                };
                let root = open_user_root(home).expect("root");
                // A session starts first and leaves the interrupted install to the update.
                user_edits::host_copies::keep_at_session_start(home);
                for round in ["next", "one more"] {
                    update(home);
                    assert!(
                        fs::read(home.join(&path)).expect("Skill") == expected,
                        "{host:?} stop {stop}, edits {edits}, {round}"
                    );
                    let count = user_edits::report(&root).map(|report| report["count"].clone());
                    assert_eq!(
                        count,
                        edits.then(|| json!(1)),
                        "{host:?} stop {stop}, edits {edits}, {round}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_claude_copy_survives_an_interrupted_update() {
        interrupted_update_with_a_host_copy(UserHost::Claude, false);
    }

    #[test]
    fn a_claude_copy_survives_an_interrupted_update_without_a_journal() {
        interrupted_update_with_a_host_copy(UserHost::Claude, true);
    }

    #[test]
    fn a_codex_copy_survives_an_interrupted_update() {
        interrupted_update_with_a_host_copy(UserHost::Codex, false);
    }

    #[test]
    fn a_codex_copy_survives_an_interrupted_update_without_a_journal() {
        interrupted_update_with_a_host_copy(UserHost::Codex, true);
    }

    /// OV170-315: the plugin folder and the host's copy were changed differently. Neither is
    /// dropped: the agent gets both, and one decision settles them.
    #[test]
    fn two_different_changes_of_one_file_both_wait() {
        use user_edits::repair;
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let hosts = [UserHost::Codex, UserHost::Claude, UserHost::Antigravity];
        update_every_host(home);
        let mut second = Vec::new();
        for host in hosts {
            let copy = if host == UserHost::Antigravity {
                home.join(ANTIGRAVITY_STAGE_RELATIVE)
            } else {
                host_copies_plugin(home, host, env!("CARGO_PKG_VERSION"))
            };
            append(&home.join(plugin_file(host, PRODUCT_UPDATE)), "one");
            second.push(append(&copy.join(PRODUCT_UPDATE), "two"));
        }
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("settle");
        update_every_host(home);
        user_edits::settle(home, &root).expect("settle again");
        assert_eq!(user_edits::report(&root).expect("waiting")["count"], 3);

        let inspection = repair::inspect(home).expect("inspection");
        let data = repair::materials(&inspection)
            .expect("materials")
            .data
            .expect("data");
        let mut decisions = Vec::new();
        for file in data["files"].as_array().expect("files") {
            let also = file["also"].as_array().expect("also");
            assert_eq!(also.len(), 1);
            let bytes = fs::read(home.join(also[0]["file"].as_str().unwrap())).expect("copy");
            assert!(second.contains(&bytes));
            let mut merged = String::from_utf8(bytes).expect("text");
            merged.push_str("one\n");
            decisions.push(json!({"path": file["path"], "take": "merged", "content": merged}));
        }
        let decisions = serde_json::from_value::<repair::Decisions>(
            json!({"repair_id": data["repair_id"], "files": decisions}),
        )
        .expect("decisions");
        let done = repair::finish(&inspection, decisions, &|_, host| {
            let applied = if host == UserHost::Antigravity {
                execute(
                    UserOperation::Update,
                    &args(home, host, UserMode::Apply),
                    &AntigravityRunner::new(home),
                )
            } else {
                execute(
                    UserOperation::Update,
                    &args(home, host, UserMode::Apply),
                    &StatefulHostRunner::new(home, HostSabotage::None),
                )
            };
            applied
                .map(|_| ())
                .map_err(|error| error.message().to_owned())
        })
        .expect("finish");
        assert_eq!(done.code, "hive.update-repaired", "{}", done.message);
        drop(inspection);
        user_edits::settle(home, &root).expect("settle after the merge");
        assert_eq!(user_edits::report(&root), None);
        for host in hosts {
            let text = fs::read_to_string(home.join(plugin_file(host, PRODUCT_UPDATE)))
                .expect("merged Skill");
            assert!(text.ends_with("two\none\n"), "{host:?}");
        }
    }

    #[test]
    fn a_deleted_hive_file_is_installed_again_without_a_saved_change() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            write_operational_setup(temporary.path(), &[host.as_str()]);
            seed_historical_09x_user_install(temporary.path(), "0.16.1", host);
            let skill = temporary.path().join(format!(
                ".hive/marketplaces/{}/plugins/aigent-hive/skills/product-update/SKILL.md",
                host.as_str()
            ));
            fs::remove_file(&skill).expect("user deletion");
            let root = open_user_root(temporary.path()).expect("root");
            user_edits::settle(temporary.path(), &root).expect("settle");
            assert_eq!(user_edits::report(&root), None);
            execute(
                UserOperation::Update,
                &args(temporary.path(), host, UserMode::Apply),
                &StatefulHostRunner::new(temporary.path(), HostSabotage::None),
            )
            .expect("update after a deletion");
            assert!(skill.is_file());
        }
    }

    /// OV170-425: an update that puts deleted Hive files back names them, once.
    #[test]
    fn an_update_names_the_deleted_files_it_puts_back() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            write_operational_setup(temporary.path(), &[host.as_str()]);
            seed_historical_09x_user_install(temporary.path(), "0.16.1", host);
            let relative = format!(
                ".hive/marketplaces/{}/plugins/aigent-hive/skills/product-update/SKILL.md",
                host.as_str()
            );
            fs::remove_file(temporary.path().join(&relative)).expect("user deletion");
            let root = open_user_root(temporary.path()).expect("root");
            user_edits::settle(temporary.path(), &root).expect("settle");
            let mut result = execute(
                UserOperation::Update,
                &args(temporary.path(), host, UserMode::Apply),
                &StatefulHostRunner::new(temporary.path(), HostSabotage::None),
            )
            .expect("update after a deletion");
            user_edits::attach_restored(&mut result);
            assert!(result.message.contains(&relative), "{}", result.message);
            let restored = &result.data.as_ref().expect("data")["restored_files"];
            assert_eq!(restored["files"], json!([relative]));
            let message = result.message.clone();
            user_edits::attach_restored(&mut result);
            assert_eq!(result.message, message);
        }
    }

    #[test]
    fn a_0_16_1_user_install_loses_only_its_own_retired_team_goal_and_run_skills() {
        // OV170-238: the authenticated 0.16.1 record names every file it owns, references
        // included. Only those go; a third-party Skill beside the plugin stays.
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let temporary = tempdir().expect("tempdir");
            seed_historical_09x_user_install(temporary.path(), "0.16.1", host);
            let prefix = format!(
                ".hive/marketplaces/{}/plugins/aigent-hive/skills",
                host.as_str()
            );
            let seeded = [
                "multi-goal/SKILL.md",
                "run/SKILL.md",
                "run/references/checkpoint.md",
                "run/references/handoff.md",
                "run/references/policy-review.md",
                "run/references/resume.md",
                "team-execution/SKILL.md",
                "team-execution/references/mediation.md",
                // UM-7 (OV170-255).
                "usage-guard/SKILL.md",
                "usage-guard/references/control.md",
                "usage-guard/references/sensors.md",
            ];
            let foreign = temporary
                .path()
                .join(".claude/skills/team-execution/SKILL.md");
            fs::create_dir_all(foreign.parent().expect("foreign parent")).expect("foreign parent");
            fs::write(&foreign, b"third-party team Skill\n").expect("foreign Skill");
            let mut arguments = args(temporary.path(), host, UserMode::Apply);
            let mut config = operational_config(crate::user_setup::InterfaceLanguage::En);
            config.selected_hosts = vec![match host {
                UserHost::Codex => crate::user_setup::SelectedHost::Codex,
                UserHost::Claude => crate::user_setup::SelectedHost::Claude,
                UserHost::Antigravity => crate::user_setup::SelectedHost::Antigravity,
            }];
            arguments.setup_override = Some((
                config,
                [
                    "athena",
                    "poseidon",
                    "product-update",
                    "usage-monitor",
                    "user-setup",
                ]
                .map(str::to_owned)
                .to_vec(),
            ));
            let plan = build_plan(&arguments).expect("0.16.1 update plan");
            for relative in seeded {
                let path = format!("{prefix}/{relative}");
                assert!(temporary.path().join(&path).is_file(), "seeded {path}");
                assert!(plan.retired_files.contains_key(Path::new(&path)), "{path}");
            }
            if host == UserHost::Antigravity {
                let runner = AntigravityRunner::new(temporary.path());
                execute(UserOperation::Update, &arguments, &runner).expect("0.16.1 update");
            } else {
                let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
                execute(UserOperation::Update, &arguments, &runner).expect("0.16.1 update");
            }
            for name in ["multi-goal", "run", "team-execution", "usage-guard"] {
                assert!(
                    !temporary.path().join(&prefix).join(name).exists(),
                    "{host:?} keeps retired {name}"
                );
            }
            for moved in [
                "athena/references/checkpoint.md",
                "athena/references/handoff.md",
                "athena/references/policy-review.md",
                "athena/references/resume.md",
                "poseidon/references/mediation.md",
                "usage-monitor/references/control.md",
            ] {
                assert!(
                    temporary.path().join(&prefix).join(moved).is_file(),
                    "{host:?} lacks {moved}"
                );
            }
            assert_eq!(
                fs::read(&foreign).expect("third-party Skill"),
                b"third-party team Skill\n"
            );
        }
    }

    #[test]
    fn v0_10_1_user_install_applies_and_validates_for_every_host() {
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let temporary = tempdir().expect("tempdir");
            seed_historical_09x_user_install(temporary.path(), "0.10.1", host);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            match host {
                UserHost::Codex | UserHost::Claude => execute(
                    UserOperation::Update,
                    &arguments,
                    &StatefulHostRunner::new(temporary.path(), HostSabotage::None),
                )
                .expect("0.10.1 user upgrade"),
                UserHost::Antigravity => execute(
                    UserOperation::Update,
                    &arguments,
                    &AntigravityRunner::new(temporary.path()),
                )
                .expect("0.10.1 user upgrade"),
            };
            let manifest_path = temporary
                .path()
                .join(format!(".hive/install/{}.json", host.as_str()));
            let upgraded: UserOwnershipManifest =
                serde_json::from_slice(&fs::read(manifest_path).expect("upgraded 0.10.1 manifest"))
                    .expect("upgraded 0.10.1 manifest JSON");
            assert_eq!(upgraded.product_version, env!("CARGO_PKG_VERSION"));
            assert_eq!(upgraded.host, host);
        }
    }

    #[test]
    fn public_0130_selected_skills_authenticate_complete_known_families_only() {
        let mut manifest: UserOwnershipManifest = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/user-predecessors/0.13.0/partial-codex-manifest.json"
        ))
        .unwrap();
        assert_eq!(manifest.entries.len(), 20);
        assert_eq!(
            source_release_digest_from_entries(&manifest.entries),
            manifest.source_release_digest
        );
        for entry in &mut manifest.entries {
            entry.unix_mode = installed_unix_mode(entry.executable);
        }
        let authenticate = |entries: &[UserOwnershipEntry]| {
            historical_09x_user_inventory(
                UserHost::Codex,
                &InventoryAuthentication {
                    product_version: "0.13.0",
                    installed_host_version_range: &manifest.host_version_range,
                    source_release_digest: &source_release_digest_from_entries(entries),
                    installed_entries: entries,
                    installed_guidance_path: Path::new(&manifest.guidance_path),
                    current_guidance_path: Path::new(&manifest.guidance_path),
                    current_source_release_digest: "not-the-current-release",
                    current_entries: &[],
                    authenticated_prior: None,
                },
            )
        };
        let authenticated = authenticate(&manifest.entries).expect("real public selected install");
        assert_user_entries_equal(&authenticated.entries, &manifest.entries);
        let mut incomplete = manifest.entries.clone();
        incomplete.retain(|entry| !entry.path.ends_with("user-setup/references/workflow.md"));
        assert!(authenticate(&incomplete).is_none());
        let mut missing_core = manifest.entries.clone();
        missing_core.retain(|entry| !entry.path.ends_with(".codex-plugin/plugin.json"));
        assert!(authenticate(&missing_core).is_none());
        let mut modified = manifest.entries.clone();
        let entry = modified
            .iter_mut()
            .find(|entry| entry.path.ends_with("SKILL.md"))
            .unwrap();
        entry.digest = sha256_digest(b"untrusted replacement");
        assert!(authenticate(&modified).is_none());
        let mut unknown = manifest.entries.clone();
        let entry = unknown
            .iter_mut()
            .find(|entry| entry.path.ends_with("SKILL.md"))
            .unwrap();
        entry.path = ".hive/marketplaces/codex/plugins/aigent-hive/skills/unknown/SKILL.md".into();
        unknown.sort_by(|left, right| left.path.cmp(&right.path));
        assert!(authenticate(&unknown).is_none());
    }

    #[test]
    fn public_0130_korean_and_windows_newlines_upgrade_without_reinstall_or_data_loss() {
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let temporary = tempdir().unwrap();
            seed_historical_09x_user_install(temporary.path(), "0.13.0", host);
            let manifest_path = temporary
                .path()
                .join(format!(".hive/install/{}.json", host.as_str()));
            let mut manifest: UserOwnershipManifest =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            let mut changed = 0;
            for entry in &mut manifest.entries {
                let Some(relative) = historical_user_artifact_relative(host, &entry.path) else {
                    continue;
                };
                let Some((name, suffix)) = relative
                    .strip_prefix("skills/")
                    .and_then(|rest| rest.split_once('/'))
                else {
                    continue;
                };
                let target = temporary.path().join(&entry.path);
                let raw = fs::read(&target).unwrap();
                // A published 0.13.0 Korean install carries the descriptor of that release, which
                // is the last variant for a Skill merged or reworded in 0.16.0.
                let mut bytes = hive_projection::historical_localized_builtin_artifacts(
                    name,
                    suffix,
                    &raw,
                    DescriptorLanguage::Ko,
                )
                .pop()
                .unwrap();
                if Path::new(suffix)
                    .extension()
                    .and_then(OsStr::to_str)
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ps1"))
                {
                    bytes = String::from_utf8(bytes)
                        .unwrap()
                        .replace("\r\n", "\n")
                        .replace('\n', "\r\n")
                        .into_bytes();
                }
                changed += usize::from(raw != bytes);
                entry.digest = sha256_digest(&bytes);
                fs::write(target, bytes).unwrap();
                assert!(historical_user_artifact_matches(
                    "0.13.0",
                    host,
                    &entry.path,
                    &entry.digest
                ));
                assert!(!historical_user_artifact_matches(
                    "0.13.0",
                    host,
                    &entry.path,
                    &sha256_digest(b"tampered")
                ));
            }
            assert!(changed > 20);
            manifest.source_release_digest = source_release_digest_from_entries(&manifest.entries);
            manifest.plan_digest = inventory_digest(
                host,
                &manifest.product_version,
                &manifest.host_version_range,
                Path::new(&manifest.guidance_path),
                &manifest.source_release_digest,
                &manifest.entries,
            );
            fs::write(manifest_path, json_line(&manifest).unwrap()).unwrap();
            let runtime = temporary
                .path()
                .join(".hive/runtime/execution-history.json");
            fs::create_dir_all(runtime.parent().unwrap()).unwrap();
            fs::write(&runtime, b"keep exact history").unwrap();
            build_plan(&args(temporary.path(), host, UserMode::DryRun))
                .expect("ordinary authenticated upgrade");
            let arguments = args(temporary.path(), host, UserMode::Apply);
            match host {
                UserHost::Codex | UserHost::Claude => execute(
                    UserOperation::Update,
                    &arguments,
                    &StatefulHostRunner::new(temporary.path(), HostSabotage::None),
                ),
                UserHost::Antigravity => execute(
                    UserOperation::Update,
                    &arguments,
                    &AntigravityRunner::new(temporary.path()),
                ),
            }
            .expect("ordinary public upgrade");
            assert_eq!(fs::read(runtime).unwrap(), b"keep exact history");
        }
    }

    fn seed_historical_09x_user_install(root: &Path, version: &str, host: UserHost) {
        let files = HISTORICAL_USER_PLUGIN_RELEASES
            .iter()
            .find(|(candidate, _)| *candidate == version)
            .expect("historical release")
            .1;
        let prefix = match host {
            UserHost::Codex => ".hive/marketplaces/codex/plugins/aigent-hive/",
            UserHost::Claude => ".hive/marketplaces/claude/plugins/aigent-hive/",
            UserHost::Antigravity => ".hive/marketplaces/antigravity/plugins/aigent-hive/",
        };
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../harness/user-bases/{version}/plugins/aigent-hive"
        ));
        let mut entries = Vec::new();
        for (relative, digest) in files
            .iter()
            .filter(|(relative, _)| published_install_contains(host, relative))
        {
            let path = format!("{prefix}{relative}");
            let target = root.join(&path);
            fs::create_dir_all(target.parent().expect("historical plugin parent"))
                .expect("historical plugin parent");
            fs::write(
                &target,
                fs::read(base.join(relative)).expect("historical plugin byte"),
            )
            .expect("historical plugin write");
            let executable = relative.starts_with("bin/");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(
                    &target,
                    fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
                )
                .expect("historical plugin mode");
            }
            entries.push(UserOwnershipEntry {
                path,
                digest: (*digest).to_owned(),
                executable,
                unix_mode: installed_unix_mode(executable),
                ownership: "immutable-plugin-package".to_owned(),
            });
        }
        let guidance_path = historical_guidance_path(host);
        let guidance = b"historical foreign guidance\n";
        let guidance_target = root.join(&guidance_path);
        fs::create_dir_all(guidance_target.parent().expect("guidance parent"))
            .expect("guidance parent");
        fs::write(guidance_target, guidance).expect("guidance write");
        entries.push(UserOwnershipEntry {
            path: guidance_path.clone(),
            digest: sha256_digest(guidance),
            executable: false,
            unix_mode: installed_unix_mode(false),
            ownership: "shared-marker".to_owned(),
        });
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        let source_release_digest = source_release_digest_from_entries(&entries);
        let mut manifest = UserOwnershipManifest {
            schema_version: 1,
            product_version: version.to_owned(),
            host,
            host_version_range: match host {
                UserHost::Codex => ">=0.145.0 <1.0.0",
                UserHost::Claude => ">=2.1.0 <3.0.0",
                UserHost::Antigravity
                    if parse_three_part_version(version).expect("stable version") >= (0, 15, 2) =>
                {
                    ">=1.1.7 <2.0.0"
                }
                UserHost::Antigravity => ">=1.1.7 <1.2.0",
            }
            .to_owned(),
            source_release_digest,
            plan_digest: String::new(),
            last_backup: None,
            guidance_path,
            entries,
        };
        manifest.plan_digest = inventory_digest(
            host,
            &manifest.product_version,
            &manifest.host_version_range,
            Path::new(&manifest.guidance_path),
            &manifest.source_release_digest,
            &manifest.entries,
        );
        let manifest_path = root.join(format!(".hive/install/{}.json", host.as_str()));
        fs::create_dir_all(manifest_path.parent().expect("manifest parent"))
            .expect("manifest parent");
        fs::write(manifest_path, json_line(&manifest).expect("manifest JSON"))
            .expect("manifest write");
    }

    #[test]
    fn claude_plugin_carries_the_notice_mod_and_other_hosts_do_not() {
        let temporary = tempdir().expect("tempdir");
        let claude = build_desired_user_files(
            &args(temporary.path(), UserHost::Claude, UserMode::DryRun),
            None,
        )
        .expect("claude desired files");
        let plugin = Path::new(".hive/marketplaces/claude/plugins/aigent-hive");
        for (relative, bytes) in CLAUDE_MOD {
            let planned = &claude.files[&plugin.join(relative)];
            assert_eq!(planned.bytes, bytes);
            assert_eq!(planned.ownership, "immutable-plugin-package");
        }
        let codex = build_desired_user_files(
            &args(temporary.path(), UserHost::Codex, UserMode::DryRun),
            None,
        )
        .expect("codex desired files");
        assert!(!codex.files.keys().any(|path| path
            .to_string_lossy()
            .replace('\\', "/")
            .contains("/hooks/")));
        for language in [
            crate::user_setup::InterfaceLanguage::En,
            crate::user_setup::InterfaceLanguage::Ko,
        ] {
            let setup = operational_config(language);
            let antigravity_guidance = String::from_utf8(render_user_guidance(
                UserHost::Antigravity,
                Some(&setup),
                false,
            ))
            .expect("utf8");
            assert!(antigravity_guidance.contains("`notice_alert_markdown`"));
            assert!(antigravity_guidance.contains("> [!NOTE]"));
            let claude_guidance =
                String::from_utf8(render_user_guidance(UserHost::Claude, Some(&setup), false))
                    .expect("utf8");
            assert!(!claude_guidance.contains("`notice_alert_markdown`"));
            assert!(claude_guidance.contains("`notice_markdown`"));
        }
    }

    #[test]
    fn pre_scope_routing_test_inventory_accepts_only_the_exact_test_predecessor() {
        let temporary = tempdir().expect("tempdir");
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::DryRun);
        let desired = build_desired_user_files(&arguments, None).expect("current desired files");
        let current = authenticated_current_inventory(&arguments, &desired);
        let mut predecessor_entries = current.entries.clone();
        let setup_hive = predecessor_entries
            .iter_mut()
            .find(|entry| entry.path.ends_with("/skills/user-setup/SKILL.md"))
            .expect("user-setup projection");
        setup_hive.digest = PRE_SCOPE_ROUTING_SETUP_HIVE_DIGEST.to_owned();
        let predecessor_digest = source_release_digest_from_entries(&predecessor_entries);
        let request = InventoryAuthentication {
            product_version: "0.9.0",
            installed_host_version_range: UserHost::Codex.version_range(),
            source_release_digest: &predecessor_digest,
            installed_entries: &predecessor_entries,
            installed_guidance_path: Path::new(".codex/AGENTS.md"),
            current_guidance_path: Path::new(".codex/AGENTS.md"),
            current_source_release_digest: &current.source_release_digest,
            current_entries: &current.entries,
            authenticated_prior: None,
        };

        let authenticated = authenticated_user_inventory(UserHost::Codex, &request)
            .expect("exact pre-routing test inventory");
        assert_user_entries_equal(&authenticated.entries, &predecessor_entries);
        assert_eq!(authenticated.source_release_digest, predecessor_digest);

        let forged_digest = format!("sha256:{}", "0".repeat(64));
        let forged = InventoryAuthentication {
            source_release_digest: &forged_digest,
            ..request
        };
        assert!(authenticated_user_inventory(UserHost::Codex, &forged).is_none());
    }

    #[test]
    fn test_three_inventory_accepts_only_the_published_test_three_predecessor() {
        let temporary = tempdir().expect("tempdir");
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::DryRun);
        let desired = build_desired_user_files(&arguments, None).expect("current desired files");
        let current = authenticated_current_inventory(&arguments, &desired);
        let mut predecessor_entries = current.entries.clone();
        let setup_hive = predecessor_entries
            .iter_mut()
            .find(|entry| entry.path.ends_with("/skills/user-setup/SKILL.md"))
            .expect("user-setup projection");
        setup_hive.digest = TEST3_SETUP_HIVE_DIGEST.to_owned();
        let predecessor_digest = source_release_digest_from_entries(&predecessor_entries);
        let request = InventoryAuthentication {
            product_version: "0.9.0",
            installed_host_version_range: UserHost::Codex.version_range(),
            source_release_digest: &predecessor_digest,
            installed_entries: &predecessor_entries,
            installed_guidance_path: Path::new(".codex/AGENTS.md"),
            current_guidance_path: Path::new(".codex/AGENTS.md"),
            current_source_release_digest: &current.source_release_digest,
            current_entries: &current.entries,
            authenticated_prior: None,
        };

        let authenticated =
            test_three_user_inventory(UserHost::Codex, &request).expect("exact test.3 inventory");
        assert_user_entries_equal(&authenticated.entries, &predecessor_entries);

        let forged_digest = format!("sha256:{}", "0".repeat(64));
        let forged = InventoryAuthentication {
            source_release_digest: &forged_digest,
            ..request
        };
        assert!(test_three_user_inventory(UserHost::Codex, &forged).is_none());
    }

    #[test]
    fn developer_build_accepts_only_an_internally_reproducible_prior_inventory() {
        let temporary = tempdir().expect("tempdir");
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::DryRun);
        let desired = build_desired_user_files(&arguments, None).expect("current desired files");
        let current = authenticated_current_inventory(&arguments, &desired);
        let request = InventoryAuthentication {
            product_version: env!("CARGO_PKG_VERSION"),
            installed_host_version_range: UserHost::Codex.version_range(),
            source_release_digest: &current.source_release_digest,
            installed_entries: &current.entries,
            installed_guidance_path: Path::new(".codex/AGENTS.md"),
            current_guidance_path: Path::new(".codex/AGENTS.md"),
            current_source_release_digest:
                "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
            current_entries: &[],
            authenticated_prior: None,
        };

        let developer_version = format!("{}-dev", env!("CARGO_PKG_VERSION"));
        let authenticated =
            developer_authenticated_user_inventory(UserHost::Codex, &request, &developer_version)
                .expect("developer base");
        assert_user_entries_equal(&authenticated.entries, &current.entries);
        let public_test_version = format!("{}-test.4", env!("CARGO_PKG_VERSION"));
        assert!(developer_authenticated_user_inventory(
            UserHost::Codex,
            &request,
            &public_test_version,
        )
        .is_none());

        let forged_digest = format!("sha256:{}", "0".repeat(64));
        let forged = InventoryAuthentication {
            source_release_digest: &forged_digest,
            ..request
        };
        assert!(developer_authenticated_user_inventory(
            UserHost::Codex,
            &forged,
            &developer_version,
        )
        .is_none());
    }

    #[test]
    fn historical_070_codex_onboarding_inventory_authenticates_only_its_frozen_snapshot() {
        let inventory = historical_070_codex_onboarding_inventory(
            UserHost::Codex,
            ">=0.145.0 <1.0.0",
            Path::new(".codex/AGENTS.md"),
        )
        .expect("frozen Codex onboarding inventory");
        assert_eq!(
            inventory.source_release_digest,
            USER_070_CODEX_ONBOARDING_SOURCE_DIGEST
        );
        assert_eq!(inventory.entries.len(), 27);

        let request = InventoryAuthentication {
            product_version: "0.7.0",
            installed_host_version_range: ">=0.145.0 <1.0.0",
            source_release_digest: &inventory.source_release_digest,
            installed_entries: &inventory.entries,
            installed_guidance_path: Path::new(".codex/AGENTS.md"),
            current_guidance_path: Path::new(".codex/AGENTS.md"),
            current_source_release_digest:
                "sha256:2f88cd23c11992e668767fcf48a18ffddb457e69e8d33cfeffc8d1e5d91f7427",
            current_entries: &[],
            authenticated_prior: None,
        };
        let authenticated =
            authenticated_user_inventory(UserHost::Codex, &request).expect("frozen 0.7 snapshot");
        assert_user_entries_equal(&authenticated.entries, &inventory.entries);
        assert!(historical_070_codex_onboarding_inventory(
            UserHost::Codex,
            ">=9.0.0 <10.0.0",
            Path::new(".codex/AGENTS.md"),
        )
        .is_none());
    }

    #[test]
    fn historical_080_install_supports_retirement_and_rejects_byte_tamper() {
        for host in [UserHost::Codex, UserHost::Claude, UserHost::Antigravity] {
            let temporary = tempdir().expect("tempdir");
            seed_historical_080_user_install(temporary.path(), host);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let plan = build_plan(&arguments).expect("authenticated 0.8 update plan");
            for (name, _, _) in USER_080_SKILLS {
                for path in historical_080_skill_paths(host, name) {
                    assert!(
                        plan.retired_files.contains_key(Path::new(&path)),
                        "authenticated 0.8 retired Skill path must be planned: {path}"
                    );
                }
            }
            match host {
                UserHost::Codex | UserHost::Claude => {
                    execute(
                        UserOperation::Update,
                        &arguments,
                        &StatefulHostRunner::new(temporary.path(), HostSabotage::None),
                    )
                    .expect("authenticated 0.8 upgrade");
                }
                UserHost::Antigravity => {
                    execute(
                        UserOperation::Update,
                        &arguments,
                        &AntigravityRunner::new(temporary.path()),
                    )
                    .expect("authenticated 0.8 upgrade");
                }
            }
            for (name, _, _) in USER_080_SKILLS {
                for path in historical_080_skill_paths(host, name) {
                    assert!(
                        !temporary.path().join(&path).exists(),
                        "authenticated retired Skill path must be removed"
                    );
                    assert!(
                        !temporary
                            .path()
                            .join(&path)
                            .parent()
                            .expect("retired path parent")
                            .exists(),
                        "authenticated retired Skill directory must converge away"
                    );
                }
            }
            assert!(!temporary.path().join(".hive/install-transactions").exists());

            let tampered = tempdir().expect("tampered tempdir");
            let manifest = seed_historical_080_user_install(tampered.path(), host);
            let tampered_arguments = args(tampered.path(), host, UserMode::Apply);
            let tampered_path = manifest
                .entries
                .iter()
                .find(|entry| is_managed_ownership(&entry.ownership))
                .map(|entry| tampered.path().join(&entry.path))
                .expect("managed 0.8 path");
            fs::write(&tampered_path, b"tampered frozen 0.8 bytes\n").expect("tamper frozen path");
            let Err(error) = build_plan(&tampered_arguments) else {
                panic!("tampered 0.8 bytes must fail closed");
            };
            assert!(matches!(error, InstallError::Conflict(_)));
        }
    }

    #[test]
    fn authenticated_antigravity_directory_scan_install_migrates_to_native_registry() {
        let temporary = tempdir().expect("tempdir");
        seed_legacy_antigravity_directory_scan_install(temporary.path());
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let plan = build_plan(&arguments).expect("legacy directory-scan migration plan");
        assert!(!plan.prior_antigravity_activation_source);
        assert!(plan
            .retired_files
            .contains_key(Path::new(".gemini/config/plugins/aigent-hive/plugin.json")));

        let runner = AntigravityRunner::new(temporary.path());
        execute(UserOperation::Update, &arguments, &runner).expect("native registry migration");
        assert_eq!(
            probe_antigravity_state(&QualifiedExecutable::synthetic("agy"), &runner)
                .expect("registered state")
                .plugin,
            Some(expected_antigravity_plugin_state())
        );
        let manifest: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/antigravity.json")).expect("manifest"),
        )
        .expect("manifest JSON");
        assert_eq!(manifest.host_version_range, ">=1.1.7 <3.0.0");
        assert!(manifest
            .entries
            .iter()
            .any(|entry| entry.path == format!("{ANTIGRAVITY_SOURCE_RELATIVE}/plugin.json")));
        assert!(!manifest
            .entries
            .iter()
            .any(|entry| entry.path.starts_with(ANTIGRAVITY_STAGE_RELATIVE)));
    }

    #[test]
    fn antigravity_legacy_migration_preserves_foreign_stage_entries() {
        let temporary = tempdir().expect("tempdir");
        seed_legacy_antigravity_directory_scan_install(temporary.path());
        let foreign = temporary
            .path()
            .join(ANTIGRAVITY_STAGE_RELATIVE)
            .join("foreign.txt");
        fs::write(&foreign, b"foreign stage bytes\n").expect("foreign stage");
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let runner = AntigravityRunner::new(temporary.path());

        let error = execute(UserOperation::Update, &arguments, &runner)
            .err()
            .expect("foreign legacy stage must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(
            fs::read(foreign).expect("foreign stage preserved"),
            b"foreign stage bytes\n"
        );
        assert!(!runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .any(|call| call.starts_with("plugin install ")));
    }

    #[test]
    fn modified_authenticated_prior_only_path_fails_closed_and_is_preserved() {
        let temporary = tempdir().expect("tempdir");
        seed_historical_user_install(temporary.path(), UserHost::Antigravity);
        let retired = historical_user_files(UserHost::Antigravity)
            .into_iter()
            .find(|(_, file)| file.executable)
            .map(|(path, _)| path)
            .expect("retired executable");
        let target = temporary.path().join(&retired);
        fs::write(&target, b"locally modified retired skill\n").expect("local modification");

        let error = build_plan(&args(
            temporary.path(),
            UserHost::Antigravity,
            UserMode::DryRun,
        ))
        .err()
        .expect("modified prior-only path must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(
            fs::read(target).expect("modified bytes preserved"),
            b"locally modified retired skill\n"
        );
    }

    #[test]
    fn reoccupied_authenticated_prior_only_path_fails_preflight_and_is_preserved() {
        let temporary = tempdir().expect("tempdir");
        seed_historical_user_install(temporary.path(), UserHost::Antigravity);
        let retired = historical_user_files(UserHost::Antigravity)
            .into_iter()
            .find(|(_, file)| file.executable)
            .map(|(path, _)| path)
            .expect("retired executable");
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("historical upgrade plan");
        let target = temporary.path().join(&retired);
        fs::write(&target, b"foreign reoccupation after planning\n").expect("reoccupation");

        let error = apply_plan(&arguments, &mut plan, None, None, None)
            .err()
            .expect("reoccupied prior-only path must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(
            fs::read(target).expect("foreign bytes preserved"),
            b"foreign reoccupation after planning\n"
        );
        assert!(!temporary
            .path()
            .join(".hive/backups/user-install/antigravity")
            .exists());
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
    }

    #[test]
    fn failed_host_activation_rolls_back_authenticated_prior_only_deletion() {
        let temporary = tempdir().expect("tempdir");
        let historical = seed_historical_user_install(temporary.path(), UserHost::Codex);
        let retired = historical_user_files(UserHost::Codex)
            .into_iter()
            .find(|(_, file)| file.executable)
            .map(|(path, file)| (path, file.bytes))
            .expect("retired executable");
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::FailBeforeMarketplaceMutation,
        );

        let _error = execute(UserOperation::Update, &arguments, &runner)
            .err()
            .expect("host activation failure");
        assert_eq!(
            fs::read(temporary.path().join(&retired.0)).expect("retired file restored"),
            retired.1
        );
        let restored: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/codex.json"))
                .expect("restored manifest"),
        )
        .expect("restored manifest JSON");
        assert_eq!(restored.product_version, historical.product_version);
        assert_eq!(
            restored.source_release_digest,
            historical.source_release_digest
        );
    }

    #[test]
    fn recovery_restores_authenticated_prior_only_file_deleted_by_interrupted_upgrade() {
        let temporary = tempdir().expect("tempdir");
        seed_historical_user_install(temporary.path(), UserHost::Antigravity);
        let retired = historical_user_files(UserHost::Antigravity)
            .into_iter()
            .find(|(_, file)| file.executable)
            .map(|(path, file)| (path, file.bytes))
            .expect("retired executable");
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("historical upgrade plan");
        apply_plan(&arguments, &mut plan, None, None, None).expect("interrupted filesystem apply");
        assert!(!temporary.path().join(&retired.0).exists());

        recover(&arguments, &FakeRunner::new()).expect("recover interrupted upgrade");
        assert_eq!(
            fs::read(temporary.path().join(&retired.0)).expect("retired file restored"),
            retired.1
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(temporary.path().join(&retired.0))
                    .expect("retired metadata")
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn pinned_user_root_and_nofollow_ancestors_preserve_swap_targets() {
        use std::os::unix::fs::symlink;

        let container = tempdir().expect("container");
        let user = container.path().join("user");
        let moved = container.path().join("pinned-user");
        let outside = container.path().join("outside");
        fs::create_dir(&user).expect("user");
        fs::create_dir(&outside).expect("outside");
        fs::write(outside.join("sentinel"), b"outside bytes").expect("sentinel");
        let arguments = args(&user, UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("plan");
        fs::rename(&user, &moved).expect("retarget root");
        symlink(&outside, &user).expect("root symlink");
        apply_plan(&arguments, &mut plan, None, None, None).expect("pinned apply");
        assert!(moved
            .join(".hive/marketplaces/antigravity/plugins/aigent-hive/plugin.json")
            .is_file());
        assert_eq!(
            fs::read(outside.join("sentinel")).expect("outside"),
            b"outside bytes"
        );
        assert!(!outside.join(".gemini").exists());

        let second = tempdir().expect("second");
        let outside = tempdir().expect("outside");
        // OV170-083: Antigravity Skills live only in the registered plugin, so
        // swap an ancestor of that plugin copy.
        fs::create_dir_all(second.path().join(".hive")).expect("hive");
        let arguments = args(second.path(), UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("plan");
        symlink(outside.path(), second.path().join(".hive/marketplaces"))
            .expect("ancestor symlink");
        let error = apply_plan(&arguments, &mut plan, None, None, None)
            .err()
            .expect("ancestor swap conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert!(!outside.path().join("antigravity").exists());
    }

    #[test]
    fn late_sorted_drift_fails_before_any_backup_or_journal_write() {
        let temporary = tempdir().expect("tempdir");
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("plan");
        let late = plan
            .files
            .keys()
            .next_back()
            .expect("late planned path")
            .clone();
        let path = temporary.path().join(&late);
        fs::create_dir_all(path.parent().expect("late parent")).expect("late parent");
        fs::write(&path, b"late concurrent bytes\n").expect("late drift");
        let before = snapshot_user_tree(temporary.path());
        let error = apply_plan(&arguments, &mut plan, None, None, None)
            .err()
            .expect("late drift conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(snapshot_user_tree(temporary.path()), before);
        assert!(!temporary
            .path()
            .join(".hive/backups/user-install/antigravity")
            .exists());
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
    }

    #[cfg(unix)]
    #[test]
    fn mode_only_drift_fails_before_any_backup_or_journal_write() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempdir().expect("tempdir");
        let guidance = temporary.path().join(".gemini/GEMINI.md");
        fs::create_dir_all(guidance.parent().expect("guidance parent")).expect("guidance parent");
        fs::write(&guidance, b"foreign guidance\n").expect("guidance");
        fs::set_permissions(&guidance, fs::Permissions::from_mode(0o644)).expect("initial mode");
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("plan");
        fs::set_permissions(&guidance, fs::Permissions::from_mode(0o600)).expect("mode drift");
        let error = apply_plan(&arguments, &mut plan, None, None, None)
            .err()
            .expect("mode drift conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(
            fs::metadata(&guidance)
                .expect("guidance metadata")
                .permissions()
                .mode()
                & 0o7777,
            0o600
        );
        assert!(!temporary
            .path()
            .join(".hive/backups/user-install/antigravity")
            .exists());
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
    }

    #[test]
    fn destination_reoccupation_preserves_foreign_and_claimed_prior_bytes() {
        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let relative = Path::new(".gemini/config/plugins/aigent-hive/plugin.json");
        create_new_exclusive(
            &root,
            relative,
            b"prior owned bytes\n",
            FilePermissions::default(),
        )
        .expect("seed prior");
        let barrier = |parent: &Dir, name: &OsStr, _claim: &Dir| {
            let mut options = OpenOptions::new();
            options
                .write(true)
                .create_new(true)
                .follow(FollowSymlinks::No);
            let mut file = parent.open_with(name, &options).expect("foreign claim");
            file.write_all(b"foreign concurrent bytes\n")
                .expect("foreign bytes");
            file.sync_all().expect("foreign sync");
        };
        let error = cas_activate_with_barrier(
            &root,
            relative,
            Some(ExpectedFile {
                bytes: b"prior owned bytes\n",
                permissions: file_permissions(&root, relative).expect("prior permissions"),
            }),
            Some(b"incoming bytes\n"),
            FilePermissions::default(),
            Some(&barrier),
        )
        .expect_err("destination conflict");
        assert!(matches!(error, InstallError::Verification(_)));
        assert_eq!(
            read_optional_regular(&root, relative, MAX_USER_FILE_BYTES)
                .expect("read foreign")
                .expect("foreign exists"),
            b"foreign concurrent bytes\n"
        );
        assert_eq!(
            read_optional_regular(&root, &recovery_locator(relative), MAX_USER_FILE_BYTES)
                .expect("read recovery")
                .expect("recovery exists"),
            b"prior owned bytes\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn permission_change_after_inode_claim_fails_closed_and_preserves_third_party_mode() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let relative = Path::new(".gemini/config/plugins/aigent-hive/plugin.json");
        let expected_permissions = FilePermissions {
            executable: false,
            unix_mode: Some(0o644),
        };
        create_new_exclusive(
            &root,
            relative,
            b"prior owned bytes\n",
            expected_permissions,
        )
        .expect("seed prior");
        let barrier = |_parent: &Dir, _name: &OsStr, claim: &Dir| {
            let file = claim.open("claimed.bin").expect("open claimed inode");
            file.set_permissions(cap_primitives::fs::Permissions::from_mode(0o600))
                .expect("third-party chmod");
        };

        let error = cas_activate_with_barrier(
            &root,
            relative,
            Some(ExpectedFile {
                bytes: b"prior owned bytes\n",
                permissions: expected_permissions,
            }),
            Some(b"incoming bytes\n"),
            FilePermissions {
                executable: false,
                unix_mode: Some(0o644),
            },
            Some(&barrier),
        )
        .expect_err("permission race must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(
            fs::read(temporary.path().join(relative)).expect("preserved bytes"),
            b"prior owned bytes\n"
        );
        assert_eq!(
            fs::metadata(temporary.path().join(relative))
                .expect("preserved metadata")
                .permissions()
                .mode()
                & 0o7777,
            0o600
        );
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
        assert!(!temporary.path().join(recovery_locator(relative)).exists());
    }

    #[test]
    fn recovery_reconciles_published_replacement_with_retained_prior_claim() {
        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let relative = Path::new(".gemini/config/plugins/aigent-hive/plugin.json");
        let permissions = installed_file_permissions(false);
        create_new_exclusive(&root, relative, b"prior owned bytes\n", permissions)
            .expect("seed prior");
        let (parent, destination) = capability_parent(&root, relative, false)
            .expect("parent")
            .expect("existing parent");
        let claim_name = claim_name(relative);
        parent.create_dir(&claim_name).expect("claim");
        let claim = parent.open_dir_nofollow(&claim_name).expect("claim dir");
        parent
            .rename(&destination, &claim, OsStr::new("claimed.bin"))
            .expect("claim prior");
        stage_file(
            &claim,
            "replacement.bin",
            b"installed bytes\n",
            permissions,
            relative,
        )
        .expect("replacement");
        claim
            .hard_link("replacement.bin", &parent, &destination)
            .expect("publish");
        drop(claim);
        let entry = UserBackupEntry {
            path: portable(relative),
            existed: true,
            digest: Some(sha256_digest(b"prior owned bytes\n")),
            installed_digest: Some(sha256_digest(b"installed bytes\n")),
            installed_executable: Some(permissions.executable),
            installed_unix_mode: permissions.unix_mode,
            executable: permissions.executable,
            unix_mode: permissions.unix_mode,
        };
        reconcile_retained_claim(&root, relative, &entry).expect("reconcile");
        assert_eq!(
            read_optional_regular(&root, relative, MAX_USER_FILE_BYTES)
                .expect("prior read")
                .expect("prior exists"),
            b"prior owned bytes\n"
        );
        assert!(
            read_optional_regular(&root, &recovery_locator(relative), MAX_USER_FILE_BYTES)
                .expect("claim read")
                .is_none()
        );
    }

    #[test]
    fn recovery_discards_an_unfinished_staged_replacement_and_restores_prior_bytes() {
        // OV170-200: a process killed while `stage_file` wrote `replacement.bin` leaves a
        // short private object beside the claimed prior file. It was never published, so
        // recovery removes it and puts the prior bytes back (Windows 0.13.1 rescue, test.22).
        let relative = Path::new(".gemini/config/plugins/aigent-hive/plugin.json");
        let permissions = installed_file_permissions(false);
        for (label, staged) in [
            ("created but not written", b"".as_slice()),
            ("partly written", b"installed".as_slice()),
        ] {
            let temporary = tempdir().expect("tempdir");
            let root = open_user_root(temporary.path()).expect("root capability");
            create_new_exclusive(&root, relative, b"prior owned bytes\n", permissions)
                .expect("seed prior");
            let (parent, destination) = capability_parent(&root, relative, false)
                .expect("parent")
                .expect("existing parent");
            let claim_name = claim_name(relative);
            parent.create_dir(&claim_name).expect("claim");
            let claim = parent.open_dir_nofollow(&claim_name).expect("claim dir");
            parent
                .rename(&destination, &claim, OsStr::new("claimed.bin"))
                .expect("claim prior");
            stage_file(&claim, "replacement.bin", staged, permissions, relative)
                .expect("unfinished replacement");
            drop(claim);
            let entry = UserBackupEntry {
                path: portable(relative),
                existed: true,
                digest: Some(sha256_digest(b"prior owned bytes\n")),
                installed_digest: Some(sha256_digest(b"installed bytes\n")),
                installed_executable: Some(permissions.executable),
                installed_unix_mode: permissions.unix_mode,
                executable: permissions.executable,
                unix_mode: permissions.unix_mode,
            };
            reconcile_retained_claim(&root, relative, &entry)
                .unwrap_or_else(|error| panic!("{label}: {}", error.message()));
            assert_eq!(
                read_optional_regular(&root, relative, MAX_USER_FILE_BYTES)
                    .expect("prior read")
                    .as_deref(),
                Some(b"prior owned bytes\n".as_slice()),
                "{label}: prior bytes restored"
            );
            assert!(
                parent.symlink_metadata(&claim_name).is_err(),
                "{label}: claim removed"
            );
        }
    }

    #[test]
    fn recovery_removes_an_empty_claim_left_by_an_interrupted_replacement() {
        // OV170-089: a process killed after creating the claim directory (prior bytes still
        // in place), after cleaning `claimed.bin` (installed bytes in place), or after a
        // finished deletion leaves an empty claim. The caller restores from the backup copy.
        let relative = Path::new(".gemini/config/plugins/aigent-hive/plugin.json");
        let permissions = installed_file_permissions(false);
        let prior = b"prior owned bytes\n".as_slice();
        let installed = b"installed bytes\n".as_slice();
        for (label, destination, installed_digest) in [
            ("before the prior file moved", Some(prior), Some(installed)),
            (
                "after the replacement finished",
                Some(installed),
                Some(installed),
            ),
            ("after the deletion finished", None, None),
        ] {
            let temporary = tempdir().expect("tempdir");
            let root = open_user_root(temporary.path()).expect("root capability");
            create_new_exclusive(&root, relative, prior, permissions).expect("seed prior");
            let (parent, file) = capability_parent(&root, relative, false)
                .expect("parent")
                .expect("existing parent");
            match destination {
                Some(bytes) if bytes != prior => {
                    write_atomic_with_permissions(
                        &root,
                        relative,
                        bytes,
                        permissions,
                        Some(prior),
                        Some(permissions),
                    )
                    .expect("installed bytes");
                }
                Some(_) => {}
                None => parent.remove_file(&file).expect("finished deletion"),
            }
            parent
                .create_dir(claim_name(relative))
                .expect("empty claim");
            let entry = UserBackupEntry {
                path: portable(relative),
                existed: true,
                digest: Some(sha256_digest(prior)),
                installed_digest: installed_digest.map(sha256_digest),
                installed_executable: installed_digest.map(|_| permissions.executable),
                installed_unix_mode: installed_digest.and(permissions.unix_mode),
                executable: permissions.executable,
                unix_mode: permissions.unix_mode,
            };
            reconcile_retained_claim(&root, relative, &entry)
                .unwrap_or_else(|error| panic!("{label}: {}", error.message()));
            assert!(
                parent.symlink_metadata(claim_name(relative)).is_err(),
                "{label}: empty claim removed"
            );
            assert_eq!(
                read_optional_regular(&root, relative, MAX_USER_FILE_BYTES).expect("read"),
                destination.map(<[u8]>::to_vec),
                "{label}: destination untouched"
            );
        }
    }

    #[test]
    fn recovery_keeps_an_empty_claim_beside_a_foreign_destination() {
        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let relative = Path::new(".gemini/config/plugins/aigent-hive/plugin.json");
        let permissions = installed_file_permissions(false);
        create_new_exclusive(&root, relative, b"someone else's bytes\n", permissions)
            .expect("seed foreign");
        let (parent, _) = capability_parent(&root, relative, false)
            .expect("parent")
            .expect("existing parent");
        parent
            .create_dir(claim_name(relative))
            .expect("empty claim");
        let entry = UserBackupEntry {
            path: portable(relative),
            existed: true,
            digest: Some(sha256_digest(b"prior owned bytes\n")),
            installed_digest: Some(sha256_digest(b"installed bytes\n")),
            installed_executable: Some(permissions.executable),
            installed_unix_mode: permissions.unix_mode,
            executable: permissions.executable,
            unix_mode: permissions.unix_mode,
        };
        let error = reconcile_retained_claim(&root, relative, &entry)
            .expect_err("a foreign destination stays a conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert!(parent.symlink_metadata(claim_name(relative)).is_ok());
        assert_eq!(
            fs::read(temporary.path().join(relative)).expect("foreign bytes preserved"),
            b"someone else's bytes\n"
        );
    }

    #[test]
    fn recovery_reconciles_retained_claim_from_interrupted_deletion() {
        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let relative = Path::new(".gemini/config/plugins/aigent-hive/bin/retired");
        create_new_exclusive(
            &root,
            relative,
            b"prior executable bytes\n",
            FilePermissions {
                executable: true,
                unix_mode: installed_unix_mode(true),
            },
        )
        .expect("seed prior");
        let (parent, destination) = capability_parent(&root, relative, false)
            .expect("parent")
            .expect("existing parent");
        let claim_name = claim_name(relative);
        parent.create_dir(&claim_name).expect("claim directory");
        let claim = parent.open_dir_nofollow(&claim_name).expect("open claim");
        parent
            .rename(&destination, &claim, OsStr::new("claimed.bin"))
            .expect("claim prior");
        drop(claim);
        let entry = UserBackupEntry {
            path: portable(relative),
            existed: true,
            digest: Some(sha256_digest(b"prior executable bytes\n")),
            installed_digest: None,
            installed_executable: None,
            installed_unix_mode: None,
            executable: true,
            unix_mode: installed_unix_mode(true),
        };

        reconcile_retained_claim(&root, relative, &entry).expect("reconcile deletion claim");
        assert_eq!(
            read_optional_regular(&root, relative, MAX_USER_FILE_BYTES)
                .expect("read restored")
                .expect("restored prior"),
            b"prior executable bytes\n"
        );
        assert!(
            read_optional_regular(&root, &recovery_locator(relative), MAX_USER_FILE_BYTES)
                .expect("claim read")
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    #[allow(clippy::too_many_lines)]
    fn recovery_authority_rejects_chmod_only_drift_for_every_file_state() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let cases = [
            (
                "existing-prior",
                true,
                b"prior bytes\n".as_slice(),
                Some(b"installed bytes\n".as_slice()),
                0o644,
                Some(0o755),
                b"prior bytes\n".as_slice(),
                0o600,
            ),
            (
                "existing-installed",
                true,
                b"prior bytes\n".as_slice(),
                Some(b"installed bytes\n".as_slice()),
                0o644,
                Some(0o755),
                b"installed bytes\n".as_slice(),
                0o644,
            ),
            (
                "created-executable",
                false,
                b"".as_slice(),
                Some(b"created executable\n".as_slice()),
                0o644,
                Some(0o755),
                b"created executable\n".as_slice(),
                0o644,
            ),
            (
                "retired-prior",
                true,
                b"retired executable\n".as_slice(),
                None,
                0o755,
                None,
                b"retired executable\n".as_slice(),
                0o644,
            ),
        ];
        for (name, existed, prior, installed, prior_mode, installed_mode, live, drifted_mode) in
            cases
        {
            let relative = PathBuf::from(format!(".hive/recovery-mode-cases/{name}"));
            let target = temporary.path().join(&relative);
            fs::create_dir_all(target.parent().expect("case parent")).expect("case parent");
            fs::write(&target, live).expect("live bytes");
            fs::set_permissions(&target, fs::Permissions::from_mode(drifted_mode))
                .expect("drifted mode");
            let entry = UserBackupEntry {
                path: portable(&relative),
                existed,
                digest: existed.then(|| sha256_digest(prior)),
                installed_digest: installed.map(sha256_digest),
                installed_executable: installed_mode.map(|mode| mode & 0o111 != 0),
                installed_unix_mode: installed_mode,
                executable: prior_mode & 0o111 != 0,
                unix_mode: existed.then_some(prior_mode),
            };

            let error = current_installed_state(&root, &relative, &entry)
                .err()
                .expect("chmod-only drift must conflict");
            assert!(matches!(error, InstallError::Conflict(_)), "{name}");
            assert_eq!(fs::read(&target).expect("preserved bytes"), live, "{name}");
            assert_eq!(
                fs::metadata(&target)
                    .expect("preserved metadata")
                    .permissions()
                    .mode()
                    & 0o7777,
                drifted_mode,
                "{name}"
            );
        }
        let legacy_relative = Path::new(".hive/recovery-mode-cases/legacy-installed");
        fs::write(
            temporary.path().join(legacy_relative),
            b"legacy installed bytes\n",
        )
        .expect("legacy bytes");
        fs::set_permissions(
            temporary.path().join(legacy_relative),
            fs::Permissions::from_mode(0o644),
        )
        .expect("legacy mode");
        let legacy = UserBackupEntry {
            path: portable(legacy_relative),
            existed: false,
            digest: None,
            installed_digest: Some(sha256_digest(b"legacy installed bytes\n")),
            installed_executable: None,
            installed_unix_mode: None,
            executable: false,
            unix_mode: None,
        };
        assert!(matches!(
            current_installed_state(&root, legacy_relative, &legacy),
            Err(InstallError::Verification(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn recovery_preserves_chmod_drift_on_retained_claim_object() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempdir().expect("tempdir");
        let root = open_user_root(temporary.path()).expect("root capability");
        let relative = Path::new(".gemini/config/plugins/aigent-hive/bin/retired-mode-drift");
        create_new_exclusive(
            &root,
            relative,
            b"prior executable bytes\n",
            FilePermissions {
                executable: true,
                unix_mode: Some(0o755),
            },
        )
        .expect("seed prior");
        let (parent, destination) = capability_parent(&root, relative, false)
            .expect("parent")
            .expect("existing parent");
        let claim_name = claim_name(relative);
        parent.create_dir(&claim_name).expect("claim directory");
        let claim = parent.open_dir_nofollow(&claim_name).expect("open claim");
        parent
            .rename(&destination, &claim, OsStr::new("claimed.bin"))
            .expect("claim prior");
        let claimed = claim.open("claimed.bin").expect("claimed object");
        claimed
            .set_permissions(cap_primitives::fs::Permissions::from_mode(0o600))
            .expect("claim chmod");
        drop(claimed);
        drop(claim);
        let entry = UserBackupEntry {
            path: portable(relative),
            existed: true,
            digest: Some(sha256_digest(b"prior executable bytes\n")),
            installed_digest: None,
            installed_executable: None,
            installed_unix_mode: None,
            executable: true,
            unix_mode: Some(0o755),
        };

        let error = reconcile_retained_claim(&root, relative, &entry)
            .expect_err("claim mode drift must conflict");
        assert!(matches!(error, InstallError::Verification(_)));
        assert!(!temporary.path().join(relative).exists());
        let claim_path = temporary.path().join(recovery_locator(relative));
        assert_eq!(
            fs::read(&claim_path).expect("claimed bytes preserved"),
            b"prior executable bytes\n"
        );
        assert_eq!(
            fs::metadata(claim_path)
                .expect("claimed metadata")
                .permissions()
                .mode()
                & 0o7777,
            0o600
        );
    }

    #[test]
    fn antigravity_uses_agy_native_registration_and_preserves_foreign_guidance() {
        let temporary = tempdir().expect("tempdir");
        fs::create_dir(temporary.path().join(".gemini")).expect("gemini");
        fs::write(
            temporary.path().join(".gemini/GEMINI.md"),
            b"foreign guidance\n",
        )
        .expect("guidance");
        let runner = AntigravityRunner::new(temporary.path());
        let apply = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let result = execute(UserOperation::Install, &apply, &runner).expect("apply");
        assert_eq!(
            result
                .data
                .as_ref()
                .expect("data")
                .get("qualified_host_version"),
            Some(&serde_json::Value::String("1.1.7".to_owned()))
        );
        assert_eq!(
            result
                .data
                .as_ref()
                .expect("data")
                .get("host_version_range"),
            Some(&serde_json::Value::String(">=1.1.7 <3.0.0".to_owned()))
        );
        let manifest: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/antigravity.json")).expect("manifest"),
        )
        .expect("manifest JSON");
        assert_ne!(
            manifest.source_release_digest,
            sha256_digest(&[]),
            "Antigravity plugin and Skill projections must bind the source release"
        );
        assert!(temporary
            .path()
            .join(".hive/marketplaces/antigravity/plugins/aigent-hive/plugin.json")
            .is_file());
        assert!(temporary
            .path()
            .join(".gemini/config/plugins/aigent-hive/skills/user-setup/SKILL.md")
            .is_file());
        assert!(runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .any(|call| call.starts_with("plugin install ")));
        let validate = args(temporary.path(), UserHost::Antigravity, UserMode::Validate);
        execute(UserOperation::Install, &validate, &runner).expect("validate");
        let recover_args = args(temporary.path(), UserHost::Antigravity, UserMode::Recover);
        recover(&recover_args, &runner).expect("recover");
        assert_eq!(
            fs::read(temporary.path().join(".gemini/GEMINI.md")).expect("guidance"),
            b"foreign guidance\n"
        );
    }

    #[test]
    fn antigravity_fresh_install_preserves_occupied_host_stage() {
        for foreign_relative in ["foreign.txt", "empty/placeholder.txt"] {
            let temporary = tempdir().expect("tempdir");
            let foreign = temporary
                .path()
                .join(ANTIGRAVITY_STAGE_RELATIVE)
                .join(foreign_relative);
            fs::create_dir_all(foreign.parent().expect("foreign parent")).expect("foreign parent");
            fs::write(&foreign, b"foreign stage bytes\n").expect("foreign stage");
            let runner = AntigravityRunner::new(temporary.path());
            let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);

            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("occupied fresh stage must conflict");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_eq!(
                fs::read(foreign).expect("foreign stage preserved"),
                b"foreign stage bytes\n"
            );
            assert!(!temporary
                .path()
                .join(".hive/install/antigravity.json")
                .exists());
        }
    }

    #[test]
    fn antigravity_fresh_install_preserves_empty_occupied_host_stage() {
        let temporary = tempdir().expect("tempdir");
        let stage = temporary.path().join(ANTIGRAVITY_STAGE_RELATIVE);
        fs::create_dir_all(&stage).expect("empty foreign stage");
        let runner = AntigravityRunner::new(temporary.path());
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);

        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("empty occupied stage must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert!(stage.is_dir());
    }

    #[test]
    fn antigravity_refresh_preserves_tampered_or_extended_host_stage() {
        for case in ["tampered", "extended"] {
            let temporary = tempdir().expect("tempdir");
            let runner = AntigravityRunner::new(temporary.path());
            let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            execute(UserOperation::Install, &arguments, &runner).expect("initial install");
            let stage = temporary.path().join(ANTIGRAVITY_STAGE_RELATIVE);
            let protected = if case == "tampered" {
                stage.join("plugin.json")
            } else {
                stage.join("foreign.txt")
            };
            fs::write(&protected, b"locally protected stage bytes\n").expect("stage drift");

            let error = execute(UserOperation::Update, &arguments, &runner)
                .err()
                .expect("drifted host stage must conflict");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_eq!(
                fs::read(protected).expect("stage drift preserved"),
                b"locally protected stage bytes\n"
            );
            assert_eq!(
                runner
                    .calls
                    .lock()
                    .expect("calls")
                    .iter()
                    .filter(|call| call.starts_with("plugin install "))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn antigravity_rechecks_stage_at_the_native_mutation_boundary() {
        let temporary = tempdir().expect("tempdir");
        let runner = AntigravityRunner::with_stage_drift_on_probe(temporary.path(), 2);
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);

        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("racing stage drift must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(
            fs::read(
                temporary
                    .path()
                    .join(ANTIGRAVITY_STAGE_RELATIVE)
                    .join("foreign-race.txt")
            )
            .expect("foreign racing stage preserved"),
            b"foreign racing stage bytes\n"
        );
        assert!(!runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .any(|call| call.starts_with("plugin install ")));
        assert!(!temporary
            .path()
            .join(".hive/install/antigravity.json")
            .exists());
    }

    #[test]
    fn antigravity_stage_reader_caps_directory_count_and_depth() {
        let depth_root = tempdir().expect("depth tempdir");
        let mut nested = depth_root.path().join(ANTIGRAVITY_STAGE_RELATIVE);
        for index in 0..=MAX_ANTIGRAVITY_STAGE_DEPTH {
            nested.push(format!("d{index}"));
        }
        fs::create_dir_all(&nested).expect("deep stage");
        let depth_cap = open_user_root(depth_root.path()).expect("depth root");
        let error = read_optional_regular_tree(&depth_cap, Path::new(ANTIGRAVITY_STAGE_RELATIVE))
            .expect_err("deep stage must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));

        let count_root = tempdir().expect("count tempdir");
        let stage = count_root.path().join(ANTIGRAVITY_STAGE_RELATIVE);
        fs::create_dir_all(&stage).expect("stage");
        for index in 0..=MAX_ANTIGRAVITY_STAGE_DIRECTORIES {
            fs::create_dir(stage.join(format!("d{index}"))).expect("stage directory");
        }
        let count_cap = open_user_root(count_root.path()).expect("count root");
        let error = read_optional_regular_tree(&count_cap, Path::new(ANTIGRAVITY_STAGE_RELATIVE))
            .expect_err("wide stage must conflict");
        assert!(matches!(error, InstallError::Conflict(_)));
    }

    #[test]
    fn validate_checks_native_registration_and_exact_antigravity_stage() {
        let temporary = tempdir().expect("tempdir");
        let runner = AntigravityRunner::new(temporary.path());
        let apply = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &apply, &runner).expect("initial install");
        let validate = args(temporary.path(), UserHost::Antigravity, UserMode::Validate);

        *runner.plugin_installed.lock().expect("plugin") = false;
        let error = execute(UserOperation::Install, &validate, &runner)
            .err()
            .expect("missing native registration must fail validation");
        assert!(matches!(error, InstallError::Verification(_)));

        *runner.plugin_installed.lock().expect("plugin") = true;
        let stage = temporary.path().join(ANTIGRAVITY_STAGE_RELATIVE);
        fs::remove_dir_all(&stage).expect("remove stage");
        let error = execute(UserOperation::Install, &validate, &runner)
            .err()
            .expect("missing host stage must fail validation");
        assert!(matches!(error, InstallError::Verification(_)));

        AntigravityRunner::copy_tree(&temporary.path().join(ANTIGRAVITY_SOURCE_RELATIVE), &stage);
        let foreign = stage.join("foreign.txt");
        fs::write(&foreign, b"foreign stage bytes\n").expect("foreign stage");
        let error = execute(UserOperation::Install, &validate, &runner)
            .err()
            .expect("foreign host stage must fail validation");
        assert!(matches!(error, InstallError::Verification(_)));
        assert_eq!(
            fs::read(foreign).expect("foreign stage preserved"),
            b"foreign stage bytes\n"
        );
    }

    #[test]
    fn validate_checks_codex_and_claude_native_registration() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
            let apply = args(temporary.path(), host, UserMode::Apply);
            execute(UserOperation::Install, &apply, &runner).expect("initial install");
            *runner.plugin_installed.lock().expect("plugin") = false;
            let validate = args(temporary.path(), host, UserMode::Validate);
            let error = execute(UserOperation::Install, &validate, &runner)
                .err()
                .expect("missing native registration must fail validation");
            assert!(matches!(error, InstallError::Verification(_)));
        }
    }

    #[test]
    fn antigravity_refresh_and_recovery_restore_registered_prior_bundle() {
        let temporary = tempdir().expect("tempdir");
        let runner = AntigravityRunner::new(temporary.path());
        let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("initial install");
        execute(UserOperation::Update, &install, &runner).expect("native refresh");

        let install_calls = runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|call| call.starts_with("plugin install "))
            .count();
        assert_eq!(install_calls, 2);

        let recover_args = args(temporary.path(), UserHost::Antigravity, UserMode::Recover);
        recover(&recover_args, &runner).expect("recover refreshed plugin");
        assert_eq!(
            probe_antigravity_state(&QualifiedExecutable::synthetic("agy"), &runner,)
                .expect("registered state")
                .plugin,
            Some(expected_antigravity_plugin_state())
        );
        assert_eq!(
            fs::read(
                temporary
                    .path()
                    .join(ANTIGRAVITY_SOURCE_RELATIVE)
                    .join("skills/user-setup/SKILL.md")
            )
            .expect("source Skill"),
            fs::read(
                temporary
                    .path()
                    .join(ANTIGRAVITY_STAGE_RELATIVE)
                    .join("skills/user-setup/SKILL.md")
            )
            .expect("staged Skill")
        );
    }

    /// test.19 regression (0.11.0 user report): every release before 0.17.0-test.19
    /// registered the plugin with skills only. An update must take that registration as
    /// Hive-owned, keep it in the backup and re-register the current shape.
    #[test]
    fn antigravity_update_migrates_an_earlier_release_registration() {
        let temporary = tempdir().expect("tempdir");
        let runner = AntigravityRunner::new(temporary.path());
        let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("initial install");
        *runner.listed.lock().expect("listed") = ("antigravity", vec!["skills"]);
        assert!(
            host_state::legacy_antigravity_plugin_states().contains(&AntigravityPluginState {
                source: "antigravity".to_owned(),
                components: vec!["skills".to_owned()],
                enabled: true,
                switch_reported: true,
            })
        );

        execute(UserOperation::Update, &install, &runner).expect("earlier registration updates");

        assert_eq!(
            probe_antigravity_state(&QualifiedExecutable::synthetic("agy"), &runner)
                .expect("registered state")
                .plugin,
            Some(expected_antigravity_plugin_state())
        );
        let ownership: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/antigravity.json")).expect("manifest"),
        )
        .expect("ownership JSON");
        let backup: UserBackupManifest = serde_json::from_slice(
            &fs::read(
                temporary
                    .path()
                    .join(ownership.last_backup.expect("backup"))
                    .join("manifest.json"),
            )
            .expect("backup manifest"),
        )
        .expect("backup JSON");
        assert_eq!(
            backup
                .antigravity_state_before
                .expect("prior host state")
                .plugin
                .expect("prior plugin")
                .components,
            vec!["skills".to_owned()],
            "the backup keeps the earlier registration"
        );
    }

    #[test]
    fn antigravity_rollback_restores_an_earlier_release_registration() {
        // OV170-115: an older release's source had no hooks, so Antigravity listed only skills.
        let temporary = tempdir().expect("tempdir");
        seed_historical_09x_user_install(temporary.path(), "0.16.1", UserHost::Antigravity);
        let source = temporary.path().join(ANTIGRAVITY_SOURCE_RELATIVE);
        assert!(
            !source.join("hooks.json").exists(),
            "the earlier release shipped no hooks"
        );
        let runner = AntigravityRunner::new(temporary.path());
        AntigravityRunner::copy_tree(&source, &temporary.path().join(ANTIGRAVITY_STAGE_RELATIVE));
        *runner.plugin_installed.lock().expect("plugin") = true;
        *runner.listed.lock().expect("listed") = ("antigravity", vec!["skills"]);
        *runner.stray_stage_file_on_install.lock().expect("stray") = true;
        let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);

        let error = execute(UserOperation::Update, &install, &runner)
            .err()
            .expect("the stray stage file fails the update after activation");

        assert!(
            runner
                .calls
                .lock()
                .expect("calls")
                .iter()
                .filter(|call| call.starts_with("plugin install "))
                .count()
                == 2,
            "the forward install and the compensating reinstall both ran: {}",
            error.message()
        );
        assert!(
            !error.message().contains("exact structured target state"),
            "{}",
            error.message()
        );
        assert_eq!(
            probe_antigravity_state(&QualifiedExecutable::synthetic("agy"), &runner)
                .expect("registered state")
                .plugin
                .expect("still registered")
                .components,
            vec!["skills".to_owned()],
            "the rollback restores the earlier registration exactly"
        );
        assert!(
            !source.join("hooks.json").exists(),
            "the earlier source bytes are back"
        );
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
    }

    #[test]
    fn antigravity_deactivation_removes_an_earlier_release_registration() {
        let root = tempdir().unwrap();
        write_operational_setup(root.path(), &["antigravity"]);
        let runner = AntigravityRunner::new(root.path());
        let install = args(root.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).unwrap();
        *runner.listed.lock().unwrap() = ("antigravity", vec!["skills"]);
        let plans = deactivation::preview_using(
            root.path(),
            &[crate::user_setup::SelectedHost::Antigravity],
            &runner,
        )
        .expect("an earlier release registration is Hive-owned");
        deactivation::apply_using(root.path(), &plans, &runner).unwrap();
        assert!(!*runner.plugin_installed.lock().unwrap());
    }

    #[test]
    fn antigravity_update_matches_components_in_any_order() {
        for listed in [vec!["hooks", "skills"], vec!["skills", "hooks"]] {
            let temporary = tempdir().expect("tempdir");
            let runner = AntigravityRunner::new(temporary.path());
            let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("initial install");
            *runner.listed.lock().expect("listed") = ("antigravity", listed.clone());
            execute(UserOperation::Update, &install, &runner)
                .unwrap_or_else(|error| panic!("{listed:?}: {error:?}"));
        }
    }

    /// Antigravity 1.5 lets the user turn the Hive plugin off. An update refreshes it, keeps
    /// it off, and backs up the earlier registration, for the current and an earlier shape.
    #[test]
    fn antigravity_update_keeps_a_disabled_plugin_disabled() {
        for prior in [vec!["skills", "hooks"], vec!["skills"]] {
            let temporary = tempdir().expect("tempdir");
            let runner = AntigravityRunner::new(temporary.path());
            let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("initial install");
            *runner.listed_1_5_enabled.lock().expect("1.5") = Some(false);
            *runner.listed.lock().expect("listed") = ("antigravity", prior.clone());

            execute(UserOperation::Update, &install, &runner)
                .unwrap_or_else(|error| panic!("{prior:?}: {error:?}"));

            let plugin = probe_antigravity_state(&QualifiedExecutable::synthetic("agy"), &runner)
                .expect("registered state")
                .plugin
                .expect("plugin");
            assert!(plugin.same_shape(&expected_antigravity_plugin_state()));
            assert!(!plugin.enabled, "{prior:?}: the user's off choice is kept");
            assert!(
                !runner
                    .calls
                    .lock()
                    .expect("calls")
                    .iter()
                    .any(|call| call.starts_with("plugin enable")),
                "never re-enabled"
            );
            let ownership: UserOwnershipManifest = serde_json::from_slice(
                &fs::read(temporary.path().join(".hive/install/antigravity.json"))
                    .expect("manifest"),
            )
            .expect("ownership JSON");
            let backup: UserBackupManifest = serde_json::from_slice(
                &fs::read(
                    temporary
                        .path()
                        .join(ownership.last_backup.expect("backup"))
                        .join("manifest.json"),
                )
                .expect("backup manifest"),
            )
            .expect("backup JSON");
            let before = backup
                .antigravity_state_before
                .expect("prior host state")
                .plugin
                .expect("prior plugin");
            assert!(
                !before.enabled,
                "the backup keeps the disabled registration"
            );
            assert_eq!(
                before.components,
                prior.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn antigravity_update_refuses_an_unknown_registration_shape() {
        for (source, components) in [
            ("antigravity", vec!["skills", "mcpServers"]),
            ("antigravity", vec!["agents"]),
            ("marketplace", vec!["skills"]),
        ] {
            let temporary = tempdir().expect("tempdir");
            let runner = AntigravityRunner::new(temporary.path());
            let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("initial install");
            *runner.listed.lock().expect("listed") = (source, components.clone());
            let installs_before = runner
                .calls
                .lock()
                .expect("calls")
                .iter()
                .filter(|call| call.starts_with("plugin install "))
                .count();
            let error = execute(UserOperation::Update, &install, &runner)
                .err()
                .expect("unknown shape conflicts");
            assert!(
                matches!(&error, InstallError::Conflict(message)
                    if message.contains("unsupported native registration shape")),
                "{source} {components:?}: {error:?}"
            );
            assert_eq!(
                runner
                    .calls
                    .lock()
                    .expect("calls")
                    .iter()
                    .filter(|call| call.starts_with("plugin install "))
                    .count(),
                installs_before,
                "an unknown registration is never replaced"
            );
        }
    }

    #[test]
    fn antigravity_failed_refresh_does_not_block_the_next_update() {
        let temporary = tempdir().expect("tempdir");
        let runner = AntigravityRunner::new(temporary.path());
        let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("initial install");

        *runner.deny_install.lock().expect("deny install") = true;
        let error = execute(UserOperation::Update, &install, &runner)
            .err()
            .expect("the host refuses the refresh");
        assert!(
            error.message().contains("exit-code=1"),
            "{}",
            error.message()
        );
        assert!(
            error.message().contains("reason=host-folder-locked"),
            "{}",
            error.message()
        );

        *runner.deny_install.lock().expect("deny install") = false;
        let recover_args = args(temporary.path(), UserHost::Antigravity, UserMode::Recover);
        recover(&recover_args, &runner).expect("recovery drops the unconfirmed refresh");
        execute(UserOperation::Update, &install, &runner)
            .expect("the next update repeats the refresh");
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
        assert_eq!(
            probe_antigravity_state(&QualifiedExecutable::synthetic("agy"), &runner)
                .expect("registered state")
                .plugin,
            Some(expected_antigravity_plugin_state())
        );
    }

    /// Every file under `root` except Hive's own transaction, backup and quarantine evidence.
    fn tree_without_evidence(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        fn walk(
            root: &Path,
            directory: &Path,
            files: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>,
        ) {
            for entry in fs::read_dir(directory).expect("read tree") {
                let path = entry.expect("tree entry").path();
                let relative = path.strip_prefix(root).expect("relative").to_path_buf();
                let text = relative.to_string_lossy().replace('\\', "/");
                if [
                    ".hive/install-transactions",
                    ".hive/quarantine",
                    ".hive/backups",
                    "hive-backups",
                    ".hive/locks",
                ]
                .iter()
                .any(|prefix| text.starts_with(prefix))
                {
                    continue;
                }
                if path.is_dir() {
                    walk(root, &path, files);
                } else {
                    files.insert(relative, fs::read(&path).expect("read file"));
                }
            }
        }
        let mut files = std::collections::BTreeMap::new();
        walk(root, root, &mut files);
        files
    }

    /// An Antigravity-only user whose Antigravity holds its plugin folder open (Windows `Access
    /// is denied`): the update fails as a whole with `reason=host-folder-locked`, writes nothing
    /// partial once Hive's recovery runs, keeps the saved answers, and the rerun after Antigravity
    /// closes succeeds on its own (the host install asks nothing).
    #[test]
    fn antigravity_only_locked_update_leaves_no_partial_writes_and_reruns_cleanly() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["antigravity"]);
        let runner = AntigravityRunner::new(temporary.path());
        let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &install, &runner).expect("initial install");
        let setup = fs::read(temporary.path().join(".hive/config/user-setup.yml")).unwrap();
        let before = tree_without_evidence(temporary.path());

        *runner.deny_install.lock().expect("deny install") = true;
        let error = execute(UserOperation::Update, &install, &runner)
            .err()
            .expect("Antigravity holds its plugin folder");
        assert!(
            error.message().contains("reason=host-folder-locked"),
            "{}",
            error.message()
        );
        let recover_args = args(temporary.path(), UserHost::Antigravity, UserMode::Recover);
        recover(&recover_args, &runner).expect("recovery restores the host");
        assert_eq!(tree_without_evidence(temporary.path()), before);
        assert_eq!(
            fs::read(temporary.path().join(".hive/config/user-setup.yml")).unwrap(),
            setup
        );

        *runner.deny_install.lock().expect("deny install") = false;
        execute(UserOperation::Update, &install, &runner).expect("the rerun succeeds");
        assert_eq!(
            fs::read(temporary.path().join(".hive/config/user-setup.yml")).unwrap(),
            setup
        );
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
    }

    #[test]
    fn recovery_without_a_working_host_restores_hive_files_and_keeps_the_host_open() {
        for missing in [true, false] {
            let temporary = tempdir().expect("tempdir");
            let runner = AntigravityRunner::new(temporary.path());
            let install = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            execute(UserOperation::Install, &install, &runner).expect("initial install");
            *runner.deny_install.lock().expect("deny install") = true;
            execute(UserOperation::Update, &install, &runner)
                .err()
                .expect("the host refuses the refresh");
            let journal = temporary
                .path()
                .join(".hive/install-transactions/antigravity.json");
            assert!(journal.exists());
            *runner.deny_install.lock().expect("deny install") = false;
            if missing {
                *runner.program_missing.lock().expect("program missing") = true;
            } else {
                *runner.old_version.lock().expect("old version") = true;
            }

            let recover_args = args(temporary.path(), UserHost::Antigravity, UserMode::Recover);
            let error = recover(&recover_args, &runner)
                .err()
                .expect("the host state cannot be checked");
            assert!(matches!(error, InstallError::Unsupported(_)), "{error:?}");
            assert!(
                error
                    .message()
                    .contains("Hive's own files were restored from the backup"),
                "{}",
                error.message()
            );
            assert!(journal.exists(), "the unknown host state is never adopted");
            assert!(*runner.plugin_installed.lock().expect("plugin"));

            *runner.program_missing.lock().expect("program missing") = false;
            *runner.old_version.lock().expect("old version") = false;
            recover(&recover_args, &runner).expect("recovery finishes once the host works");
            assert!(!journal.exists());
            execute(UserOperation::Update, &install, &runner)
                .expect("the next update repeats the refresh");
        }
    }

    #[test]
    fn antigravity_probe_parser_accepts_cli_shapes_and_rejects_duplicates() {
        assert_eq!(
            parse_antigravity_plugin_state(b"No imported plugins.\n").expect("empty"),
            None
        );
        let valid = serde_json::to_vec(&json!({
            "imports": [{
                "name": "aigent-hive",
                "source": "antigravity",
                "importedAt": "2026-07-26T00:00:00Z",
                "components": ["skills", "hooks"]
            }]
        }))
        .expect("valid JSON");
        assert_eq!(
            parse_antigravity_plugin_state(&valid).expect("valid state"),
            Some(expected_antigravity_plugin_state())
        );
        let duplicate = serde_json::to_vec(&json!({
            "imports": [
                {
                    "name": "aigent-hive",
                    "source": "antigravity",
                    "importedAt": "2026-07-26T00:00:00Z",
                    "components": ["skills"]
                },
                {
                    "name": "aigent-hive",
                    "source": "antigravity",
                    "importedAt": "2026-07-26T00:00:01Z",
                    "components": ["skills"]
                }
            ]
        }))
        .expect("duplicate JSON");
        assert!(matches!(
            parse_antigravity_plugin_state(&duplicate),
            Err(InstallError::Verification(_))
        ));
    }

    #[test]
    fn antigravity_probe_parser_accepts_the_1_5_installed_list() {
        let listed = |enabled: bool| {
            serde_json::to_vec(&json!([
                {"name": "other", "enabled": true, "source": "marketplace", "skills": ["x"]},
                {
                    "name": "aigent-hive",
                    "enabled": enabled,
                    "source": "antigravity",
                    "path": "/fixture/plugins/aigent-hive",
                    "skills": ["user-setup", "aphrodite"],
                    "hooks": ["aigent-hive"]
                }
            ]))
            .expect("listed JSON")
        };
        assert_eq!(
            parse_antigravity_plugin_state(&listed(true)).expect("enabled state"),
            Some(expected_antigravity_plugin_state())
        );
        // Antigravity 1.5.21 keeps listing a disabled plugin's components.
        let disabled = parse_antigravity_plugin_state(&listed(false))
            .expect("disabled state")
            .expect("disabled plugin");
        assert!(!disabled.enabled);
        assert!(disabled.same_shape(&expected_antigravity_plugin_state()));
        assert_ne!(disabled, expected_antigravity_plugin_state());
        assert_eq!(
            parse_antigravity_plugin_state(b"[]").expect("nothing installed"),
            None
        );
        assert!(!host_state::antigravity_list_is_machine_readable(
            b"Installed plugins:\n- aigent-hive (enabled)\n"
        ));
    }

    #[test]
    fn codex_activation_uses_only_native_fixed_argv() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &runner).expect("install");
        let calls = runner.calls.lock().expect("calls");
        let marketplace = arguments
            .user_root
            .join(".hive/marketplaces/codex")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            *calls,
            [
                "--version".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin marketplace list --json".to_owned(),
                format!("plugin marketplace add {marketplace} --json"),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json --marketplace aigent-hive".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json --marketplace aigent-hive".to_owned(),
                "plugin add aigent-hive@aigent-hive --json".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json --marketplace aigent-hive".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json --marketplace aigent-hive".to_owned(),
            ]
        );
    }

    /// How a Codex answers the two plugin listings; every other call goes to `inner`.
    #[derive(Clone, Copy, PartialEq)]
    enum CodexListing {
        /// The full listing hangs, the listing of one marketplace answers (Codex 0.179.0).
        FullHangs,
        /// The `--marketplace` option is unknown, as in an older Codex.
        OldArguments,
        /// Neither listing answers.
        BothHang,
    }

    struct ListingCodex<'a> {
        inner: &'a StatefulHostRunner,
        listing: CodexListing,
    }

    impl CommandRunner for ListingCodex<'_> {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            self.inner.qualify(program)
        }

        fn run(
            &self,
            program: &QualifiedExecutable,
            arguments: &[&str],
            timeout: Duration,
            output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            let narrow = arguments == ["plugin", "list", "--json", "--marketplace", "aigent-hive"];
            let full = arguments == ["plugin", "list", "--json"];
            let hangs = match self.listing {
                CodexListing::FullHangs => full,
                CodexListing::OldArguments => false,
                CodexListing::BothHang => full || narrow,
            };
            if hangs {
                self.inner
                    .calls
                    .lock()
                    .expect("calls")
                    .push(arguments.join(" "));
                return Err(SensorError::Timeout);
            }
            if narrow && self.listing == CodexListing::OldArguments {
                return Ok(CommandOutput {
                    stderr: b"error: unexpected argument '--marketplace' found\n\nUsage: codex plugin list --json\n"
                        .to_vec(),
                    exit_code: Some(2),
                    success: false,
                    stdout: Vec::new(),
                });
            }
            self.inner.run(program, arguments, timeout, output_limit)
        }
    }

    fn full_listings(runner: &StatefulHostRunner) -> usize {
        let calls = runner.calls.lock().expect("calls");
        calls
            .iter()
            .filter(|call| *call == "plugin list --json")
            .count()
    }

    #[test]
    fn codex_updates_while_its_full_plugin_listing_hangs() {
        // OV170-260 CP-1 and CP-3: the first install has no Hive marketplace yet, and the
        // fixture refuses the narrow listing until it is registered.
        let temporary = tempdir().expect("tempdir");
        let inner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let codex = ListingCodex {
            inner: &inner,
            listing: CodexListing::FullHangs,
        };
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &codex).expect("first install");
        execute(UserOperation::Update, &arguments, &codex).expect("update");
        assert_eq!(inner.external_state(), (true, true));
        assert_eq!(full_listings(&inner), 0);
    }

    #[test]
    fn an_older_codex_without_the_marketplace_option_gets_the_full_listing() {
        // OV170-260 CP-2.
        let temporary = tempdir().expect("tempdir");
        let inner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let codex = ListingCodex {
            inner: &inner,
            listing: CodexListing::OldArguments,
        };
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &codex).expect("install");
        assert_eq!(inner.external_state(), (true, true));
        assert!(full_listings(&inner) > 0);
    }

    #[test]
    fn a_codex_that_hangs_on_both_listings_is_unresponsive_and_not_asked_again() {
        // OV170-260 change 2: a timeout never falls back to the full listing.
        let temporary = tempdir().expect("tempdir");
        let inner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &inner).expect("install");
        let before = fs::read(temporary.path().join(".hive/install/codex.json")).expect("record");
        let codex = ListingCodex {
            inner: &inner,
            listing: CodexListing::BothHang,
        };
        let error = execute(UserOperation::Update, &arguments, &codex)
            .err()
            .expect("no listing answers");
        assert!(
            is_unresponsive_host_probe(error.message()),
            "{}",
            error.message()
        );
        assert_eq!(full_listings(&inner), 0);
        assert_eq!(
            fs::read(temporary.path().join(".hive/install/codex.json")).expect("record"),
            before
        );
    }

    #[test]
    fn an_install_notes_its_exact_version_and_a_direct_update_clears_the_pending_host() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let user_root = temporary.path().canonicalize().expect("canonical root");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let command = UserCommandArguments {
            hosts: vec![UserHost::Codex],
            mode: UserMode::Apply,
            user_root: user_root.clone(),
        };
        let installed = execute_command(UserOperation::Install, &command, &runner);
        assert_eq!(installed.status, "success", "{}", installed.message);
        let codex = crate::user_setup::SelectedHost::Codex;
        pending_host::park(&user_root, codex, "silent", "retry").expect("pending");
        let report = pending_host::report(&user_root);
        assert_eq!(
            report["codex"]["installed_version"],
            env!("HIVE_PACKAGE_VERSION")
        );
        assert_eq!(report["codex"]["installed_version_exact"], true);
        let updated = execute_command(UserOperation::Update, &command, &runner);
        assert_eq!(updated.status, "success", "{}", updated.message);
        assert_eq!(pending_host::pending(&user_root), Vec::new());
    }

    #[test]
    fn codex_marketplace_add_preserves_a_valid_latent_plugin_activation() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::LatentCodexPluginActivation);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);

        execute(UserOperation::Install, &arguments, &runner).expect("install");
        assert_eq!(runner.external_state(), (true, true));
        let calls = runner.calls.lock().expect("calls");
        assert!(calls
            .iter()
            .any(|call| call.starts_with("plugin marketplace add ")));
        assert!(!calls
            .iter()
            .any(|call| call == "plugin add aigent-hive@aigent-hive --json"));
        drop(calls);

        recover(&arguments, &runner).expect("recover");
        assert_eq!(runner.external_state(), (false, true));
        let calls = runner.calls.lock().expect("calls");
        assert!(!calls
            .iter()
            .any(|call| call == "plugin remove aigent-hive@aigent-hive --json"));
        assert!(calls
            .iter()
            .any(|call| call == "plugin marketplace remove aigent-hive --json"));
    }

    #[test]
    fn codex_marketplace_add_reinstalls_an_exact_stale_hive_plugin() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::StaleCodexHivePluginActivation,
        );
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);

        execute(UserOperation::Install, &arguments, &runner)
            .expect("reinstall exact stale Hive plugin");

        assert_eq!(runner.external_state(), (true, true));
        let calls = runner.calls.lock().expect("calls");
        let marketplace_add = calls
            .iter()
            .position(|call| call.starts_with("plugin marketplace add "))
            .expect("marketplace add");
        let stale_remove = calls
            .iter()
            .position(|call| call == "plugin remove aigent-hive@aigent-hive --json")
            .expect("stale plugin removal");
        let plugin_add = calls
            .iter()
            .position(|call| call == "plugin add aigent-hive@aigent-hive --json")
            .expect("plugin reinstall");
        assert!(marketplace_add < stale_remove && stale_remove < plugin_add);
    }

    #[test]
    fn claude_install_lifecycle_accepts_spaces_and_unicode() {
        let temporary = tempdir().expect("tempdir");
        let root = temporary.path().join("user space 한글");
        fs::create_dir(&root).expect("user root");
        let runner = StatefulHostRunner::new(&root, HostSabotage::None);
        let mut arguments = args(&root, UserHost::Claude, UserMode::Apply);
        let first = execute(UserOperation::Install, &arguments, &runner).expect("new install");
        let first_backup = first.data.as_ref().unwrap()["backup"].as_str().unwrap();
        let first_manifest = root.join(first_backup).join("manifest.json");
        let original_backup = fs::read(&first_manifest).expect("first backup retained");
        arguments.mode = UserMode::Validate;
        execute(UserOperation::Install, &arguments, &runner).expect("validate");
        arguments.mode = UserMode::Apply;
        let second = execute(UserOperation::Install, &arguments, &runner).expect("reinstall");
        let third = execute(UserOperation::Update, &arguments, &runner).expect("update");
        let second_backup = second.data.as_ref().unwrap()["backup"].as_str().unwrap();
        let third_backup = third.data.as_ref().unwrap()["backup"].as_str().unwrap();
        assert_ne!(first_backup, second_backup);
        assert_ne!(second_backup, third_backup);
        assert_ne!(first_backup, third_backup);
        assert_eq!(fs::read(first_manifest).unwrap(), original_backup);
        assert_eq!(runner.external_state(), (true, true));
        assert!(!root.join(".hive/install-transactions/claude.json").exists());
    }

    #[test]
    fn claude_rejection_keeps_the_first_diagnostic_and_foreign_bytes() {
        let temporary = tempdir().expect("tempdir");
        let guidance = temporary.path().join(".claude/CLAUDE.md");
        fs::create_dir_all(guidance.parent().unwrap()).unwrap();
        fs::write(&guidance, b"foreign user instructions\n").unwrap();
        let knowledge = temporary.path().join(".hive/knowledge/preserved.txt");
        fs::create_dir_all(knowledge.parent().unwrap()).unwrap();
        fs::write(&knowledge, b"user knowledge\n").unwrap();
        write_operational_setup(temporary.path(), &["claude"]);
        let config = temporary.path().join(".hive/config/user-setup.yml");
        let preferences = fs::read(&config).unwrap();
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::RejectClaudeMarketplaceSource,
        );
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("rejected source");
        assert!(error
            .message()
            .contains("reason=invalid-marketplace-source"));
        assert!(error.message().contains("exit-code=1"));
        assert!(error
            .message()
            .contains("cannot be attributed during recovery"));
        assert!(!error.message().contains("not-for-display"));
        assert_eq!(fs::read(guidance).unwrap(), b"foreign user instructions\n");
        assert_eq!(fs::read(knowledge).unwrap(), b"user knowledge\n");
        assert_eq!(fs::read(config).unwrap(), preferences);
        assert!(temporary
            .path()
            .join(".hive/install-transactions/claude.json")
            .exists());
        assert_eq!(runner.external_state(), (false, false));
    }

    #[test]
    fn host_diagnostics_classify_stderr_without_exposing_raw_output() {
        let output = CommandOutput {
            success: false,
            exit_code: Some(1),
            stdout: b"private stdout token=example-secret".to_vec(),
            stderr: b"Invalid marketplace source format. Try: owner/repo, https://..., or ./path\nprivate stderr password=example-secret".to_vec(),
        };
        let diagnostic =
            sanitized_command_diagnostic(&["plugin", "marketplace", "add", "example"], &output);
        assert!(diagnostic.contains("exit-code=1"));
        assert!(diagnostic.contains("reason=invalid-marketplace-source"));
        assert!(diagnostic.contains(&sha256_digest(&output.stdout)));
        assert!(diagnostic.contains(&sha256_digest(&output.stderr)));
        assert!(!diagnostic.contains("example-secret"));
        assert!(!diagnostic.contains("Invalid marketplace source format"));
        let unknown = CommandOutput {
            stderr: b"secret-value".to_vec(),
            exit_code: None,
            success: false,
            stdout: Vec::new(),
        };
        let diagnostic = sanitized_command_diagnostic(&["plugin", "list"], &unknown);
        assert!(diagnostic.contains("exit-code=unknown; reason=unclassified"));
        assert!(!diagnostic.contains("secret-value"));
        // Antigravity open while `agy plugin install` moves its plugin folder (Windows).
        let locked = CommandOutput {
            stderr:
                br"rename C:\Users\someone\.gemini\config\plugins\aigent-hive: Access is denied."
                    .to_vec(),
            exit_code: Some(1),
            success: false,
            stdout: Vec::new(),
        };
        let diagnostic = sanitized_command_diagnostic(&["plugin", "install", "source"], &locked);
        assert!(
            diagnostic.contains("reason=host-folder-locked"),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("someone"));
    }

    #[test]
    fn claude_activation_uses_only_native_fixed_argv() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &runner).expect("Claude install");
        let marketplace = expected_claude_marketplace_path(&arguments).expect("Claude path");
        assert_eq!(
            *runner.calls.lock().expect("calls"),
            [
                "--version".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json".to_owned(),
                format!("plugin validate {marketplace}"),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json".to_owned(),
                format!("plugin marketplace add {marketplace} --scope user"),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json".to_owned(),
                "plugin install aigent-hive@aigent-hive --scope user".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json".to_owned(),
                "plugin marketplace list --json".to_owned(),
                "plugin list --json".to_owned(),
            ]
        );
    }

    #[test]
    fn unavailable_host_cli_is_detected_before_user_files_change() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &UnavailableRunner)
                .err()
                .expect("missing host CLI");
            assert!(matches!(error, InstallError::Unsupported(_)));
            assert_eq!(fs::read_dir(temporary.path()).expect("root").count(), 0);
        }
    }

    #[test]
    fn failed_native_activation_rolls_back_active_user_files() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::FailBeforePluginMutation);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("activation failure");
        assert!(matches!(error, InstallError::Internal(_)));
        assert!(error
            .message()
            .contains("failed before its exact structured transition"));
        // The confirmed marketplace registration could not be compensated automatically,
        // so its files stay loadable until explicit recovery.
        assert!(temporary.path().join(".codex/AGENTS.md").is_file());
        assert!(temporary
            .path()
            .join(".hive/marketplaces/codex/.agents/plugins/marketplace.json")
            .is_file());
        assert_eq!(runner.external_state(), (true, false));
        assert!(temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .is_file());
        assert!(
            temporary
                .path()
                .join(".hive/backups/user-install/codex")
                .is_dir(),
            "recoverable backup remains after automatic rollback"
        );
    }

    #[test]
    fn repeated_install_skips_duplicate_marketplace_registration() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &runner).expect("first install");
        let first_call_count = runner.calls.lock().expect("calls").len();
        execute(UserOperation::Install, &arguments, &runner).expect("second install");
        let calls = runner.calls.lock().expect("calls");
        let repeated = &calls[first_call_count..];
        assert!(!repeated
            .iter()
            .any(|call| call.starts_with("plugin marketplace add ")));
        assert!(repeated
            .iter()
            .any(|call| call == "plugin add aigent-hive@aigent-hive --json"));
    }

    #[cfg(unix)]
    #[test]
    fn backup_and_recovery_preserve_exact_unix_modes() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["antigravity"]);
        fs::create_dir(temporary.path().join(".gemini")).expect("gemini");
        let guidance = temporary.path().join(".gemini/GEMINI.md");
        fs::write(&guidance, b"foreign executable guidance\n").expect("guidance");
        fs::set_permissions(&guidance, fs::Permissions::from_mode(0o700)).expect("guidance mode");
        let suppression = temporary.path().join(".hive/knowledge/suppression.yml");
        fs::create_dir_all(suppression.parent().expect("suppression parent"))
            .expect("knowledge directory");
        fs::write(&suppression, ROOT_SUPPRESSION).expect("suppression");
        fs::set_permissions(&suppression, fs::Permissions::from_mode(0o640))
            .expect("suppression mode");
        let runner = AntigravityRunner::new(temporary.path());
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &runner).expect("apply");
        let manifest: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/antigravity.json")).expect("manifest"),
        )
        .expect("manifest JSON");
        let backup = PathBuf::from(manifest.last_backup.expect("backup"));
        assert_eq!(
            fs::metadata(
                temporary
                    .path()
                    .join(&backup)
                    .join("files/.gemini/GEMINI.md")
            )
            .expect("backup guidance")
            .permissions()
            .mode()
                & 0o7777,
            0o700
        );
        assert_eq!(
            fs::metadata(
                temporary
                    .path()
                    .join(&backup)
                    .join("files/.hive/knowledge/suppression.yml")
            )
            .expect("backup suppression")
            .permissions()
            .mode()
                & 0o7777,
            0o640
        );
        recover(&arguments, &runner).expect("recover");
        assert_eq!(
            fs::metadata(&guidance)
                .expect("guidance")
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );
        assert_eq!(
            fs::metadata(&suppression)
                .expect("suppression")
                .permissions()
                .mode()
                & 0o7777,
            0o640
        );
        assert_eq!(
            fs::read(guidance).expect("recovered guidance"),
            b"foreign executable guidance\n"
        );
    }

    #[test]
    fn fresh_install_crash_recovers_from_journal_without_installed_manifest() {
        let temporary = tempdir().expect("tempdir");
        fs::create_dir(temporary.path().join(".gemini")).expect("gemini");
        fs::write(
            temporary.path().join(".gemini/GEMINI.md"),
            b"foreign guidance\n",
        )
        .expect("guidance");
        let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        let mut plan = build_plan(&arguments).expect("plan");
        apply_plan(&arguments, &mut plan, None, None, None).expect("partial apply");
        fs::remove_file(temporary.path().join(".hive/install/antigravity.json"))
            .expect("simulate crash before installed manifest activation");
        recover(&arguments, &FakeRunner::new()).expect("journal recovery");
        assert_eq!(
            fs::read(temporary.path().join(".gemini/GEMINI.md")).expect("guidance"),
            b"foreign guidance\n"
        );
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/antigravity.json")
            .exists());
    }

    #[test]
    fn apply_settles_a_journal_write_interrupted_by_an_older_hive() {
        // OV170-199: an older Hive killed while creating the transaction journal leaves the
        // claim folder with only `replacement.bin`; killed while deleting it, with only
        // `claimed.bin`. Neither copy is live, so the next apply settles the claim and starts
        // instead of stopping on "prior user installation claim requires recovery" (WSL
        // reproduction of the macOS 0.11.0 crash-leftovers cell, test.22).
        let journal_bytes = br#"{"schema_version":1,"host":"antigravity","plan_digest":"sha256:00","backup":".hive/backups/user-install/antigravity/1-1"}
"#;
        for (label, entry, bytes) in [
            ("creation not written", "replacement.bin", b"".as_slice()),
            (
                "creation partly written",
                "replacement.bin",
                b"{\"schema".as_slice(),
            ),
            (
                "creation fully written",
                "replacement.bin",
                journal_bytes.as_slice(),
            ),
            ("deletion claimed", "claimed.bin", journal_bytes.as_slice()),
        ] {
            let temporary = tempdir().expect("tempdir");
            let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            let journal = transaction_journal_relative(UserHost::Antigravity);
            let (parent, _) = capability_parent(&arguments.root_cap, &journal, true)
                .expect("journal parent")
                .expect("created parent");
            let claim_name = claim_name(&journal);
            parent.create_dir(&claim_name).expect("claim");
            let claim = parent.open_dir_nofollow(&claim_name).expect("claim dir");
            stage_file(
                &claim,
                entry,
                bytes,
                installed_file_permissions(false),
                &journal,
            )
            .expect("leftover object");
            drop(claim);

            let mut plan = build_plan(&arguments).expect("plan");
            apply_plan(&arguments, &mut plan, None, None, None)
                .unwrap_or_else(|error| panic!("{label}: {}", error.message()));
            assert!(
                parent.symlink_metadata(&claim_name).is_err(),
                "{label}: claim removed"
            );
            let journal: UserTransactionJournal = serde_json::from_slice(
                &fs::read(temporary.path().join(&journal)).expect("new journal"),
            )
            .expect("journal JSON");
            assert_ne!(
                journal.backup, ".hive/backups/user-install/antigravity/1-1",
                "{label}: the leftover never became the live journal"
            );
        }
    }

    #[test]
    fn recovery_restores_a_backup_manifest_moved_aside_by_an_interrupted_rewrite() {
        // OV170-199: an older Hive killed while rewriting the backup manifest leaves it as
        // `claimed.bin` in a claim folder, so the journal points at a backup without
        // `manifest.json`. Recovery puts the earlier manifest back, drops any unfinished
        // copy and recovers, instead of failing with "user backup manifest is missing"
        // (macOS 0.11.0 crash-leftovers cell, test.22).
        for (label, staged) in [
            ("nothing staged", None),
            ("partly staged", Some(b"{\"schema".as_slice())),
        ] {
            let temporary = tempdir().expect("tempdir");
            fs::create_dir(temporary.path().join(".gemini")).expect("gemini");
            fs::write(
                temporary.path().join(".gemini/GEMINI.md"),
                b"foreign guidance\n",
            )
            .expect("guidance");
            let arguments = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
            let mut plan = build_plan(&arguments).expect("plan");
            apply_plan(&arguments, &mut plan, None, None, None).expect("partial apply");
            let journal: UserTransactionJournal = serde_json::from_slice(
                &fs::read(
                    temporary
                        .path()
                        .join(transaction_journal_relative(UserHost::Antigravity)),
                )
                .expect("journal"),
            )
            .expect("journal JSON");
            let manifest = PathBuf::from(&journal.backup).join("manifest.json");
            let prior = fs::read(temporary.path().join(&manifest)).expect("backup manifest");
            let (parent, destination) = capability_parent(&arguments.root_cap, &manifest, false)
                .expect("backup parent")
                .expect("existing backup");
            let claim_name = claim_name(&manifest);
            parent.create_dir(&claim_name).expect("claim");
            let claim = parent.open_dir_nofollow(&claim_name).expect("claim dir");
            parent
                .rename(&destination, &claim, OsStr::new("claimed.bin"))
                .expect("claim manifest");
            if let Some(staged) = staged {
                stage_file(
                    &claim,
                    "replacement.bin",
                    staged,
                    installed_file_permissions(false),
                    &manifest,
                )
                .expect("unfinished rewrite");
            }
            drop(claim);

            recover(&arguments, &FakeRunner::new())
                .unwrap_or_else(|error| panic!("{label}: {}", error.message()));
            assert_eq!(
                fs::read(temporary.path().join(".gemini/GEMINI.md")).expect("guidance"),
                b"foreign guidance\n",
                "{label}: prior guidance restored"
            );
            assert_eq!(
                fs::read(temporary.path().join(&manifest)).expect("restored manifest"),
                prior,
                "{label}: earlier manifest back in place"
            );
            assert!(
                parent.symlink_metadata(&claim_name).is_err(),
                "{label}: claim removed"
            );
            assert!(!temporary
                .path()
                .join(transaction_journal_relative(UserHost::Antigravity))
                .exists());
        }
    }

    #[test]
    fn ambiguous_host_mutations_are_not_compensated() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::FailBeforePluginMutation);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("activation failure");
        assert!(matches!(error, InstallError::Internal(_)));
        assert_eq!(runner.external_state(), (true, false));
        let calls = runner.calls.lock().expect("calls");
        assert!(!calls
            .iter()
            .any(|call| call == "plugin marketplace remove aigent-hive --json"));
        assert!(!calls
            .iter()
            .any(|call| call == "plugin remove aigent-hive@aigent-hive --json"));
    }

    #[test]
    fn every_mutation_has_an_explicit_qualified_compensation_surface() {
        for mutation in [
            HostMutation::CodexMarketplaceAdded,
            HostMutation::CodexPluginAdded,
            HostMutation::CodexPluginRefreshed,
        ] {
            assert_eq!(
                compensation_surface(mutation),
                HostCompensationSurface::CodexStructuredJson
            );
        }
        for mutation in [
            HostMutation::ClaudeMarketplaceAdded,
            HostMutation::ClaudePluginInstalled,
            HostMutation::ClaudeMarketplaceRefreshed,
            HostMutation::ClaudePluginRefreshed,
        ] {
            assert_eq!(
                compensation_surface(mutation),
                HostCompensationSurface::ClaudeStructuredJson
            );
        }
    }

    #[test]
    fn codex_probe_parsers_accept_real_shapes_and_reject_ambiguous_duplicates() {
        let marketplace = br#"{
          "marketplaces": [{
            "name": "aigent-hive",
            "root": "/tmp/.hive/marketplaces/codex",
            "marketplaceSource": {"sourceType": "local", "source": "/tmp/source"}
          }]
        }"#;
        assert_eq!(
            parse_codex_marketplace_state(marketplace).expect("marketplace state"),
            Some(CodexMarketplaceState {
                root: normalize_host_path("/tmp/.hive/marketplaces/codex")
            })
        );
        let plugin = br#"{
          "installed": [{
            "pluginId": "aigent-hive@aigent-hive",
            "name": "aigent-hive",
            "marketplaceName": "aigent-hive",
            "version": "0.7.0",
            "installed": true,
            "enabled": true,
            "source": {"source": "local", "path": "/tmp/plugin"},
            "marketplaceSource": {"sourceType": "local", "source": "/tmp/source"}
          }],
          "available": []
        }"#;
        assert_eq!(
            parse_codex_plugin_state(plugin).expect("plugin state"),
            Some(CodexPluginState {
                version: "0.7.0".to_owned(),
                enabled: true,
                source_path: normalize_host_path("/tmp/plugin"),
                marketplace_source: normalize_host_path("/tmp/source")
            })
        );
        let duplicate = br#"{"marketplaces":[
          {"name":"aigent-hive","root":"/tmp/a"},
          {"name":"aigent-hive","root":"/tmp/b"}
        ]}"#;
        assert!(parse_codex_marketplace_state(duplicate).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn codex_probe_normalizes_windows_verbatim_paths() {
        assert_eq!(
            normalize_host_path(r"\\?\C:\Users\hive\marketplace"),
            r"C:\Users\hive\marketplace"
        );
        assert_eq!(
            normalize_host_path(r"\\?\UNC\server\share\marketplace"),
            r"\\server\share\marketplace"
        );
    }

    #[test]
    fn claude_probe_parsers_accept_documented_shapes_and_reject_ambiguous_duplicates() {
        let marketplace = br#"[{
          "name": "aigent-hive",
          "source": "directory",
          "path": "/tmp/.hive/marketplaces/claude",
          "installLocation": "/tmp/.claude/plugins/marketplaces/aigent-hive"
        }]"#;
        assert_eq!(
            parse_claude_marketplace_state(marketplace).expect("marketplace state"),
            Some(ClaudeMarketplaceState {
                source: "directory".to_owned(),
                path: normalize_host_path("/tmp/.hive/marketplaces/claude")
            })
        );
        let plugin = br#"[{
          "id": "aigent-hive@aigent-hive",
          "version": "0.7.0",
          "scope": "user",
          "enabled": true,
          "status": "enabled"
        }]"#;
        assert_eq!(
            parse_claude_plugin_state(plugin).expect("plugin state"),
            Some(ClaudePluginState {
                version: "0.7.0".to_owned(),
                enabled: true,
                scope: "user".to_owned()
            })
        );
        let duplicate = br#"[
          {"name":"aigent-hive","source":"directory","path":"/tmp/a"},
          {"name":"aigent-hive","source":"directory","path":"/tmp/b"}
        ]"#;
        assert!(parse_claude_marketplace_state(duplicate).is_err());
    }

    #[test]
    fn crashes_before_forward_mutation_remain_pending() {
        for sabotage in [
            HostSabotage::FailBeforeMarketplaceMutation,
            HostSabotage::FailBeforePluginMutation,
        ] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(temporary.path(), sabotage);
            let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("forward failure");
            assert!(matches!(error, InstallError::Internal(_)));
            assert!(temporary
                .path()
                .join(".hive/install-transactions/codex.json")
                .is_file());
        }
    }

    #[test]
    fn unchanged_forward_prestate_recovers_without_adopting_an_unobserved_mutation() {
        for host in [UserHost::Codex, UserHost::Claude] {
            for sabotage in [
                HostSabotage::FailBeforeMarketplaceMutation,
                HostSabotage::FailBeforePluginMutation,
            ] {
                let temporary = tempdir().unwrap();
                let runner = StatefulHostRunner::new(temporary.path(), sabotage);
                let arguments = args(temporary.path(), host, UserMode::Apply);
                assert!(execute(UserOperation::Install, &arguments, &runner).is_err());
                recover(&arguments, &runner).expect("exact unchanged prestate can be restored");
                assert_eq!(runner.external_state(), (false, false));
                assert!(!temporary
                    .path()
                    .join(format!(".hive/install-transactions/{}.json", host.as_str()))
                    .exists());
            }
        }
    }

    #[test]
    fn concurrent_drift_before_first_host_mutation_is_preserved_for_both_hosts() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner =
                StatefulHostRunner::new(temporary.path(), HostSabotage::DriftBeforeFirstMutation);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("pre-command drift");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_eq!(runner.external_state(), (true, false));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls.iter().any(|call| {
                call.starts_with("plugin marketplace add ")
                    || call == "plugin add aigent-hive@aigent-hive --json"
                    || call == "plugin install aigent-hive@aigent-hive --scope user"
            }));
            assert!(!temporary
                .path()
                .join(format!(".hive/install-transactions/{}.json", host.as_str()))
                .exists());
        }
    }

    #[test]
    fn concurrent_drift_before_later_host_mutation_blocks_safe_recovery() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner =
                StatefulHostRunner::new(temporary.path(), HostSabotage::DriftBeforeSecondMutation);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("later-command drift");
            assert!(matches!(error, InstallError::Internal(_)));
            assert_eq!(runner.external_state(), (true, true));
            let journal = temporary
                .path()
                .join(format!(".hive/install-transactions/{}.json", host.as_str()));
            assert!(journal.is_file());
            let before_recovery = runner.calls.lock().expect("calls").len();
            let recovery_error = recover(&args(temporary.path(), host, UserMode::Recover), &runner)
                .err()
                .expect("recovery must preserve drift");
            assert!(matches!(recovery_error, InstallError::Conflict(_)));
            assert_eq!(runner.external_state(), (true, true));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls[before_recovery..].iter().any(|call| {
                call.contains(" remove ")
                    || call.starts_with("plugin remove ")
                    || call.starts_with("plugin uninstall ")
            }));
            // ADR-0031: the record is set aside instead of blocking later updates.
            assert!(!journal.exists());
        }
    }

    #[test]
    fn concurrent_drift_before_later_compensation_preserves_external_state_and_evidence() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(
                temporary.path(),
                HostSabotage::DriftBeforeLaterCompensation,
            );
            let arguments = args(temporary.path(), host, UserMode::Apply);
            execute(UserOperation::Install, &arguments, &runner).expect("install");
            let ownership: UserOwnershipManifest = serde_json::from_slice(
                &fs::read(
                    temporary
                        .path()
                        .join(format!(".hive/install/{}.json", host.as_str())),
                )
                .expect("ownership manifest"),
            )
            .expect("ownership JSON");
            let backup_relative = PathBuf::from(ownership.last_backup.expect("backup"));
            let before_recovery = runner.calls.lock().expect("calls").len();
            let error = recover(&arguments, &runner)
                .err()
                .expect("compensation drift");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_eq!(runner.external_state(), (true, true));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls[before_recovery..]
                .iter()
                .any(|call| call.contains("marketplace remove")));
            // ADR-0031: an explicit recovery of a finished install keeps the backup in place.
            let backup: UserBackupManifest = serde_json::from_slice(
                &fs::read(
                    temporary
                        .path()
                        .join(&backup_relative)
                        .join("manifest.json"),
                )
                .expect("backup manifest"),
            )
            .expect("backup JSON");
            assert!(backup.pending_host_transition.is_none());
            match backup.host_owned_state.expect("owned state evidence") {
                HostStateSnapshot::Codex(state) => assert!(state.plugin.is_none()),
                HostStateSnapshot::Claude(state) => assert!(state.plugin.is_none()),
                HostStateSnapshot::Antigravity(_) => panic!("unexpected Antigravity state"),
            }
        }
    }

    #[test]
    fn foreign_exact_after_transport_failure_is_never_attributed() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner =
                StatefulHostRunner::new(temporary.path(), HostSabotage::ForeignAfterFailedForward);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("ambiguous foreign transition");
            assert!(matches!(error, InstallError::Internal(_)));
            assert_eq!(runner.external_state(), (true, false));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls.iter().any(|call| call.contains("marketplace remove")));
            assert!(temporary
                .path()
                .join(format!(".hive/install-transactions/{}.json", host.as_str()))
                .is_file());
            let backup = transaction_backup(temporary.path(), host);
            assert!(backup.host_owned_state.is_none());
            assert!(backup.pending_host_transition.is_some());
        }
    }

    #[test]
    fn recover_removes_only_a_dangling_hive_codex_marketplace_after_a_failed_probe() {
        let temporary = tempdir().expect("tempdir");
        let knowledge = temporary.path().join(".hive/knowledge/Wiki/user-note.md");
        let preferences = temporary.path().join(".hive/config/user-preferences.json");
        fs::create_dir_all(knowledge.parent().expect("knowledge parent"))
            .expect("knowledge parent");
        fs::create_dir_all(preferences.parent().expect("preferences parent"))
            .expect("preferences parent");
        fs::write(&knowledge, b"# user knowledge\n").expect("knowledge");
        fs::write(&preferences, b"{\"persona\":\"strict\"}\n").expect("preferences");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingCodexMarketplace);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);

        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("failed Codex probe");
        assert!(matches!(error, InstallError::Internal(_)));
        let journal = temporary
            .path()
            .join(".hive/install-transactions/codex.json");
        assert!(journal.is_file());
        assert_eq!(runner.external_state(), (true, false));
        assert!(!temporary
            .path()
            .join(".hive/marketplaces/codex/.agents/plugins/marketplace.json")
            .exists());

        let recovered = recover(&arguments, &runner).expect("recover dangling marketplace");

        assert_eq!(recovered.code, "hive.user-install-recovered");
        assert_eq!(runner.external_state(), (false, false));
        assert!(!journal.exists());
        assert_eq!(
            fs::read(&knowledge).expect("knowledge retained"),
            b"# user knowledge\n"
        );
        assert_eq!(
            fs::read(&preferences).expect("preferences retained"),
            b"{\"persona\":\"strict\"}\n"
        );
        let calls = runner.calls.lock().expect("calls");
        assert!(calls
            .iter()
            .any(|call| call == "plugin marketplace remove aigent-hive --json"));
        assert!(!calls
            .iter()
            .any(|call| call == "plugin remove aigent-hive@aigent-hive --json"));
    }

    #[test]
    fn claude_install_replaces_a_dangling_unowned_aigent_hive_marketplace() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);

        execute(UserOperation::Install, &arguments, &runner).expect("install");

        assert_eq!(runner.external_state(), (true, true));
        assert!(!*runner.claude_marketplace_dangling.lock().expect("dangling"));
        let calls = runner.calls.lock().expect("calls");
        let position = |expected: &str| {
            calls
                .iter()
                .position(|call| call == expected)
                .unwrap_or_else(|| panic!("missing call: {expected}"))
        };
        let uninstall = position("plugin uninstall aigent-hive@aigent-hive --scope user");
        let remove = position("plugin marketplace remove aigent-hive");
        let add = calls
            .iter()
            .position(|call| call.starts_with("plugin marketplace add "))
            .expect("marketplace add");
        let install = position("plugin install aigent-hive@aigent-hive --scope user");
        assert!(uninstall < remove && remove < add && add < install);
    }

    #[test]
    fn claude_install_keeps_rejecting_an_aigent_hive_marketplace_at_an_existing_path() {
        let temporary = tempdir().expect("tempdir");
        fs::create_dir_all(temporary.path().join("deleted-temp/marketplaces/claude"))
            .expect("existing foreign marketplace path");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);

        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("existing foreign source");

        assert_eq!(
            error.message(),
            "Claude aigent-hive marketplace is bound to an unexpected source"
        );
        assert_eq!(runner.external_state(), (true, true));
        assert!(runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .all(|call| !call.contains(" remove ") && !call.contains(" uninstall ")));
    }

    #[test]
    fn claude_dry_run_reports_the_dangling_marketplace_it_will_remove() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::DryRun);

        let result = execute(UserOperation::Install, &arguments, &runner).expect("dry run");

        assert!(result.message.contains("will remove the unloadable Claude"));
        assert!(
            result.data.as_ref().expect("data")["dangling_claude_marketplace_removal"]
                .as_str()
                .is_some_and(|path| path.ends_with("claude"))
        );
        assert_eq!(runner.external_state(), (true, true));
    }

    #[test]
    fn claude_dangling_uninstall_failure_aborts_before_removing_the_marketplace() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);
        *runner.compensation_failures.lock().expect("failures") = 1;
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);

        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("uninstall failure");

        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(runner.external_state(), (true, true));
        assert!(*runner.claude_marketplace_dangling.lock().expect("dangling"));
        assert!(runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .all(|call| !call.contains("marketplace remove")));
    }

    #[cfg(windows)]
    #[test]
    fn claude_dangling_marketplace_on_an_unreachable_drive_is_refused() {
        let temporary = tempdir().expect("tempdir");
        let missing_drive = (b'D'..=b'Z')
            .rev()
            .map(|letter| format!("{}:\\", char::from(letter)))
            .find(|root| fs::metadata(root).is_err())
            .expect("an unused drive letter");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);
        *runner.claude_dangling_path.lock().expect("dangling path") =
            PathBuf::from(format!("{missing_drive}Temp\\marketplaces\\claude"));
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);

        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("unreachable volume");

        assert_eq!(
            error.message(),
            "Claude aigent-hive marketplace is bound to an unexpected source"
        );
        assert_eq!(runner.external_state(), (true, true));
        assert!(runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .all(|call| !call.contains(" remove ") && !call.contains(" uninstall ")));
    }

    #[test]
    fn claude_install_keeps_rejecting_a_dangling_marketplace_when_hive_owns_claude() {
        let temporary = tempdir().expect("tempdir");
        // A real record: a damaged one is rebuilt, and without Hive files nothing is owned.
        execute(
            UserOperation::Install,
            &args(temporary.path(), UserHost::Claude, UserMode::Apply),
            &StatefulHostRunner::new(temporary.path(), HostSabotage::None),
        )
        .expect("owned install");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::DanglingClaudeMarketplace);
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);

        assert!(execute(UserOperation::Install, &arguments, &runner).is_err());
        assert_eq!(runner.external_state(), (true, true));
        assert!(runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .all(|call| !call.contains(" remove ") && !call.contains(" uninstall ")));
    }

    #[test]
    fn crash_before_command_then_foreign_exact_state_stays_unresolved() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(
                temporary.path(),
                HostSabotage::FailBeforeMarketplaceMutation,
            );
            let arguments = args(temporary.path(), host, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("command crash");
            assert!(matches!(error, InstallError::Internal(_)));
            runner.seed_marketplace_only();
            let (archived, _) = archived_transaction(temporary.path(), host);
            let before_recovery = runner.calls.lock().expect("calls").len();
            let recovery = recover(&args(temporary.path(), host, UserMode::Recover), &runner)
                .err()
                .expect("pending transition cannot be inferred");
            assert!(matches!(recovery, InstallError::Conflict(_)));
            assert_eq!(runner.external_state(), (true, false));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls[before_recovery..]
                .iter()
                .any(|call| call.contains("marketplace remove")));
            // ADR-0031: the unresolved record is set aside with its evidence, not kept open.
            assert_archived_with_prompt(temporary.path(), host, &archived, recovery.message());
            let backup = archived_backup(temporary.path(), &archived);
            assert!(backup.host_owned_state.is_none());
            assert!(backup.pending_host_transition.is_some());
        }
    }

    #[test]
    fn foreign_exact_after_ambiguous_compensation_is_never_authorized() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(
                temporary.path(),
                HostSabotage::ForeignAfterFailedCompensation,
            );
            let arguments = args(temporary.path(), host, UserMode::Apply);
            execute(UserOperation::Install, &arguments, &runner).expect("install");
            let error = recover(&args(temporary.path(), host, UserMode::Recover), &runner)
                .err()
                .expect("ambiguous inverse");
            assert!(matches!(error, InstallError::Internal(_)));
            assert_eq!(runner.external_state(), (true, false));
            let (archived, _) = archived_transaction(temporary.path(), host);
            let before_retry = runner.calls.lock().expect("calls").len();
            let retry = recover(&args(temporary.path(), host, UserMode::Recover), &runner)
                .err()
                .expect("pending inverse remains manual");
            assert!(matches!(retry, InstallError::Conflict(_)));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls[before_retry..]
                .iter()
                .any(|call| call.contains("marketplace remove")));
            // ADR-0031: the manual case is handed to an AI agent; the record is set aside.
            assert_archived_with_prompt(temporary.path(), host, &archived, retry.message());
            let backup = archived_backup(temporary.path(), &archived);
            assert!(backup.pending_host_transition.is_some());
            match backup
                .host_owned_state
                .expect("success-confirmed ownership")
            {
                HostStateSnapshot::Codex(state) => assert!(state.plugin.is_some()),
                HostStateSnapshot::Claude(state) => assert!(state.plugin.is_some()),
                HostStateSnapshot::Antigravity(_) => panic!("unexpected Antigravity state"),
            }
        }
    }

    #[test]
    fn plugin_manifests_carry_the_package_version_so_hosts_tell_channels_apart() {
        // OV170-241: a numbered test, the stable release and a developer build each name
        // their own version, as npm keeps `0.17.0-test.N` apart from `0.17.0`.
        let stable = env!("CARGO_PKG_VERSION");
        let test = format!("{stable}-test.25");
        let dev = format!("{stable}-dev");
        // A build that is not the stable release also says so in plain words where hosts show
        // the description, since the version field takes only a version string.
        let labelled = |source: &serde_json::Value, key: &str, version: &str| {
            let plain = source[key].as_str().expect("source description");
            if version == stable {
                json!(plain)
            } else {
                json!(format!("[TEST BUILD {version}] {plain}"))
            }
        };
        for manifest in [CLAUDE_PLUGIN_MANIFEST, ANTIGRAVITY_PLUGIN_MANIFEST] {
            let source: serde_json::Value =
                serde_json::from_slice(manifest).expect("source manifest JSON");
            assert_eq!(source["version"], stable);
            for version in [test.as_str(), stable, dev.as_str()] {
                let stamped: serde_json::Value =
                    serde_json::from_slice(&stamp_plugin_manifest_version(manifest, version))
                        .expect("stamped manifest JSON");
                let mut expected = source.clone();
                expected["version"] = json!(version);
                expected["description"] = labelled(&source, "description", version);
                assert_eq!(
                    stamped, expected,
                    "only the version and the test mark change"
                );
            }
        }
        let codex: serde_json::Value =
            serde_json::from_slice(CODEX_PLUGIN_MANIFEST).expect("Codex manifest JSON");
        for version in [test.as_str(), stable, dev.as_str()] {
            let written: serde_json::Value = serde_json::from_slice(
                &label_plugin_manifest_descriptions(CODEX_PLUGIN_MANIFEST, version),
            )
            .expect("labelled Codex manifest JSON");
            let mut expected = codex.clone();
            expected["description"] = labelled(&codex, "description", version);
            expected["interface"]["shortDescription"] =
                labelled(&codex["interface"], "shortDescription", version);
            assert_eq!(
                written, expected,
                "Codex keeps its version; only the test mark changes"
            );
        }
        assert_eq!(
            label_plugin_manifest_descriptions(CODEX_PLUGIN_MANIFEST, stable),
            CODEX_PLUGIN_MANIFEST,
            "the stable release keeps the source bytes"
        );
        let marketplace = |version: &str| -> serde_json::Value {
            serde_json::from_slice(&render_claude_marketplace_for(version))
                .expect("marketplace JSON")
        };
        assert_eq!(
            marketplace(&test)["plugins"][0]["description"],
            json!(format!(
                "[TEST BUILD {test}] Initialize and maintain project-local Aigent Hive harnesses."
            ))
        );
        assert_eq!(
            marketplace(stable)["plugins"][0]["description"],
            json!("Initialize and maintain project-local Aigent Hive harnesses.")
        );
        assert_ne!(
            render_claude_marketplace_for(&test),
            render_claude_marketplace_for(stable)
        );
        assert_eq!(
            render_claude_marketplace(),
            render_claude_marketplace_for(env!("HIVE_PACKAGE_VERSION"))
        );
    }

    #[test]
    fn claude_refresh_reinstalls_the_plugin_so_a_stale_copy_is_replaced() {
        // OV170-241: Claude Code skips `plugin update` for an unchanged version and reuses a
        // cache folder already named after the new one. A refresh therefore removes and
        // installs the plugin, never `plugin update`.
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        runner.seed_installed_codex_state();
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);
        execute(UserOperation::Update, &arguments, &runner).expect("update");
        let calls = runner.calls.lock().expect("calls").clone();
        let position = |wanted: &str| calls.iter().position(|call| call == wanted);
        let refresh =
            position("plugin marketplace update aigent-hive").expect("marketplace refresh");
        let uninstall =
            position("plugin uninstall aigent-hive@aigent-hive --scope user").expect("uninstall");
        let install =
            position("plugin install aigent-hive@aigent-hive --scope user").expect("install");
        assert!(refresh < uninstall && uninstall < install, "{calls:?}");
        assert!(
            !calls.iter().any(|call| call.starts_with("plugin update ")),
            "{calls:?}"
        );
        assert_eq!(runner.external_state(), (true, true));
        let marketplace = temporary.path().join(".hive/marketplaces/claude");
        let plugin: serde_json::Value = serde_json::from_slice(
            &fs::read(marketplace.join("plugins/aigent-hive/.claude-plugin/plugin.json"))
                .expect("Claude plugin manifest"),
        )
        .expect("Claude plugin JSON");
        assert_eq!(plugin["version"], env!("HIVE_PACKAGE_VERSION"));
        let listed: serde_json::Value = serde_json::from_slice(
            &fs::read(marketplace.join(".claude-plugin/marketplace.json"))
                .expect("Claude marketplace"),
        )
        .expect("Claude marketplace JSON");
        assert_eq!(
            listed["plugins"][0]["version"],
            env!("HIVE_PACKAGE_VERSION")
        );
    }

    /// Claude Code 2.1.352 as observed for OV170-241: `plugin update` registers the version the
    /// Hive marketplace file names, and `plugin list --json` reports it.
    struct ClaudeVersionRunner {
        root: PathBuf,
        version: Mutex<String>,
        calls: Mutex<Vec<String>>,
    }

    impl CommandRunner for ClaudeVersionRunner {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            Ok(QualifiedExecutable::synthetic(program))
        }

        fn run(
            &self,
            _program: &QualifiedExecutable,
            arguments: &[&str],
            _timeout: Duration,
            _output_limit: usize,
        ) -> Result<CommandOutput, SensorError> {
            let command = arguments.join(" ");
            self.calls.lock().expect("calls").push(command.clone());
            let stdout = match command.as_str() {
                "plugin marketplace list --json" => serde_json::to_vec(&json!([{
                    "name": "aigent-hive",
                    "source": "directory",
                    "path": self.root.join(".hive/marketplaces/claude")
                }]))
                .expect("marketplace JSON"),
                "plugin list --json" => serde_json::to_vec(&json!([{
                    "id": "aigent-hive@aigent-hive",
                    "version": *self.version.lock().expect("version"),
                    "scope": "user",
                    "enabled": true
                }]))
                .expect("plugin JSON"),
                "plugin marketplace update aigent-hive" => Vec::new(),
                "plugin update aigent-hive@aigent-hive --scope user" => {
                    let listed: serde_json::Value = serde_json::from_slice(
                        &fs::read(
                            self.root
                                .join(".hive/marketplaces/claude/.claude-plugin/marketplace.json"),
                        )
                        .expect("marketplace file"),
                    )
                    .expect("marketplace file JSON");
                    listed["plugins"][0]["version"]
                        .as_str()
                        .expect("listed version")
                        .clone_into(&mut self.version.lock().expect("version"));
                    Vec::new()
                }
                other => panic!("unexpected Claude command: {other}"),
            };
            Ok(CommandOutput {
                stdout,
                ..successful_output()
            })
        }
    }

    #[test]
    fn claude_rollback_realigns_the_plugin_to_the_restored_version() {
        // OV170-241: compensation reinstalls from the newer files before they are restored, so
        // after the restore Hive registers the earlier version again.
        let temporary = tempdir().expect("tempdir");
        let marketplace = temporary
            .path()
            .join(".hive/marketplaces/claude/.claude-plugin");
        fs::create_dir_all(&marketplace).expect("marketplace folder");
        let earlier = format!("{}-test.24", env!("CARGO_PKG_VERSION"));
        let newer = format!("{}-test.25", env!("CARGO_PKG_VERSION"));
        fs::write(
            marketplace.join("marketplace.json"),
            render_claude_marketplace_for(&earlier),
        )
        .expect("restored marketplace");
        let runner = ClaudeVersionRunner {
            root: temporary.path().canonicalize().expect("canonical root"),
            version: Mutex::new(newer.clone()),
            calls: Mutex::default(),
        };
        let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);
        let backup: UserBackupManifest = serde_json::from_value(json!({
            "schema_version": 1,
            "host": "claude",
            "plan_digest": "sha256:test",
            "entries": [],
            "claude_state_before": {
                "marketplace": null,
                "plugin": {"version": earlier, "enabled": true, "scope": "user"}
            }
        }))
        .expect("backup");
        let executable = QualifiedExecutable::synthetic("claude");
        realign_claude_plugin_version(&arguments, &backup, Some(&executable), &runner)
            .expect("realigned");
        assert_eq!(*runner.version.lock().expect("version"), earlier);
        assert!(runner
            .calls
            .lock()
            .expect("calls")
            .contains(&"plugin update aigent-hive@aigent-hive --scope user".to_owned()));

        runner.calls.lock().expect("calls").clear();
        realign_claude_plugin_version(&arguments, &backup, Some(&executable), &runner)
            .expect("already at the earlier version");
        assert!(!runner
            .calls
            .lock()
            .expect("calls")
            .iter()
            .any(|call| call.starts_with("plugin update ")));

        fs::write(
            marketplace.join("marketplace.json"),
            render_claude_marketplace_for(&newer),
        )
        .expect("marketplace that was not restored");
        newer.clone_into(&mut runner.version.lock().expect("version"));
        let error = realign_claude_plugin_version(&arguments, &backup, Some(&executable), &runner)
            .expect_err("a version that cannot return is reported");
        assert!(error.message().contains("run hive update again"));
    }

    #[test]
    fn codex_refresh_ambiguity_remains_unresolved_despite_equal_probe() {
        for sabotage in [
            HostSabotage::FailBeforePluginMutation,
            HostSabotage::FailAfterPluginMutation,
        ] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(temporary.path(), sabotage);
            runner.seed_installed_codex_state();
            let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
            let error = execute(UserOperation::Update, &arguments, &runner)
                .err()
                .expect("ambiguous refresh remains unresolved");
            assert!(matches!(error, InstallError::Internal(_)));
            assert_eq!(runner.external_state(), (true, true));
            assert!(temporary
                .path()
                .join(".hive/install-transactions/codex.json")
                .is_file());
        }
    }

    #[test]
    fn codex_recovery_preserves_unowned_post_install_drift() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        runner.seed_installed_codex_state();
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Update, &arguments, &runner).expect("update");
        let manifest: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/codex.json")).expect("manifest"),
        )
        .expect("manifest JSON");
        let backup = manifest.last_backup.expect("backup");
        runner.clear_codex_state();
        let error = recover(&arguments, &runner)
            .err()
            .expect("unowned drift must block recovery");
        assert!(matches!(error, InstallError::Conflict(_)));
        assert_eq!(runner.external_state(), (false, false));
        assert!(temporary
            .path()
            .join(&backup)
            .join("manifest.json")
            .is_file());
        // ADR-0031: the backup stays the install's last one, with the agent prompt beside it,
        // and the recovery journal written for this attempt does not stay open.
        let prompt = Path::new(&backup).join(AGENT_PROMPT_FILE);
        assert!(temporary.path().join(&prompt).is_file());
        assert!(error.message().contains(&portable(&prompt)));
        assert!(!has_open_transaction(&arguments).expect("transaction state"));
    }

    #[test]
    fn claude_all_four_ambiguous_mutation_windows_remain_unresolved() {
        for sabotage in [
            HostSabotage::FailAfterMarketplaceMutation,
            HostSabotage::FailAfterPluginMutation,
        ] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(temporary.path(), sabotage);
            let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);
            let error = execute(UserOperation::Install, &arguments, &runner)
                .err()
                .expect("fresh ambiguity remains unresolved");
            assert!(matches!(error, InstallError::Internal(_)));
            assert!(temporary
                .path()
                .join(".hive/install-transactions/claude.json")
                .is_file());
        }
        for sabotage in [
            HostSabotage::FailAfterMarketplaceMutation,
            HostSabotage::FailAfterPluginMutation,
        ] {
            let temporary = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(temporary.path(), sabotage);
            runner.seed_installed_codex_state();
            let arguments = args(temporary.path(), UserHost::Claude, UserMode::Apply);
            let error = execute(UserOperation::Update, &arguments, &runner)
                .err()
                .expect("refresh ambiguity remains unresolved");
            assert!(matches!(error, InstallError::Internal(_)));
            assert_eq!(runner.external_state(), (true, true));
            assert!(temporary
                .path()
                .join(".hive/install-transactions/claude.json")
                .is_file());
        }
    }

    #[test]
    fn crash_after_inverse_success_remains_unresolved_without_command_success() {
        let temporary = tempdir().expect("tempdir");
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::CrashAfterPluginInverse);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("inverse crash");
        assert!(matches!(error, InstallError::Internal(_)));
        assert_eq!(runner.external_state(), (true, false));
        assert!(temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .is_file());
        let retry = recover(
            &args(temporary.path(), UserHost::Codex, UserMode::Recover),
            &runner,
        )
        .err()
        .expect("pending inverse remains unresolved");
        assert!(matches!(retry, InstallError::Conflict(_)));
    }

    #[test]
    fn post_activation_package_validation_failure_rolls_back_every_boundary() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::DeleteInstalledSkill);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("validation failure");
        assert!(matches!(error, InstallError::Verification(_)));
        assert_eq!(runner.external_state(), (false, false));
        assert!(!temporary.path().join(".codex/AGENTS.md").exists());
        assert!(!temporary.path().join(".hive/install/codex.json").exists());
    }

    #[test]
    fn post_activation_failure_compensates_codex_before_removing_marketplace_files() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::DeleteInstalledSkill);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("validation failure");
        assert!(matches!(error, InstallError::Verification(_)));
        assert_eq!(runner.external_state(), (false, false));
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .exists());
        assert!(!temporary
            .path()
            .join(".hive/marketplaces/codex/.agents/plugins/marketplace.json")
            .exists());
        let calls = runner.calls.lock().expect("calls");
        assert!(calls
            .iter()
            .any(|call| call == "plugin marketplace remove aigent-hive --json"));
    }

    #[test]
    fn recover_compensates_codex_registration_whose_marketplace_files_were_already_removed() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &runner).expect("install");
        let ownership: UserOwnershipManifest = serde_json::from_slice(
            &fs::read(temporary.path().join(".hive/install/codex.json")).expect("ownership"),
        )
        .expect("ownership JSON");
        let backup_relative = PathBuf::from(ownership.last_backup.expect("backup"));
        let backup: UserBackupManifest = serde_json::from_slice(
            &fs::read(
                temporary
                    .path()
                    .join(&backup_relative)
                    .join("manifest.json"),
            )
            .expect("backup manifest"),
        )
        .expect("backup JSON");
        // Reproduce the pre-fix rollback order: files restored before host compensation.
        let journal = UserTransactionJournal {
            schema_version: 1,
            host: UserHost::Codex,
            plan_digest: backup.plan_digest.clone(),
            backup: portable(&backup_relative),
        };
        let journal_path = temporary
            .path()
            .join(".hive/install-transactions/codex.json");
        fs::create_dir_all(journal_path.parent().expect("journal parent")).expect("journal dir");
        fs::write(&journal_path, json_line(&journal).expect("journal JSON")).expect("journal");
        restore_backup_files(&arguments, &backup_relative, &backup).expect("early file restore");
        let manifest = temporary
            .path()
            .join(".hive/marketplaces/codex/.agents/plugins/marketplace.json");
        assert!(!manifest.exists());
        assert_eq!(runner.external_state(), (true, true));

        let recovered = recover(&arguments, &runner).expect("recover stuck Codex registration");

        assert_eq!(recovered.code, "hive.user-install-recovered");
        assert_eq!(runner.external_state(), (false, false));
        assert!(!journal_path.exists());
        assert!(!manifest.exists());
    }

    #[test]
    fn codex_install_defers_an_index_rebuild_that_needs_explicit_collection_consent() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex"]);
        let external = tempdir().expect("external directory");
        fs::write(external.path().join("note.md"), b"# external note\n").expect("note");
        hive_wiki::store::RagStore::open(temporary.path())
            .expect("store")
            .register_collection(hive_wiki::store::CollectionRegistration {
                collection_id: None,
                kind: hive_wiki::collection::CollectionKind::Directory,
                state: hive_wiki::collection::CollectionState::Attached,
                aliases: vec!["reviewed-directory".to_owned()],
                local_locator: Some(
                    hive_wiki::shared::canonical_root(external.path()).expect("external root"),
                ),
                source_project_id: None,
                default_visibility: hive_wiki::collection::CollectionVisibility::ProjectPrivate,
                portable_identity: None,
                reviewed_inventory_digest: Some(format!("sha256:{}", "0".repeat(64))),
            })
            .expect("attached directory collection");
        let index = temporary
            .path()
            .join(hive_wiki::shared::SHARED_INDEX_RELATIVE);
        if index.exists() {
            fs::remove_file(&index).expect("remove disposable index");
        }
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);

        let result = execute(UserOperation::Install, &arguments, &runner).expect("install");

        assert_eq!(result.code, "hive.user-install-complete");
        assert!(result
            .next_action
            .as_deref()
            .expect("index rebuild next action")
            .contains("hive index rebuild --user-root"));
        assert_eq!(runner.external_state(), (true, true));
        assert!(!index.exists());
        assert_eq!(
            fs::read(external.path().join("note.md")).expect("external note"),
            b"# external note\n"
        );
        assert_eq!(
            fs::read_dir(external.path())
                .expect("external entries")
                .count(),
            1
        );
    }

    #[test]
    fn rollback_compensation_failure_keeps_marketplace_files_and_journal() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::FailAfterPluginMutationAndCompensation,
        );
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("compensation failure");
        assert!(matches!(error, InstallError::Internal(_)));
        assert_eq!(runner.external_state(), (true, true));
        assert!(temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .is_file());
        assert!(temporary
            .path()
            .join(".hive/marketplaces/codex/.agents/plugins/marketplace.json")
            .is_file());
        assert!(temporary
            .path()
            .join(".hive/marketplaces/codex/plugins/aigent-hive/.codex-plugin/plugin.json")
            .is_file());
        assert!(temporary.path().join(".codex/AGENTS.md").is_file());
    }

    #[test]
    fn concurrent_guidance_tamper_is_preserved_with_recovery_evidence() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::TamperGuidanceAfterActivation,
        );
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("index failure");
        assert!(matches!(error, InstallError::Internal(_)));
        assert_eq!(
            fs::read(temporary.path().join(".codex/AGENTS.md")).expect("foreign guidance"),
            b"tampered guidance\n"
        );
        assert!(temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .is_file());
    }

    #[test]
    fn preexisting_index_and_foreign_tamper_remain_recoverable() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["codex", "antigravity"]);
        let initial = args(temporary.path(), UserHost::Antigravity, UserMode::Apply);
        execute(
            UserOperation::Install,
            &initial,
            &AntigravityRunner::new(temporary.path()),
        )
        .expect("initial install");
        let before = hive_wiki::shared::rebuild_shared_index(&initial.user_root)
            .expect("initial shared index");
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::TamperGuidanceAfterActivation,
        );
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("post-rebuild validation failure");
        assert!(matches!(error, InstallError::Internal(_)));
        assert_eq!(
            fs::read(temporary.path().join(".codex/AGENTS.md")).expect("foreign guidance"),
            b"tampered guidance\n"
        );
        hive_wiki::shared::validate_shared_index(&arguments.user_root)
            .expect("rollback left a current shared index");
        let after = hive_wiki::shared::rebuild_shared_index(&arguments.user_root)
            .expect("rebuilt rollback shared index");
        assert_eq!(before.logical_digest, after.logical_digest);
    }

    #[test]
    fn wiki_disable_removes_every_disposable_rag_artifact() {
        let temporary = tempdir().expect("tempdir");
        let index = temporary.path().join(".hive/index");
        fs::create_dir_all(&index).expect("index directory");
        fs::create_dir_all(temporary.path().join(".hive/config")).expect("config directory");
        let relatives = [
            ROOT_INDEX_RELATIVE,
            ".hive/index/hive.sqlite3-wal",
            ".hive/index/hive.sqlite3-shm",
            ".hive/index/hive.sqlite3-journal",
            hive_wiki::store::RAG_MANIFEST_RELATIVE,
            hive_wiki::store::RAG_TRUST_RELATIVE,
            hive_wiki::store::RAG_DIRTY_RELATIVE,
            ".hive/index/.stale",
        ];
        for relative in relatives {
            fs::write(temporary.path().join(relative), b"derived").expect("derived artifact");
        }
        let root =
            Dir::open_ambient_dir(temporary.path(), ambient_authority()).expect("pinned user root");

        remove_disposable_root_index(&root).expect("remove disposable RAG state");

        for relative in relatives {
            assert!(!temporary.path().join(relative).exists(), "{relative}");
        }
    }

    #[test]
    fn wiki_disable_removes_large_bounded_sqlite_state() {
        let temporary = tempdir().expect("tempdir");
        let index = temporary.path().join(".hive/index");
        fs::create_dir_all(&index).expect("index directory");
        for relative in [
            ROOT_INDEX_RELATIVE,
            ".hive/index/hive.sqlite3-wal",
            ".hive/index/hive.sqlite3-shm",
        ] {
            fs::File::create(temporary.path().join(relative))
                .expect("derived artifact")
                .set_len(MAX_USER_FILE_BYTES + 1)
                .expect("large sparse artifact");
        }
        let root =
            Dir::open_ambient_dir(temporary.path(), ambient_authority()).expect("pinned user root");

        remove_disposable_root_index(&root).expect("remove large disposable RAG state");

        for relative in [
            ROOT_INDEX_RELATIVE,
            ".hive/index/hive.sqlite3-wal",
            ".hive/index/hive.sqlite3-shm",
        ] {
            assert!(!temporary.path().join(relative).exists(), "{relative}");
        }
    }

    #[test]
    fn rollback_reconstruction_failure_preserves_preexisting_index_and_surfaces_error() {
        let temporary = tempdir().expect("tempdir");
        let index = temporary.path().join(ROOT_INDEX_RELATIVE);
        fs::create_dir_all(index.parent().expect("index parent")).expect("index parent");
        fs::write(&index, b"prior index bytes\n").expect("prior index");
        fs::create_dir_all(temporary.path().join(".hive/config/projects.yml"))
            .expect("invalid registry directory");
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);

        let error = reconcile_root_index_after_rollback(&arguments, true)
            .expect_err("reconstruction failure");

        assert!(matches!(error, InstallError::Verification(_)));
        assert!(error
            .message()
            .contains("root knowledge index reconstruction failed during rollback"));
        assert_eq!(
            fs::read(index).expect("preserved index"),
            b"prior index bytes\n"
        );
    }

    #[test]
    fn compensation_failure_retains_primary_and_compensation_context() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(
            temporary.path(),
            HostSabotage::FailAfterPluginMutationAndCompensation,
        );
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let error = execute(UserOperation::Install, &arguments, &runner)
            .err()
            .expect("compensation failure");
        assert!(matches!(error, InstallError::Internal(_)));
        assert!(error.message().contains("reconciliation command"));
        assert!(error.message().contains("remains unresolved"));
        assert!(temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .is_file());
        // OV170-085: the failed inverse left Hive's own confirmed state in place, so explicit
        // recovery repeats it instead of staying stuck.
        recover(&arguments, &runner).expect("recovery repeats the failed inverse");
        assert_eq!(runner.external_state(), (false, false));
        assert!(!temporary
            .path()
            .join(".hive/install-transactions/codex.json")
            .exists());
    }

    #[test]
    fn explicit_recovery_restores_external_host_state() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        execute(UserOperation::Install, &arguments, &runner).expect("apply");
        assert_eq!(runner.external_state(), (true, true));
        let recovered = recover(&arguments, &runner).expect("recover");
        assert_eq!(runner.external_state(), (false, false));
        let evidence = recovered.evidence.first().expect("backup evidence");
        assert_eq!(
            evidence.digest,
            sha256_digest(
                &fs::read(temporary.path().join(&evidence.locator)).expect("backup manifest")
            )
        );
    }

    fn seed_old_common_skill_projection(root: &Path) {
        write_operational_setup(root, &["codex"]);
        let cap = open_user_root(root).unwrap();
        let (_, selected) = crate::user_setup::resolved_operational_skills(&cap)
            .unwrap()
            .unwrap();
        let projection = compile_user_projection_localized(
            ProjectionHost::Codex,
            &selected,
            &[],
            DescriptorLanguage::En,
        )
        .unwrap();
        let mut entries = Vec::new();
        let mut bases = Vec::new();
        for (path, bytes) in projection
            .files
            .into_iter()
            .filter(|(path, _)| path.starts_with(".agents/skills/"))
        {
            let file = root.join(&path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, &bytes).unwrap();
            entries.push(json!({"path":path,"digest":sha256_digest(&bytes)}));
            bases.push(json!({"path":path,"digest":sha256_digest(&bytes),"content":String::from_utf8(bytes).unwrap()}));
        }
        let config = fs::read(root.join(".hive/config/user-setup.yml")).unwrap();
        fs::create_dir_all(root.join(".hive/install")).unwrap();
        fs::write(root.join(".hive/install/user-projection.json"), json_line(&json!({
            "schema_version":2,"product_version":env!("CARGO_PKG_VERSION"),"package_version":env!("CARGO_PKG_VERSION"),"setup_digest":sha256_digest(&config),"entries":entries,"base_entries":bases
        })).unwrap()).unwrap();
    }

    #[test]
    fn user_update_automatically_cleans_exact_common_skills_after_plugin_activation() {
        let temporary = tempdir().unwrap();
        seed_old_common_skill_projection(temporary.path());
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let result = execute(UserOperation::Update, &arguments, &runner).unwrap();
        assert!(!temporary
            .path()
            .join(".agents/skills/user-setup/SKILL.md")
            .exists());
        assert!(temporary
            .path()
            .join(".hive/marketplaces/codex/plugins/aigent-hive/skills/user-setup/SKILL.md")
            .is_file());
        assert!(result
            .changed_paths
            .iter()
            .any(|path| path == ".agents/skills/user-setup/SKILL.md"));
        let backup = result.data.as_ref().unwrap()["backup"].as_str().unwrap();
        assert!(temporary
            .path()
            .join(backup)
            .join("files/.agents/skills/user-setup/SKILL.md")
            .is_file());
        assert_eq!(
            execute(UserOperation::Update, &arguments, &runner)
                .unwrap()
                .changed_paths
                .len(),
            0
        );
    }

    #[test]
    fn failed_plugin_activation_preserves_all_common_skill_resources() {
        let temporary = tempdir().unwrap();
        seed_old_common_skill_projection(temporary.path());
        let original =
            fs::read(temporary.path().join(".agents/skills/user-setup/SKILL.md")).unwrap();
        let resource = fs::read(
            temporary
                .path()
                .join(".agents/skills/user-setup/references/workflow.md"),
        )
        .unwrap();
        let runner =
            StatefulHostRunner::new(temporary.path(), HostSabotage::FailAfterPluginMutation);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        assert!(execute(UserOperation::Update, &arguments, &runner).is_err());
        assert_eq!(
            fs::read(temporary.path().join(".agents/skills/user-setup/SKILL.md")).unwrap(),
            original
        );
        assert_eq!(
            fs::read(
                temporary
                    .path()
                    .join(".agents/skills/user-setup/references/workflow.md")
            )
            .unwrap(),
            resource
        );
    }
    // #407 결함 5 재현 시작
    /// U6: a leftover host journal whose backup manifest is gone must be archived and the host
    /// reconciled from scratch. Today `recover()` fails ("user backup manifest is missing"),
    /// the journal stays, and every later update for this host stops at the same place.
    #[test]
    fn issue_407_defect_5_leftover_journal_without_backup_is_archived_and_reconciled() {
        let temporary = tempdir().expect("tempdir");
        let runner = StatefulHostRunner::new(temporary.path(), HostSabotage::None);
        let arguments = args(temporary.path(), UserHost::Codex, UserMode::Apply);
        let installed = execute(UserOperation::Install, &arguments, &runner).expect("install");
        let backup = installed.data.as_ref().unwrap()["backup"]
            .as_str()
            .unwrap()
            .to_owned();
        let journal = temporary
            .path()
            .join(transaction_journal_relative(UserHost::Codex));
        fs::create_dir_all(journal.parent().unwrap()).unwrap();
        fs::write(
            &journal,
            json_line(&UserTransactionJournal {
                schema_version: 1,
                host: UserHost::Codex,
                plan_digest: sha256_digest(b"crashed run"),
                backup: format!("{backup}-lost"),
            })
            .unwrap(),
        )
        .unwrap();
        // Same order as `apply_configured_host`: recover the open transaction, then update.
        let recovery = args(temporary.path(), UserHost::Codex, UserMode::Recover);
        let recovered = execute(UserOperation::Install, &recovery, &runner);
        let updated = execute(UserOperation::Update, &arguments, &runner);
        assert!(
            recovered.is_ok() && updated.is_ok(),
            "leftover journal blocked the host: recover={:?} update={:?}",
            recovered.err().map(|error| error.message().to_owned()),
            updated.err().map(|error| error.message().to_owned())
        );
        assert!(!journal.exists(), "leftover journal must be archived");
    }

    /// The archived copy of the open transaction's backup, its prompt file, and the journal.
    fn archived_transaction(root: &Path, host: UserHost) -> (PathBuf, String) {
        let journal: UserTransactionJournal = serde_json::from_slice(
            &fs::read(root.join(transaction_journal_relative(host))).expect("transaction journal"),
        )
        .expect("journal JSON");
        let name = Path::new(&journal.backup)
            .file_name()
            .expect("backup name")
            .to_owned();
        let archived = Path::new(".hive/backups/user-install")
            .join(host.as_str())
            .join("archived")
            .join(name);
        (archived, journal.backup)
    }

    fn archived_backup(root: &Path, archived: &Path) -> UserBackupManifest {
        serde_json::from_slice(
            &fs::read(root.join(archived).join("manifest.json")).expect("archived manifest"),
        )
        .expect("archived backup JSON")
    }

    fn assert_archived_with_prompt(root: &Path, host: UserHost, archived: &Path, message: &str) {
        assert!(
            !root.join(transaction_journal_relative(host)).exists(),
            "the journal must not stay open: {message}"
        );
        assert!(root.join(archived).join("manifest.json").is_file());
        let prompt = fs::read_to_string(root.join(archived).join(AGENT_PROMPT_FILE))
            .expect("agent prompt file");
        assert!(prompt.contains(&portable(archived)), "{prompt}");
        assert!(prompt.contains("interface_language"), "{prompt}");
        assert!(prompt.contains("keep every change I made"), "{prompt}");
        assert!(
            message.contains(&portable(&archived.join(AGENT_PROMPT_FILE))),
            "{message}"
        );
        assert!(message.starts_with(host.as_str()), "{message}");
        let quarantine = root.join(".hive/quarantine");
        let mut found = false;
        for date in fs::read_dir(&quarantine).expect("quarantine folder") {
            let journal = date
                .expect("quarantine entry")
                .path()
                .join(format!("install-transactions/{}.json", host.as_str()));
            found |= journal.is_file();
        }
        assert!(found, "the journal is set aside, not deleted");
    }

    /// U6 (ADR-0031): the transaction has a usable backup, but the host changed after it, so
    /// strict compensation fails. The journal and backup are set aside, nothing is applied
    /// again, only this host fails with the AI agent prompt, and the next update runs.
    #[test]
    fn issue_407_defect_5_compensation_conflict_with_backup_is_archived_with_agent_prompt() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner =
                StatefulHostRunner::new(temporary.path(), HostSabotage::DriftBeforeSecondMutation);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            assert!(execute(UserOperation::Install, &arguments, &runner).is_err());
            let (archived, original) = archived_transaction(temporary.path(), host);
            let before_recovery = runner.calls.lock().expect("calls").len();
            let recovery = args(temporary.path(), host, UserMode::Recover);
            let error = execute(UserOperation::Install, &recovery, &runner)
                .err()
                .expect("this host reports the conflict");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_archived_with_prompt(temporary.path(), host, &archived, error.message());
            assert!(!temporary.path().join(original).exists());
            assert_eq!(runner.external_state(), (true, true));
            let calls = runner.calls.lock().expect("calls");
            assert!(!calls[before_recovery..].iter().any(|call| {
                call.contains(" remove ")
                    || call.starts_with("plugin remove ")
                    || call.starts_with("plugin uninstall ")
            }));
            drop(calls);
            assert!(
                !has_open_transaction(&arguments).expect("transaction state"),
                "the next update is not stopped by the old record"
            );
            let next = execute(UserOperation::Update, &arguments, &runner);
            assert!(
                next.is_ok(),
                "the next update runs: {:?}",
                next.err().map(|error| error.message().to_owned())
            );
        }
    }

    /// U6 (ADR-0031): an unresolved `pending_host_transition` cannot be attributed, so it is
    /// set aside the same way instead of stopping every later update of the host.
    #[test]
    fn issue_407_defect_5_unresolved_pending_host_transition_is_no_dead_end() {
        for host in [UserHost::Codex, UserHost::Claude] {
            let temporary = tempdir().expect("tempdir");
            let runner =
                StatefulHostRunner::new(temporary.path(), HostSabotage::ForeignAfterFailedForward);
            let arguments = args(temporary.path(), host, UserMode::Apply);
            assert!(execute(UserOperation::Install, &arguments, &runner).is_err());
            assert!(transaction_backup(temporary.path(), host)
                .pending_host_transition
                .is_some());
            let (archived, _) = archived_transaction(temporary.path(), host);
            let recovery = args(temporary.path(), host, UserMode::Recover);
            let error = execute(UserOperation::Install, &recovery, &runner)
                .err()
                .expect("this host reports the unattributed transition");
            assert!(matches!(error, InstallError::Conflict(_)));
            assert_archived_with_prompt(temporary.path(), host, &archived, error.message());
            assert_eq!(runner.external_state(), (true, false));
            assert!(!has_open_transaction(&arguments).expect("transaction state"));
        }
    }
    // #407 결함 5 재현 끝
    // #407 결함 1 재현 시작
    /// U1/U2: an update parked the only selected host (Antigravity app open or `agy` removed)
    /// and set its older Hive copy aside, while its ownership record still names that copy.
    /// Re-running `hive update` reads this saved scope first (`update_activation.rs`
    /// `refresher.authenticated_hosts(..)?`), so it must not fail before the handoff that puts
    /// the copy back (`pending_host::restore` in `__complete-user-update`).
    #[test]
    fn issue_407_defect_1_parked_single_antigravity_host_keeps_the_saved_scope_readable() {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["antigravity"]);
        seed_historical_09x_user_install(temporary.path(), "0.16.1", UserHost::Antigravity);
        assert_eq!(
            authenticated_saved_projection_hosts(temporary.path()).expect("before park"),
            ["antigravity"]
        );
        let user_root = temporary.path().canonicalize().expect("canonical root");
        let set_aside = pending_host::park(
            &user_root,
            crate::user_setup::SelectedHost::Antigravity,
            "agy executable is unavailable",
            "reinstall antigravity, then run hive update",
        )
        .expect("park");
        assert!(set_aside, "the older Hive copy is set aside");
        let scope = authenticated_saved_projection_hosts(temporary.path());
        assert!(
            scope.is_ok(),
            "re-running `hive update` stops before the handoff: {:?}",
            scope.err()
        );
        assert_eq!(
            scope.unwrap(),
            ["antigravity"],
            "the parked host stays in scope"
        );
    }
    // #407 결함 1 재현 끝
    // #407 결함 2 재현 시작
    /// A 0.9.0-0.16.1 Codex install wrote its guidance block to a non-empty
    /// `.codex/AGENTS.override.md` (`guidance_path` of those releases) and recorded that path.
    /// The record must still authenticate for update; the same record at `.codex/AGENTS.md`
    /// does, so only the guidance path differs.
    #[test]
    fn issue_407_defect_2_codex_override_guidance_of_09x_releases_authenticates() {
        let host = UserHost::Codex;
        let authenticates = |version: &str, files: &[(&str, &str)], guidance: &str| {
            let mut entries = files
                .iter()
                .filter(|(relative, _)| published_install_contains(host, relative))
                .map(|(relative, digest)| {
                    let executable = relative.starts_with("bin/");
                    UserOwnershipEntry {
                        path: format!(".hive/marketplaces/codex/plugins/aigent-hive/{relative}"),
                        digest: (*digest).to_owned(),
                        executable,
                        unix_mode: installed_unix_mode(executable),
                        ownership: "immutable-plugin-package".to_owned(),
                    }
                })
                .collect::<Vec<_>>();
            entries.push(UserOwnershipEntry {
                path: ".hive/marketplaces/codex/.agents/plugins/marketplace.json".to_owned(),
                digest: USER_070_CODEX_MARKETPLACE_DIGEST.to_owned(),
                executable: false,
                unix_mode: installed_unix_mode(false),
                ownership: "host-adapter-metadata".to_owned(),
            });
            entries.push(UserOwnershipEntry {
                path: guidance.to_owned(),
                digest: sha256_digest(b"historical guidance"),
                executable: false,
                unix_mode: installed_unix_mode(false),
                ownership: "shared-marker".to_owned(),
            });
            entries.sort_by(|left, right| left.path.cmp(&right.path));
            let source_release_digest = source_release_digest_from_entries(&entries);
            authenticated_user_inventory(
                host,
                &InventoryAuthentication {
                    product_version: version,
                    installed_host_version_range: ">=0.145.0 <1.0.0",
                    source_release_digest: &source_release_digest,
                    installed_entries: &entries,
                    installed_guidance_path: Path::new(guidance),
                    current_guidance_path: Path::new(guidance),
                    current_source_release_digest: "sha256:0",
                    current_entries: &[],
                    authenticated_prior: None,
                },
            )
            .is_some()
        };
        let mut refused = Vec::new();
        for &(version, files) in HISTORICAL_USER_PLUGIN_RELEASES {
            assert!(
                authenticates(version, files, ".codex/AGENTS.md"),
                "control {version}"
            );
            if !authenticates(version, files, ".codex/AGENTS.override.md") {
                refused.push(version);
            }
        }
        assert!(
            refused.is_empty(),
            "AGENTS.override.md records are refused for {refused:?}"
        );
    }
    // #407 결함 2 재현 끝

    fn files_below(root: &Path, folder: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                files_below(root, &path, files);
            } else {
                let name = portable(path.strip_prefix(root).expect("below the root"));
                files.insert(name, fs::read(&path).expect("installed file"));
            }
        }
    }

    /// Every file under Hive's folders of one host, with the install record's own backup name
    /// left out: two finished installs of one release are equal here.
    fn host_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        for folder in [
            ".hive/marketplaces",
            ".hive/install",
            ".hive/install-transactions",
            ".gemini",
        ] {
            files_below(root, &root.join(folder), &mut files);
        }
        // Names the record's digest, which differs with the backup name.
        files.remove(pending_host::PACKAGES);
        let record = files
            .get_mut(".hive/install/antigravity.json")
            .expect("install record");
        let mut value: serde_json::Value = serde_json::from_slice(record).expect("record");
        value["last_backup"] = serde_json::Value::Null;
        *record = serde_json::to_vec(&value).expect("record");
        files
    }

    fn installed_0_16_1_antigravity() -> tempfile::TempDir {
        let temporary = tempdir().expect("tempdir");
        write_operational_setup(temporary.path(), &["antigravity"]);
        seed_historical_09x_user_install(temporary.path(), "0.16.1", UserHost::Antigravity);
        temporary
    }

    fn update_antigravity(root: &Path, runner: &AntigravityRunner) -> Result<(), String> {
        let cap = open_user_root(root).expect("root");
        user_edits::settle(root, &cap)?;
        execute(
            UserOperation::Update,
            &args(root, UserHost::Antigravity, UserMode::Apply),
            runner,
        )
        .map(|_| ())
        .map_err(|error| error.message().to_owned())
    }

    /// Runs the update and stops it like a killed process at the `stop`-th file operation on
    /// `path`. Returns false when the update has fewer of them.
    fn killed_update(root: &Path, runner: &AntigravityRunner, path: &str, stop: usize) -> bool {
        claim_recovery::stop_at(Some((path, stop)));
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = update_antigravity(root, runner);
        }));
        claim_recovery::stop_at(None);
        run.is_err()
    }

    /// One replaced, created and retired plugin file of the update from 0.16.1, and the record.
    fn swapped_paths(clean: &Path) -> [String; 4] {
        let before = installed_0_16_1_antigravity();
        let (old, new) = (host_files(before.path()), host_files(clean));
        let plugin = |path: &&String| path.starts_with(ANTIGRAVITY_SOURCE_RELATIVE);
        let replaced = old
            .iter()
            .filter(|(path, bytes)| new.get(*path).is_some_and(|now| now != *bytes))
            .map(|(path, _)| path)
            .find(plugin);
        let created = new
            .keys()
            .filter(|path| !old.contains_key(*path))
            .find(plugin);
        let retired = old
            .keys()
            .filter(|path| !new.contains_key(*path))
            .find(plugin);
        [
            replaced.expect("replaced file").clone(),
            created.expect("created file").clone(),
            retired.expect("retired file").clone(),
            ".hive/install/antigravity.json".to_owned(),
        ]
    }

    fn cleanly_updated() -> tempfile::TempDir {
        let clean = installed_0_16_1_antigravity();
        update_antigravity(clean.path(), &AntigravityRunner::new(clean.path())).expect("update");
        clean
    }

    /// OV170-328: whichever file operation an update dies at, the next one finishes it: the
    /// files equal an update nobody interrupted, nothing counts as the user's change, and one
    /// more run changes nothing.
    fn next_update_finishes(kind: usize, rolled_back: bool, journal_lost: bool) {
        let clean = cleanly_updated();
        let expected = host_files(clean.path());
        let path = &swapped_paths(clean.path())[kind];
        let mut stops = 0;
        for stop in 1.. {
            let temporary = installed_0_16_1_antigravity();
            let root = temporary.path();
            let dying = AntigravityRunner::new(root);
            *dying.stray_stage_file_on_install.lock().unwrap() = rolled_back;
            if !killed_update(root, &dying, path, stop) {
                break;
            }
            stops = stop;
            if journal_lost {
                let _ = fs::remove_dir_all(root.join(".hive/install-transactions"));
                let _ = fs::remove_dir_all(root.join(".hive/backups/user-install"));
            }
            // One more run after the first stop is enough to show that nothing is left to do.
            for round in ["next", "one more"]
                .iter()
                .take(if stop == 1 { 2 } else { 1 })
            {
                update_antigravity(root, &AntigravityRunner::new(root))
                    .unwrap_or_else(|error| panic!("{path} stop {stop}, {round}: {error}"));
                let files = host_files(root);
                let other = files
                    .iter()
                    .filter(|(path, bytes)| expected.get(*path) != Some(bytes))
                    .map(|(path, _)| path)
                    .chain(expected.keys().filter(|path| !files.contains_key(*path)))
                    .collect::<Vec<_>>();
                assert!(other.is_empty(), "{path} stop {stop}, {round}: {other:?}");
                let cap = open_user_root(root).expect("root");
                assert_eq!(
                    user_edits::report(&cap),
                    None,
                    "{path} stop {stop}, {round}"
                );
            }
        }
        let forward = [6, 4, 3, 6][kind];
        assert!(
            if rolled_back {
                stops > forward
            } else {
                stops == forward
            },
            "{path}: {stops} stops"
        );
    }

    #[test]
    fn an_update_killed_while_replacing_a_file_finishes_next_time() {
        next_update_finishes(0, false, false);
    }

    #[test]
    fn an_update_killed_while_creating_a_file_finishes_next_time() {
        next_update_finishes(1, false, false);
    }

    #[test]
    fn an_update_killed_while_deleting_a_file_finishes_next_time() {
        next_update_finishes(2, false, false);
    }

    #[test]
    fn an_update_killed_while_replacing_its_record_finishes_next_time() {
        next_update_finishes(3, false, false);
    }

    #[test]
    fn a_rollback_killed_while_putting_a_replaced_file_back_finishes_next_time() {
        next_update_finishes(0, true, false);
    }

    #[test]
    fn a_rollback_killed_while_removing_a_created_file_finishes_next_time() {
        next_update_finishes(1, true, false);
    }

    #[test]
    fn a_rollback_killed_while_putting_a_deleted_file_back_finishes_next_time() {
        next_update_finishes(2, true, false);
    }

    #[test]
    fn a_replaced_file_left_without_a_journal_finishes_next_time() {
        next_update_finishes(0, true, true);
    }

    #[test]
    fn a_created_file_left_without_a_journal_finishes_next_time() {
        next_update_finishes(1, true, true);
    }

    #[test]
    fn a_deleted_file_left_without_a_journal_finishes_next_time() {
        next_update_finishes(2, true, true);
    }

    /// The recovery of an interrupted update dies as well, at each of its file operations.
    #[test]
    fn a_recovery_that_is_killed_too_finishes_next_time() {
        let clean = cleanly_updated();
        let expected = host_files(clean.path());
        for path in &swapped_paths(clean.path())[..3] {
            // After the new file is in place, or the old one is moved away.
            let first = if path == &swapped_paths(clean.path())[2] {
                2
            } else {
                3
            };
            for stop in 1.. {
                let temporary = installed_0_16_1_antigravity();
                let root = temporary.path();
                assert!(killed_update(
                    root,
                    &AntigravityRunner::new(root),
                    path,
                    first
                ));
                if !killed_update(root, &AntigravityRunner::new(root), path, stop) {
                    assert!(stop > 3, "{path}: {stop}");
                    break;
                }
                update_antigravity(root, &AntigravityRunner::new(root))
                    .unwrap_or_else(|error| panic!("{path} stop {stop}: {error}"));
                assert!(host_files(root) == expected, "{path} stop {stop}");
            }
        }
    }

    /// The state of the maintainer's PC on 2026-12-25: the host is noted as skipped with its
    /// copy set aside although it is in place, the journal and every backup are gone, and one
    /// file exists only in its claim folder.
    fn interrupted_like_the_real_case(claimed: &[u8]) -> (tempfile::TempDir, String) {
        let temporary = cleanly_updated();
        let root = temporary.path();
        let logo = format!("{ANTIGRAVITY_SOURCE_RELATIVE}/assets/hive-logo-plugin.png");
        let bytes = fs::read(root.join(&logo)).expect("logo");
        let claim = root
            .join(&logo)
            .with_file_name(claim_name(Path::new(&logo)));
        fs::create_dir(&claim).expect("claim folder");
        fs::write(claim.join("claimed.bin"), claimed).expect("claimed file");
        fs::write(claim.join("replacement.bin"), &bytes).expect("staged file");
        fs::remove_file(root.join(&logo)).expect("file is away");
        fs::remove_dir_all(root.join(".hive/backups/user-install")).expect("no backups");
        fs::write(
            root.join(pending_host::MARKER),
            serde_json::to_vec(&json!({"schema_version": 1, "hosts": {"antigravity": {
                "reason": "its read-only state check gave no readable answer in time",
                "next": "", "attempted_at": 1, "set_aside": true,
                "set_aside_at": ".hive/install/pending-host-refresh/antigravity"}}}))
            .unwrap(),
        )
        .expect("marker");
        (temporary, logo)
    }

    #[test]
    fn a_missing_file_without_journal_or_backup_comes_back_from_its_claim() {
        let clean = cleanly_updated();
        let logo_bytes = fs::read(
            clean
                .path()
                .join(ANTIGRAVITY_SOURCE_RELATIVE)
                .join("assets/hive-logo-plugin.png"),
        )
        .expect("logo");
        // Through the update, the direct install, the explicit recovery, and after a dry run.
        for way in ["update", "install", "recover"] {
            let (temporary, logo) = interrupted_like_the_real_case(&logo_bytes);
            let root = temporary.path();
            let runner = AntigravityRunner::new(root);
            let before = host_files(root);
            let planned = execute(
                UserOperation::Install,
                &args(root, UserHost::Antigravity, UserMode::DryRun),
                &runner,
            )
            .expect("dry run");
            assert_eq!(
                planned.code,
                "hive.user-install-dry-run-interrupted-recovery-planned"
            );
            assert!(host_files(root) == before, "a dry run changes nothing");
            match way {
                "update" => update_antigravity(root, &runner).expect("update"),
                mode => {
                    let mode = if mode == "install" {
                        UserMode::Apply
                    } else {
                        UserMode::Recover
                    };
                    execute(
                        UserOperation::Install,
                        &args(root, UserHost::Antigravity, mode),
                        &runner,
                    )
                    .unwrap_or_else(|error| panic!("{way}: {}", error.message()));
                }
            }
            assert_eq!(
                fs::read(root.join(&logo)).expect("logo is back"),
                logo_bytes
            );
            assert!(!host_files(root).keys().any(|path| path.contains("claim-")));
            assert!(!root.join(".hive/quarantine").exists(), "{way}");
            if way == "recover" {
                assert!(host_files(root)
                    .iter()
                    .all(|(path, bytes)| path == pending_host::MARKER
                        || before.get(path).is_none_or(|earlier| earlier == bytes)));
                update_antigravity(root, &runner).expect("the update after the recovery");
            }
            execute(
                UserOperation::Install,
                &args(root, UserHost::Antigravity, UserMode::Validate),
                &runner,
            )
            .unwrap_or_else(|error| panic!("{way}: {}", error.message()));
        }
    }

    /// OV170-330: the check of that state is no success and names the command that ends it.
    #[test]
    fn a_check_of_an_interrupted_install_points_to_the_update_that_finishes_it() {
        let (temporary, _) = interrupted_like_the_real_case(b"any");
        let root = temporary.path();
        let runner = AntigravityRunner::new(root);
        let command = UserCommandArguments {
            hosts: vec![UserHost::Antigravity],
            mode: UserMode::Validate,
            user_root: root.canonicalize().expect("root"),
        };
        let before = host_files(root);
        for marker in [true, false] {
            if !marker {
                fs::remove_file(root.join(pending_host::MARKER)).expect("no marker");
            }
            let result = execute_command(UserOperation::Install, &command, &runner);
            assert_eq!(result.exit_code, 5, "{}", result.message);
            assert_eq!(result.code, "hive.user-install-unverified");
            assert_eq!(
                result.data.expect("data")["unverified_causes"],
                json!({"antigravity": "interrupted-install"}),
                "marker: {marker}"
            );
            assert!(result
                .next_action
                .is_some_and(|next| next.starts_with("run `hive update`; it finishes")));
        }
        let mut after = before;
        after.remove(pending_host::MARKER);
        assert!(host_files(root) == after, "a check changes nothing");
        update_antigravity(root, &runner).expect("the named command");
        let result = execute_command(UserOperation::Install, &command, &runner);
        assert_eq!(
            (result.exit_code, result.code),
            (0, "hive.user-install-valid")
        );
    }

    #[test]
    fn bytes_hive_never_shipped_are_kept_when_an_interrupted_file_is_settled() {
        // The claim holds the user's own version of the missing file: it goes back in place.
        let (temporary, logo) = interrupted_like_the_real_case(b"my own picture");
        let root = temporary.path();
        update_antigravity(root, &AntigravityRunner::new(root)).expect("update");
        assert_eq!(fs::read(root.join(&logo)).unwrap(), b"my own picture");

        // A file that is in place stays, and unknown bytes beside it move to the quarantine.
        let (temporary, logo) = interrupted_like_the_real_case(b"unknown bytes");
        let root = temporary.path();
        fs::write(root.join(&logo), b"written later").expect("a file in place");
        update_antigravity(root, &AntigravityRunner::new(root)).expect("update");
        assert_eq!(fs::read(root.join(&logo)).unwrap(), b"written later");
        let mut kept = BTreeMap::new();
        files_below(root, &root.join(".hive/quarantine"), &mut kept);
        assert_eq!(
            kept.into_values().collect::<Vec<_>>(),
            [b"unknown bytes".to_vec()]
        );
        assert!(!host_files(root).keys().any(|path| path.contains("claim-")));
    }

    #[test]
    fn a_file_changed_after_an_interrupted_update_is_kept_and_the_update_finishes() {
        let clean = cleanly_updated();
        let path = &swapped_paths(clean.path())[0];
        let temporary = installed_0_16_1_antigravity();
        let root = temporary.path();
        assert!(killed_update(root, &AntigravityRunner::new(root), path, 2));
        fs::write(root.join(path), b"written by the user\n").expect("user file");
        update_antigravity(root, &AntigravityRunner::new(root)).expect("next update");
        assert!(!root.join(".hive/install-transactions").exists());
        let kept = fs::read_dir(root.join(".hive/backups/user-edits"))
            .expect("kept changes")
            .flatten()
            .any(|entry| fs::read(entry.path()).unwrap() == b"written by the user\n");
        assert!(kept || fs::read(root.join(path)).unwrap() == b"written by the user\n");
        assert!(!host_files(root).keys().any(|path| path.contains("claim-")));
    }

    #[test]
    fn a_copy_set_aside_by_a_killed_run_comes_back() {
        // Killed after the copy moved, before the marker named the host.
        let temporary = cleanly_updated();
        let root = temporary.path();
        let expected = host_files(root);
        let away = root.join(".hive/install/pending-host-refresh");
        fs::create_dir_all(&away).unwrap();
        fs::rename(
            root.join(ANTIGRAVITY_SOURCE_RELATIVE),
            away.join("antigravity"),
        )
        .unwrap();
        update_antigravity(root, &AntigravityRunner::new(root)).expect("update");
        let _ = fs::remove_dir(&away);
        assert_eq!(host_files(root), expected);

        // Killed while it rewrote the marker: the older marker counts again.
        let marker = Path::new(pending_host::MARKER);
        let claim = root.join(marker.with_file_name(claim_name(marker)));
        fs::create_dir(&claim).unwrap();
        let note = br#"{"schema_version":1,"hosts":{"antigravity":{"reason":"r"}}}"#;
        fs::write(claim.join("claimed.bin"), note).unwrap();
        assert_eq!(pending_host::pending(root).len(), 0);
        assert!(pending_host::marker_write_was_cut_off(root));
        pending_host::restore_marker(root).expect("marker");
        assert_eq!(fs::read(root.join(marker)).unwrap(), note);
        assert_eq!(pending_host::pending(root).len(), 1);
        assert!(!claim.exists());
    }

    /// The ways a state file breaks (OV170-337): cut off, empty, not JSON, JSON of another
    /// shape, gone, a folder in its place.
    const STATE_DAMAGES: [&str; 8] = [
        "cut", "empty", "not-json", "array", "schema", "fields", "missing", "folder",
    ];

    fn break_state(path: &Path, damage: &str) {
        let bytes = fs::read(path).expect("state file");
        let broken = match damage {
            "cut" => bytes[..bytes.len() / 2].to_vec(),
            "empty" => Vec::new(),
            "not-json" => b"{{{ damaged \x00\xff".to_vec(),
            "array" => b"[]".to_vec(),
            "schema" => {
                let mut value: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
                value["schema_version"] = json!(99);
                serde_json::to_vec(&value).expect("JSON")
            }
            "fields" => {
                br#"{"schema_version":1,"files":"x","hosts":7,"host":[],"backup":3}"#.to_vec()
            }
            _ => {
                fs::remove_file(path).expect("state file is gone");
                if damage == "folder" {
                    fs::create_dir(path).expect("folder");
                    fs::write(path.join("note.txt"), b"foreign").expect("foreign file");
                }
                return;
            }
        };
        fs::write(path, broken).expect("break state");
    }

    fn settle_and_update(home: &Path, runner: &EveryHostRunner) -> ActionResult {
        let result = apply_to(home, UserOperation::Update, &EVERY_HOST, runner);
        assert_eq!(result.exit_code, 0, "{}", result.message);
        result
    }

    /// Everything Hive's update compares: the installed files and the store of changes.
    fn installed_and_kept(home: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        for folder in [".hive/marketplaces", ".gemini", user_edits::FOLDER] {
            files_below(home, &home.join(folder), &mut files);
        }
        files
    }

    /// A change of the user that was listed, a damaged list, then a release with new content
    /// for that file: the change stays byte for byte and waits to be merged. `copies` false:
    /// the saved copies are gone too, so only the installed files are left as evidence.
    fn a_damaged_edit_list_loses_nothing(damage: &str, copies: bool) {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let runner = EveryHostRunner::new(home);
        let skill = |host| home.join(plugin_file(host, PRODUCT_UPDATE));
        let edited = EVERY_HOST.map(|host| append(&skill(host), &format!("mine {host:?}")));
        let manifest = plugin_file(UserHost::Claude, ".claude-plugin/plugin.json");
        let own_manifest = append(&home.join(&manifest), " ");
        fs::write(home.join("my-file.txt"), b"not Hive's").expect("outside file");
        let root = open_user_root(home).expect("root");
        user_edits::settle(home, &root).expect("list the changes");
        let list = home.join(user_edits::RECORD);
        // Before the release with new content, and again after it.
        for round in 0..if damage == "empty" { 2 } else { 1 } {
            break_state(&list, damage);
            if !copies {
                for entry in fs::read_dir(list.parent().unwrap()).unwrap().flatten() {
                    if entry.path() != list {
                        fs::remove_file(entry.path()).expect("copy is gone");
                    }
                }
            }
            let name = format!("{damage}, copies {copies}, round {round}");
            let result = settle_and_update(home, &runner);
            let data = result.data.expect("data");
            let report = &data["user_edit_list_recovery"];
            assert_eq!(
                report["backup"].is_null(),
                damage == "missing",
                "{name}: {report}"
            );
            if let Some(backup) = report["backup"].as_str() {
                assert!(home.join(backup).exists(), "{name}: {backup}");
            }
            let listed = user_edits::report(&root).expect("waiting changes");
            let has = |host: UserHost, path: &str| {
                let files = listed["files"].as_array().expect("files");
                files
                    .iter()
                    .any(|file| file["host"] == host.as_str() && file["path"] == path)
            };
            for (host, bytes) in EVERY_HOST.iter().zip(&edited) {
                assert_eq!(&fs::read(skill(*host)).expect("Skill"), bytes, "{name}");
                assert!(
                    has(*host, &plugin_file(*host, PRODUCT_UPDATE)),
                    "{name}: {listed}"
                );
            }
            if copies {
                assert!(has(UserHost::Claude, &manifest), "{name}: {listed}");
                assert_eq!(listed["count"], 4, "{name}: {listed}");
                let digest = sha256_digest(&own_manifest);
                let copy = format!("{}-plugin.json", &digest["sha256:".len()..][..16]);
                let kept = fs::read(home.join(user_edits::FOLDER).join(copy)).expect("copy");
                assert_eq!(kept, own_manifest, "{name}");
            }
            assert_eq!(fs::read(home.join("my-file.txt")).unwrap(), b"not Hive's");
            let before = installed_and_kept(home);
            let again = settle_and_update(home, &runner);
            assert!(
                again.data.expect("data")["user_edit_list_recovery"].is_null(),
                "{name}"
            );
            assert!(
                installed_and_kept(home) == before,
                "{name}: a second run changes nothing"
            );
        }
    }

    #[test]
    fn a_damaged_edit_list_is_rebuilt_from_copies_and_files() {
        for damage in STATE_DAMAGES {
            a_damaged_edit_list_loses_nothing(damage, true);
        }
    }

    #[test]
    fn a_damaged_edit_list_without_copies_is_rebuilt_from_the_installed_files() {
        for damage in ["cut", "empty", "folder"] {
            a_damaged_edit_list_loses_nothing(damage, false);
        }
    }

    /// The commands that only read see the change too, and write nothing.
    #[test]
    fn reading_over_a_damaged_edit_list_changes_nothing_and_never_plans_a_replacement() {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let runner = EveryHostRunner::new(home);
        let path = plugin_file(UserHost::Claude, PRODUCT_UPDATE);
        append(&home.join(&path), "mine");
        settle_and_update(home, &runner);
        fs::write(home.join(user_edits::RECORD), b"{").expect("damage");
        let mut before = BTreeMap::new();
        files_below(home, home, &mut before);
        for mode in [UserMode::DryRun, UserMode::Validate] {
            let result = execute(
                UserOperation::Update,
                &args(home, UserHost::Claude, mode),
                &runner,
            )
            .unwrap_or_else(|error| panic!("{}", error.message()));
            assert!(
                !result.changed_paths.contains(&path),
                "{:?}",
                result.changed_paths
            );
        }
        user_edits::host_copies::keep_at_session_start(home);
        let notice = pending_host::notice(home, true).expect("notice");
        assert!(notice.contains("hive update repair"), "{notice}");
        let mut after = BTreeMap::new();
        files_below(home, home, &mut after);
        assert!(before == after, "a reading command wrote something");
        // The command the notice names rebuilds the list and hands the file over.
        let inspection = user_edits::repair::inspect(home).expect("repair");
        let needed = user_edits::repair::materials(&inspection).expect("materials");
        assert_eq!(needed.data.expect("data")["files"][0]["path"], path);
    }

    /// The list and the install record are damaged together.
    #[test]
    fn a_damaged_edit_list_beside_a_damaged_record_keeps_the_change() {
        for (record, copies) in [("cut", true), ("missing", true), ("cut", false)] {
            let temporary = installed_0_16_1_everywhere();
            let home = temporary.path();
            let runner = EveryHostRunner::new(home);
            let path = plugin_file(UserHost::Codex, PRODUCT_UPDATE);
            let bytes = append(&home.join(&path), "mine");
            settle_and_update(home, &runner);
            break_record(home, UserHost::Codex, record);
            if copies {
                fs::write(home.join(user_edits::RECORD), b"").expect("damage");
            } else {
                fs::remove_dir_all(home.join(user_edits::FOLDER)).expect("copies are gone");
                fs::create_dir(home.join(user_edits::FOLDER)).expect("folder");
                fs::write(home.join(user_edits::RECORD), b"").expect("damage");
            }
            settle_and_update(home, &runner);
            assert_eq!(fs::read(home.join(&path)).expect("Skill"), bytes);
            let root = open_user_root(home).expect("root");
            let listed = user_edits::report(&root).expect("waiting");
            assert_eq!(listed["count"], 1, "{record} {copies}: {listed}");
            assert_eq!(listed["files"][0]["path"], path);
        }
    }

    /// A journal nobody can read, with files of two releases and leftover claim folders.
    #[test]
    fn a_damaged_journal_is_set_aside_and_the_next_update_finishes() {
        let clean = cleanly_updated();
        let expected = host_files(clean.path());
        for (index, path) in swapped_paths(clean.path()).iter().enumerate() {
            // Every damage beside a replaced file, one beside the other kinds.
            for damage in STATE_DAMAGES
                .iter()
                .filter(|damage| **damage != "missing" && (index == 0 || **damage == "cut"))
            {
                let temporary = installed_0_16_1_antigravity();
                let root = temporary.path();
                let runner = AntigravityRunner::new(root);
                assert!(killed_update(root, &runner, path, 2));
                let journal = root.join(transaction_journal_relative(UserHost::Antigravity));
                break_state(&journal, damage);
                for round in 0..2 {
                    update_antigravity(root, &AntigravityRunner::new(root))
                        .unwrap_or_else(|error| panic!("{path} {damage} {round}: {error}"));
                    assert!(host_files(root) == expected, "{path} {damage} {round}");
                }
                assert!(!root.join(".hive/install-transactions").exists());
                let mut kept = BTreeMap::new();
                files_below(root, &root.join(".hive/quarantine"), &mut kept);
                assert!(!kept.is_empty(), "{path} {damage}: the journal is kept");
                let cap = open_user_root(root).expect("root");
                assert_eq!(user_edits::report(&cap), None, "{path} {damage}");
            }
        }
    }

    /// The same through `hive install` for every host, with a change of the user, a damaged
    /// record, and the explicit recovery.
    #[test]
    fn a_damaged_journal_never_blocks_an_install_or_a_recovery() {
        for (record, recover_first) in [(None, false), (None, true), (Some("cut"), false)] {
            let temporary = installed_0_16_1_everywhere();
            let home = temporary.path();
            let runner = EveryHostRunner::new(home);
            let folder = home.join(".hive/install-transactions");
            let mut edits = Vec::new();
            for (host, damage) in EVERY_HOST.iter().zip(["cut", "empty", "folder"]) {
                let journal = home.join(transaction_journal_relative(*host));
                // A recovery removes the folder with its last journal.
                fs::create_dir_all(&folder).expect("transactions");
                fs::write(&journal, b"{\"schema_version\":1,\"host\":\"x\"}").expect("journal");
                break_state(&journal, damage);
                let path = home.join(plugin_file(*host, PRODUCT_UPDATE));
                edits.push((path.clone(), append(&path, "mine")));
                if let Some(record) = record {
                    break_record(home, *host, record);
                }
                if recover_first {
                    execute(
                        UserOperation::Install,
                        &args(home, *host, UserMode::Recover),
                        &runner,
                    )
                    .unwrap_or_else(|error| panic!("{host:?}: {}", error.message()));
                }
            }
            let result = apply_to(home, UserOperation::Install, &EVERY_HOST, &runner);
            assert_eq!(result.exit_code, 0, "{}", result.message);
            for (path, bytes) in &edits {
                assert_eq!(&fs::read(path).expect("Skill"), bytes);
            }
            let root = open_user_root(home).expect("root");
            assert_eq!(user_edits::report(&root).expect("waiting")["count"], 3);
            assert!(!folder.exists());
        }
    }

    /// The transactions folder itself is something else.
    #[test]
    fn a_file_in_place_of_the_transactions_folder_does_not_stop_an_install() {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        fs::write(home.join(".hive/install-transactions"), b"foreign").expect("file");
        settle_and_update(home, &EveryHostRunner::new(home));
        let mut kept = BTreeMap::new();
        files_below(home, &home.join(".hive/quarantine"), &mut kept);
        assert!(kept.values().any(|bytes| bytes == b"foreign"));
    }

    /// A damaged copy of the backup's own record is no dead end either.
    #[test]
    fn a_damaged_transaction_backup_is_no_dead_end() {
        let clean = cleanly_updated();
        let expected = host_files(clean.path());
        let path = &swapped_paths(clean.path())[0];
        for damage in STATE_DAMAGES {
            let temporary = installed_0_16_1_antigravity();
            let root = temporary.path();
            assert!(killed_update(root, &AntigravityRunner::new(root), path, 2));
            let journal: UserTransactionJournal = serde_json::from_slice(
                &fs::read(root.join(transaction_journal_relative(UserHost::Antigravity))).unwrap(),
            )
            .unwrap();
            break_state(&root.join(&journal.backup).join("manifest.json"), damage);
            update_antigravity(root, &AntigravityRunner::new(root))
                .unwrap_or_else(|error| panic!("{damage}: {error}"));
            assert!(host_files(root) == expected, "{damage}");
        }
    }

    /// The refresh of a skipped host still happens when the note about it is damaged.
    #[test]
    fn a_damaged_pending_refresh_is_done_again() {
        use crate::user_setup::SelectedHost;
        for damage in STATE_DAMAGES.iter().filter(|damage| **damage != "missing") {
            let temporary = installed_0_16_1_everywhere();
            let home = temporary.path();
            let runner = EveryHostRunner::new(home);
            let path = plugin_file(UserHost::Antigravity, PRODUCT_UPDATE);
            let bytes = append(&home.join(&path), "mine");
            assert!(pending_host::park(home, SelectedHost::Antigravity, "silent", "").unwrap());
            pending_host::park(home, SelectedHost::Codex, "silent", "").unwrap();
            let marker = home.join(pending_host::MARKER);
            break_state(&marker, damage);
            let hosts = |home: &Path| {
                pending_host::pending(home)
                    .into_iter()
                    .map(|(host, _)| host.as_str())
                    .collect::<Vec<_>>()
            };
            assert_eq!(hosts(home), ["codex", "claude", "antigravity"], "{damage}");
            // A refresh of one host keeps the others waiting, in a file that reads again.
            let result = apply_to(home, UserOperation::Update, &[UserHost::Claude], &runner);
            assert_eq!(result.exit_code, 0, "{damage}: {}", result.message);
            assert_eq!(hosts(home), ["codex", "antigravity"], "{damage}");
            serde_json::from_slice::<serde_json::Value>(&fs::read(&marker).unwrap()).unwrap();
            let mut kept = BTreeMap::new();
            files_below(home, &home.join(".hive/quarantine"), &mut kept);
            assert_eq!(kept.len(), 1, "{damage}: {:?}", kept.keys());

            pending_host::restore(home, SelectedHost::Antigravity).expect("restore");
            settle_and_update(home, &runner);
            assert!(!marker.exists(), "{damage}");
            assert_eq!(
                fs::read(home.join(&path)).expect("Skill"),
                bytes,
                "{damage}"
            );
            assert_record_owns(
                home,
                UserHost::Codex,
                &plugin_file(UserHost::Codex, PRODUCT_UPDATE),
                true,
            );
        }
    }

    /// Files that only describe the installation never stop it.
    #[test]
    fn other_damaged_state_never_stops_an_update() {
        let version = env!("CARGO_PKG_VERSION");
        let names = [
            pending_host::PACKAGES.to_owned(),
            crate::update_help::MARKER.to_owned(),
            format!(".hive/migrations/{version}.done"),
            format!(".hive/migrations/{version}.pending"),
            format!(".hive/migrations/{version}.lock"),
        ];
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let runner = EveryHostRunner::new(home);
        settle_and_update(home, &runner);
        for damage in STATE_DAMAGES {
            for name in &names {
                let path = home.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, br#"{"schema_version":1,"hosts":{}}"#).unwrap();
                break_state(&path, damage);
            }
            settle_and_update(home, &runner);
        }
    }

    /// OV170-337: the host's own state changed after an interrupted install. The first apply
    /// sets that transaction aside, finishes and says where the kept backup is.
    #[test]
    fn the_first_apply_finishes_when_the_host_changed_after_an_interruption() {
        for sabotage in [
            HostSabotage::DriftBeforeSecondMutation,
            HostSabotage::ForeignAfterFailedForward,
        ] {
            for host in [UserHost::Codex, UserHost::Claude] {
                let temporary = tempdir().expect("tempdir");
                let home = temporary.path();
                let runner = StatefulHostRunner::new(home, sabotage);
                let arguments = args(home, host, UserMode::Apply);
                assert!(execute(UserOperation::Install, &arguments, &runner).is_err());
                let (archived, _) = archived_transaction(home, host);
                let result = execute(UserOperation::Install, &arguments, &runner)
                    .unwrap_or_else(|error| panic!("{host:?}: {}", error.message()));
                let data = result.data.expect("data");
                let message = data["interrupted_transaction"].as_str().expect("message");
                assert_archived_with_prompt(home, host, &archived, message);
                let again = execute(UserOperation::Update, &arguments, &runner).expect("again");
                assert!(again.data.expect("data")["interrupted_transaction"].is_null());
            }
        }
    }

    /// OV170-374: a transaction whose undo fails the same check every time is set aside by the
    /// next apply too, so `hive update` never ends at the same error again.
    #[test]
    fn an_apply_goes_on_when_the_undo_can_never_be_verified() {
        fn check(host: UserHost, home: &Path, runner: &impl CommandRunner) {
            let arguments = args(home, host, UserMode::Apply);
            let installed = execute(UserOperation::Install, &arguments, runner).expect("install");
            let backup = installed.data.expect("data")["backup"]
                .as_str()
                .expect("backup")
                .to_owned();
            let path = home.join(&backup).join("manifest.json");
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_ne!(manifest["host_mutations"], json!([]), "{host:?}");
            manifest["host_owned_state"] = serde_json::Value::Null;
            fs::write(&path, manifest.to_string()).unwrap();
            let journal = UserTransactionJournal {
                schema_version: 1,
                host,
                plan_digest: manifest["plan_digest"].as_str().unwrap().to_owned(),
                backup,
            };
            let journal_path = home.join(transaction_journal_relative(host));
            fs::create_dir_all(journal_path.parent().unwrap()).unwrap();
            fs::write(&journal_path, json_line(&journal).unwrap()).unwrap();
            let (archived, _) = archived_transaction(home, host);

            let result = execute(UserOperation::Update, &arguments, runner)
                .unwrap_or_else(|error| panic!("{host:?}: {}", error.message()));
            let data = result.data.expect("data");
            let message = data["interrupted_transaction"].as_str().expect("message");
            assert_archived_with_prompt(home, host, &archived, message);
            let again = execute(UserOperation::Update, &arguments, runner).expect("again");
            assert!(again.data.expect("data")["interrupted_transaction"].is_null());
        }
        for host in [UserHost::Codex, UserHost::Claude] {
            let home = tempdir().expect("tempdir");
            let runner = StatefulHostRunner::new(home.path(), HostSabotage::None);
            check(host, home.path(), &runner);
        }
        let home = tempdir().expect("tempdir");
        let runner = AntigravityRunner::new(home.path());
        check(UserHost::Antigravity, home.path(), &runner);
    }

    #[test]
    fn a_second_command_never_writes_while_another_one_installs() {
        let (temporary, _) = interrupted_like_the_real_case(b"any");
        let root = temporary.path();
        let before = host_files(root);
        let wait = std::time::Duration::from_millis(150);
        let cap = open_user_root(root).expect("root");
        let lease = lock_user_setup(&cap).expect("first command");
        crate::user_setup::retry_pending_hosts(root);
        assert!(
            host_files(root) == before,
            "the automatic retry left it alone"
        );
        let refused = |root: &Path| {
            lock_direct_install(root, wait)
                .err()
                .map(|error| error.message().to_owned())
        };
        let message = refused(root).expect("a second install waits");
        assert!(message.contains("another setup apply"), "{message}");
        assert!(
            message.contains(&std::process::id().to_string()),
            "names the holder: {message}"
        );
        drop(lease);
        assert_eq!(refused(root), None);
        // The first install on a clean home takes the lock too and leaves nothing of it behind.
        let fresh = tempdir().expect("tempdir");
        let first = lock_direct_install(fresh.path(), wait).unwrap_or_else(|_| panic!("free"));
        assert!(refused(fresh.path()).is_some());
        drop(first);
        assert_eq!(fs::read_dir(fresh.path()).unwrap().count(), 0);
    }

    fn command(home: &Path, host: UserHost, mode: UserMode) -> UserCommandArguments {
        UserCommandArguments {
            hosts: vec![host],
            mode,
            user_root: home.to_path_buf(),
        }
    }

    /// Everything on disk but the lock files, which Windows does not let anybody read while they
    /// are locked. Folders count too.
    fn whole_home(home: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
        fn walk(home: &Path, folder: &Path, found: &mut BTreeMap<String, Option<Vec<u8>>>) {
            for entry in fs::read_dir(folder).expect("folder") {
                let path = entry.expect("entry").path();
                let name = portable(path.strip_prefix(home).expect("below the home"));
                if name.starts_with(".hive/config/setup-apply") {
                    continue;
                }
                if path.is_dir() {
                    found.insert(name, None);
                    walk(home, &path, found);
                } else {
                    found.insert(name, Some(fs::read(&path).expect("file")));
                }
            }
        }
        let mut found = BTreeMap::new();
        walk(home, home, &mut found);
        found
    }

    /// OV170-336 finding 1: whatever the parent check said, an install without the lock stops
    /// before it reads or repairs the other command's unfinished work.
    #[test]
    fn no_parent_check_lets_an_install_go_on_without_the_lock() {
        let (temporary, _) = interrupted_like_the_real_case(b"any");
        let home = temporary.path();
        let host = UserHost::Antigravity;
        let run = |parent_check, operation| {
            apply_bridged(
                operation,
                &command(home, host, UserMode::Apply),
                &AntigravityRunner::new(home),
                crate::update_bridge::Bridge {
                    result: None,
                    parent_check,
                },
            )
        };
        let cap = open_user_root(home).expect("root");
        let lease = lock_user_setup(&cap).expect("the other command");
        // The failure note for the next run, after an older updater, is the one new file.
        let state = || {
            let mut files = whole_home(home);
            files.remove(crate::update_help::MARKER);
            files
        };
        let before = state();
        let checks = [
            None,
            Some("timeout"),
            Some("spawn-failed"),
            Some("query-failed"),
            Some("hive-parent-unproved"),
            Some("proven"),
        ];
        for parent_check in checks {
            for operation in [UserOperation::Install, UserOperation::Update] {
                let result = run(parent_check, operation);
                assert_eq!(result.exit_code, 3, "{parent_check:?}: {}", result.message);
                assert!(
                    result.message.contains("another setup apply"),
                    "{parent_check:?}: {}",
                    result.message
                );
                assert!(state() == before, "{parent_check:?} changed the home");
            }
        }
        drop(lease);
        let result = run(Some("timeout"), UserOperation::Install);
        assert_eq!(result.exit_code, 0, "{}", result.message);
        let done = whole_home(home);
        let result = run(None, UserOperation::Install);
        assert_eq!(result.exit_code, 0, "{}", result.message);
        assert!(
            host_files(home).keys().all(|path| done.contains_key(path)),
            "a second run has nothing left to do"
        );
    }

    /// OV170-336 finding 5: at every file operation of an update, a session starts and somebody
    /// checks and previews the installation. None of them changes a byte, and the update ends
    /// like one that nobody watched.
    fn watched_update(host: UserHost) {
        let installed = || {
            let temporary = tempdir().expect("tempdir");
            write_operational_setup(temporary.path(), &[host.as_str()]);
            seed_historical_09x_user_install(temporary.path(), "0.16.1", host);
            let cache = host_copies_plugin(temporary.path(), host, "0.16.1");
            append(&cache.join(PRODUCT_UPDATE), "my line");
            temporary
        };
        let update = |home: &Path| {
            let result = apply_bridged(
                UserOperation::Update,
                &command(home, host, UserMode::Apply),
                &StatefulHostRunner::new(home, HostSabotage::None),
                crate::update_bridge::Bridge {
                    result: None,
                    parent_check: None,
                },
            );
            assert_eq!(result.exit_code, 0, "{}", result.message);
            let mut files = whole_home(home);
            // Backup names and the digests of records that name them differ between two runs.
            files.retain(|path, _| {
                path.starts_with(".hive/marketplaces")
                    || path.starts_with(".hive/backups/user-edits/")
            });
            files.remove(".hive/backups/user-edits/record.json");
            files
        };
        let clean = installed();
        let expected = update(clean.path());

        let temporary = installed();
        let home = temporary.path().to_path_buf();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(BTreeMap::<String, usize>::new()));
        let watched = [
            plugin_file(host, PRODUCT_UPDATE),
            format!(".hive/install/{}.json", host.as_str()),
            portable(&transaction_journal_relative(host)),
            user_edits::RECORD.to_owned(),
        ];
        let (count, folder) = (seen.clone(), home.clone());
        claim_recovery::watch(Some(Box::new(move |path| {
            let known = watched.iter().any(|name| name == path);
            if !known && !path.ends_with("/manifest.json") {
                return;
            }
            *count.borrow_mut().entry(path.to_owned()).or_default() += 1;
            let before = whole_home(&folder);
            let home = folder.clone();
            // Another process holds no share of this thread's lock, and neither does a thread.
            std::thread::spawn(move || {
                user_edits::host_copies::keep_at_session_start(&home);
                for mode in [UserMode::Validate, UserMode::DryRun] {
                    let _ = execute_command(
                        UserOperation::Install,
                        &command(&home, host, mode),
                        &StatefulHostRunner::new(&home, HostSabotage::None),
                    );
                }
                let _ = configured_host_has_open_transaction(&home, selected_host(host));
            })
            .join()
            .expect("the other commands");
            assert!(whole_home(&folder) == before, "changed at {path}");
        })));
        let files = update(&home);
        claim_recovery::watch(None);
        assert!(files == expected, "the watched update ended differently");
        let seen = seen.borrow();
        for path in [
            plugin_file(host, PRODUCT_UPDATE),
            format!(".hive/install/{}.json", host.as_str()),
            portable(&transaction_journal_relative(host)),
        ] {
            assert!(seen.get(&path).is_some_and(|count| *count > 3), "{seen:?}");
        }
    }

    #[test]
    fn a_session_start_or_a_check_changes_nothing_while_claude_is_updated() {
        watched_update(UserHost::Claude);
    }

    #[test]
    fn a_session_start_or_a_check_changes_nothing_while_codex_is_updated() {
        watched_update(UserHost::Codex);
    }

    /// The same for what a killed update left: only an apply or a recovery cleans it up.
    #[test]
    fn a_check_leaves_an_interrupted_update_to_the_next_install() {
        let host = UserHost::Codex;
        for path in [
            portable(&transaction_journal_relative(host)),
            plugin_file(host, PRODUCT_UPDATE),
        ] {
            for stop in 1.. {
                let temporary = tempdir().expect("tempdir");
                let home = temporary.path();
                write_operational_setup(home, &[host.as_str()]);
                seed_historical_09x_user_install(home, "0.16.1", host);
                let cache = host_copies_plugin(home, host, "0.16.1");
                append(&cache.join(PRODUCT_UPDATE), "my line");
                let runner = StatefulHostRunner::new(home, HostSabotage::None);
                let run = |mode| {
                    execute_command(UserOperation::Update, &command(home, host, mode), &runner)
                };
                claim_recovery::stop_at(Some((&path, stop)));
                let killed =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(UserMode::Apply)))
                        .is_err();
                claim_recovery::stop_at(None);
                if !killed {
                    assert!(stop > 4, "{path}: {stop}");
                    break;
                }
                let before = whole_home(home);
                let _ = run(UserMode::Validate);
                let _ = run(UserMode::DryRun);
                assert!(whole_home(home) == before, "{path} stop {stop}");
                let cap = open_user_root(home).expect("root");
                let lease = lock_user_setup(&cap).expect("another command");
                user_edits::host_copies::keep_at_session_start(home);
                assert!(whole_home(home) == before, "{path} stop {stop}: session");
                drop(lease);
                let result = run(UserMode::Apply);
                assert_eq!(
                    result.exit_code, 0,
                    "{path} stop {stop}: {}",
                    result.message
                );
            }
        }
    }
}

#[cfg(test)]
mod pre_0_17_role_swap_authentication {
    use super::*;

    /// 0.17.0 swapped the Apollon and Demeter roles (OV170-015). A Korean 0.16.1 projection
    /// still carries the old descriptions and must authenticate for update (found on the
    /// maintainer PC with 0.17.0-test.1).
    #[test]
    fn korean_0_16_1_apollon_and_demeter_projections_authenticate() {
        for (name, description) in [
            ("apollon", "(apollon) 글을 쓰고 다듬으며 요청문과 프롬프트를 정리. 사용자가 apollon, 아폴론, Apollo, 아폴로 중 하나를 부를 때만 사용."),
            ("demeter", "(demeter) Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전. 사용자가 demeter, 데메테르 중 하나를 부를 때만 사용."),
        ] {
            let relative = format!("skills/{name}/SKILL.md");
            let source = HISTORICAL_USER_SKILL_CONTENTS
                .iter()
                .find(|(release, _)| *release == "0.16.1")
                .and_then(|(_, files)| files.iter().find(|(path, _)| *path == relative))
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
                .expect("frozen 0.16.1 Skill");
            let installed: String = source
                .lines()
                .map(|line| {
                    if line.starts_with("description:") {
                        format!("description: {description}")
                    } else {
                        line.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
                + if source.ends_with('\n') { "\n" } else { "" };
            for host in [UserHost::Codex, UserHost::Claude] {
                let path = format!(
                    ".hive/marketplaces/{}/plugins/aigent-hive/{relative}",
                    host.as_str()
                );
                assert!(
                    historical_user_artifact_matches(
                        "0.16.1",
                        host,
                        &path,
                        &sha256_digest(installed.as_bytes())
                    ),
                    "{name} Korean 0.16.1 projection for {}",
                    host.as_str()
                );
            }
        }
    }
}
