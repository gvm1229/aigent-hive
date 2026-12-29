//! Command registry, typo suggestions and readable help.
//! Suggestions use edit distance and prefixes over this table only; no model is called.
use crate::user_setup::InterfaceLanguage;
use std::fmt::Write as _;
use std::process::ExitCode;

/// Help and suggestion text stays inside a standard 80-column terminal.
pub(crate) const COLUMNS: usize = 80;
const MAX_SUGGESTIONS: usize = 3;
/// Options every command accepts before its own parser runs.
const GLOBAL_OPTIONS: &[&str] = &["--help", "--output", "--quiet", "--version"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Start,
    Setup,
    Knowledge,
    Update,
    Diagnose,
    Advanced,
}

const GROUPS: [(Group, &str, &str); 6] = [
    (Group::Start, "시작하기", "Getting started"),
    (Group::Setup, "설정", "Configuration"),
    (Group::Knowledge, "지식", "Knowledge"),
    (Group::Update, "갱신", "Updates"),
    (Group::Diagnose, "진단", "Diagnostics"),
    (Group::Advanced, "고급", "Advanced"),
];

pub(crate) struct Command {
    pub(crate) name: &'static str,
    group: Group,
    ko: &'static str,
    en: &'static str,
    /// Closed first-word actions. Empty means the command takes no subcommand check.
    pub(crate) subcommands: &'static [&'static str],
    /// Every option the command's parsers accept; a drift test reads the parser sources.
    pub(crate) options: &'static [&'static str],
    /// The first example is the default. A later one is chosen when it names the subcommand.
    examples: &'static [&'static str],
}

const fn command(
    name: &'static str,
    group: Group,
    ko: &'static str,
    en: &'static str,
    subcommands: &'static [&'static str],
    options: &'static [&'static str],
    examples: &'static [&'static str],
) -> Command {
    Command {
        name,
        group,
        ko,
        en,
        subcommands,
        options,
        examples,
    }
}

const SETUP_OPTIONS: &[&str] = &[
    "--address",
    "--answer",
    "--answers",
    "--antigravity-statusline",
    "--apply",
    "--backup-dir",
    "--capabilities",
    "--claude-browser-deny",
    "--claude-memory-off",
    "--claude-statusline",
    "--confirm",
    "--describe",
    "--discard-pending",
    "--dry-run",
    "--host-update-ask",
    "--id",
    "--index-rebuild-scope",
    "--input-channel",
    "--interaction",
    "--interactive",
    "--join",
    "--key-file",
    "--merge",
    "--monitor-confirm",
    "--non-interactive",
    "--plan",
    "--progress",
    "--project",
    "--question",
    "--quick-answers",
    "--reconfigure-role",
    "--resume",
    "--review",
    "--review-answers",
    "--scope",
    "--section",
    "--show",
    "--step",
    "--summary",
    "--target",
    "--user-root",
    "--validate",
];
const INSTALL_OPTIONS: &[&str] = &[
    "--apply",
    "--dry-run",
    "--host",
    "--hosts",
    "--recover",
    "--scope",
    "--user-root",
    "--validate",
];
const UNINSTALL_OPTIONS: &[&str] = &["--confirm", "--dry-run", "--resume", "--user-root"];
const UPDATE_OPTIONS: &[&str] = &[
    "--apply",
    "--bundle",
    "--channel",
    "--check",
    "--confirm",
    "--direct-handoff",
    "--dry-run",
    "--exact-major-target",
    "--finish",
    "--host",
    "--hosts",
    "--interactive",
    "--major-confirmation",
    "--non-interactive",
    "--recover",
    "--request",
    "--scope",
    "--target",
    "--user-root",
    "--validate",
];
const KNOWLEDGE_OPTIONS: &[&str] = &[
    "--address",
    "--alias",
    "--allow-mass-delete",
    "--answer",
    "--apply",
    "--as-of",
    "--authorization-id",
    "--authorization-token",
    "--batch",
    "--bundle",
    "--byte-budget",
    "--candidates",
    "--capabilities",
    "--capability",
    "--category",
    "--claim",
    "--claim-key",
    "--code-only",
    "--collection",
    "--collections",
    "--computer",
    "--confidential-collection",
    "--confirm",
    "--confirm-current-action",
    "--confirm-global-promotion",
    "--confirm-optimize-adopt",
    "--confirm-optimize-restore",
    "--confirm-subject-assignment",
    "--confirm-subject-restore",
    "--consent-digest",
    "--current-version",
    "--draft",
    "--dry-run",
    "--engine",
    "--except",
    "--exclude-conflicts",
    "--expansions",
    "--expected-sha256",
    "--expected-source-digest",
    "--expires-at",
    "--fingerprint",
    "--force",
    "--format",
    "--host",
    "--host-memory",
    "--id",
    "--include-deprecated",
    "--include-untracked",
    "--input",
    "--inventory",
    "--keep",
    "--keep-global",
    "--key-file",
    "--key-replaced",
    "--kind",
    "--language",
    "--limit",
    "--local-only",
    "--max-seconds",
    "--merge",
    "--mode",
    "--no-cluster",
    "--node-id",
    "--nonce",
    "--offset",
    "--operation",
    "--organization",
    "--page-id",
    "--password-changed",
    "--period",
    "--pin",
    "--plan",
    "--plan-digest",
    "--preview",
    "--preview-digest",
    "--prior-inventory",
    "--project",
    "--provider",
    "--python",
    "--query",
    "--quick",
    "--reason",
    "--rebuild-mode",
    "--receipt",
    "--receipt-digest",
    "--region",
    "--replace-backup",
    "--replacement",
    "--request",
    "--request-digest",
    "--review",
    "--review-after",
    "--review-digest",
    "--review-id",
    "--rule-conflict",
    "--rules",
    "--scope",
    "--share",
    "--snapshot",
    "--source",
    "--source-locator",
    "--stdin-json",
    "--subject",
    "--tag",
    "--target",
    "--text",
    "--timestamp",
    "--top-k",
    "--undo",
    "--usage",
    "--user-root",
    "--user-statement",
    "--visibility",
    "--wiki",
    "--workers",
    "--write-receipt",
];
/// Source Wiki shares the knowledge graph and vector parsers.
const SOURCE_WIKI_OPTIONS: &[&str] = &[
    "--authorization-id",
    "--authorization-token",
    "--capabilities",
    "--collection",
    "--collections",
    "--confirm-current-action",
    "--consent-digest",
    "--engine",
    "--expires-at",
    "--format",
    "--host",
    "--input",
    "--language",
    "--limit",
    "--max-seconds",
    "--node-id",
    "--nonce",
    "--operation",
    "--python",
    "--query",
    "--rebuild-mode",
    "--receipt",
    "--request-digest",
    "--scope",
    "--tag",
    "--target",
    "--text",
    "--top-k",
    "--usage",
    "--user-root",
    "--visibility",
    "--workers",
];
const USAGE_OPTIONS: &[&str] = &[
    "--account-digest",
    "--action",
    "--advice",
    "--apply",
    "--approval",
    "--auto",
    "--automatic-limit",
    "--confirm",
    "--confirm-install",
    "--confirm-session-disable",
    "--dry-run",
    "--event",
    "--host",
    "--kind",
    "--limit",
    "--paid-ok",
    "--pass-through",
    "--permit",
    "--preview",
    "--process-id",
    "--refresh",
    "--remaining-percent",
    "--request",
    "--run",
    "--session",
    "--session-id",
    "--source",
    "--stdin-json",
    "--stop-at",
    "--threshold-remaining-percent",
    "--threshold-used-percent",
    "--target",
    "--target-from-stdin",
    "--task",
    "--task-id",
    "--threshold",
    "--tool",
    "--user-root",
    "--window",
];
const PROJECT_OPTIONS: &[&str] = &[
    "--alias",
    "--apply",
    "--approve-protected",
    "--approve-skill-merge",
    "--check",
    "--confirm",
    "--dry-run",
    "--finish",
    "--hook",
    "--id",
    "--recover",
    "--scan",
    "--skill-merge-inputs",
    "--skill-merges",
    "--stdin-json",
    "--target",
    "--user-root",
    "--validate",
];
const AGENT_OPTIONS: &[&str] = &[
    "--accept-decision-digest",
    "--accept-definition-digest",
    "--capabilities",
    "--catalog",
    "--catalog-attestation",
    "--host",
    "--previous-request",
    "--prior-decision",
    "--profile",
    "--project-root",
    "--purpose",
    "--receipt",
    "--request",
    "--role",
    "--root",
    "--scope",
    "--trust-root",
    "--user-root",
];
const ORCHESTRATION_OPTIONS: &[&str] = &[
    "--action",
    "--apply",
    "--authority",
    "--authority-id",
    "--capabilities",
    "--control-epoch",
    "--dry-run",
    "--emergency",
    "--event",
    "--expected-head",
    "--from-run",
    "--grant",
    "--now",
    "--receipt",
    "--recover",
    "--request-digest",
    "--run",
    "--subject-authority",
    "--target",
    "--task",
    "--trust-root",
    "--user-root",
];
const MSG_OPTIONS: &[&str] = &[
    "--advisor",
    "--archive",
    "--binding",
    "--builder",
    "--check",
    "--claim",
    "--confirm",
    "--effort",
    "--event",
    "--file",
    "--flow",
    "--from",
    "--host",
    "--id",
    "--key",
    "--kind",
    "--lease",
    "--message",
    "--model",
    "--note-file",
    "--now",
    "--older-than",
    "--option",
    "--process-id",
    "--provider",
    "--question-file",
    "--recommend",
    "--receipt",
    "--result",
    "--return",
    "--reviewer",
    "--reviewer-provider",
    "--role",
    "--session-id",
    "--state",
    "--target",
    "--task",
    "--to",
    "--ttl",
    "--user-root",
    "--worker",
    "--worktree",
];
const STOP_OPTIONS: &[&str] = &[
    "--confirm",
    "--flow",
    "--now",
    "--reason",
    "--target",
    "--task",
    "--user-root",
];
const SUMMON_OPTIONS: &[&str] = &[
    "--action",
    "--authority",
    "--authority-id",
    "--capabilities",
    "--control-epoch",
    "--event",
    "--expected-head",
    "--now",
    "--request-digest",
    "--run",
    "--target",
    "--task",
    "--trust-root",
    "--user-root",
];
const RUN_OPTIONS: &[&str] = &[
    "--account-digest",
    "--all",
    "--candidate",
    "--capabilities",
    "--claim-nudge",
    "--class",
    "--confirm",
    "--dispatch-intent",
    "--evaluation",
    "--event",
    "--host",
    "--next",
    "--off",
    "--plan",
    "--process-id",
    "--pull-request",
    "--reason",
    "--record",
    "--request",
    "--role",
    "--rule",
    "--run",
    "--session-id",
    "--stdin-json",
    "--summary",
    "--target",
    "--task",
    "--threshold",
    "--user-root",
];
const POLICY_OPTIONS: &[&str] = &[
    "--confirm",
    "--event",
    "--expected-context",
    "--expected-policy",
    "--host",
    "--input",
    "--review-run",
    "--stdin-json",
    "--target",
];
const KOREAN_OPTIONS: &[&str] = &[
    "--after",
    "--before",
    "--candidate",
    "--confirm-pack",
    "--consent-digest",
    "--input",
    "--output-file",
    "--profile",
    "--target",
];

#[rustfmt::skip]
pub(crate) const COMMANDS: &[Command] = &[
    command("install", Group::Start, "사용자 환경에 Hive 설치·확인", "Install or check Hive for your user",
        &[], INSTALL_OPTIONS,
        &["hive install --scope user --hosts codex,claude --dry-run",
          "hive install --scope user --hosts codex,claude --apply",
          "hive install --scope user --hosts codex,claude --validate"]),
    command("setup", Group::Start, "처음 설정 또는 프로젝트 설정", "First-time or project setup",
        &["feature"], SETUP_OPTIONS,
        &["hive setup", "hive setup --target .", "hive setup --target . --show",
          "hive setup feature status --id vector-search"]),
    command("doctor", Group::Start, "설치 상태 확인", "Inspect the installation",
        &[], &[], &["hive doctor"]),
    command("check-target", Group::Start, "프로젝트 폴더 사용 가능 여부 확인", "Check a project folder",
        &[], &[], &["hive check-target ."]),
    command("project", Group::Setup, "프로젝트 Hive 지침 갱신", "Upgrade a project's Hive harness",
        &["upgrade", "sync", "repair", "registry", "register", "list"], PROJECT_OPTIONS,
        &["hive project upgrade --target . --scan",
          "hive project sync --target .",
          "hive project sync --target . --check",
          "hive project repair --target .",
          "hive project upgrade --target . --dry-run",
          "hive project upgrade --target . --apply"]),
    command("agent", Group::Setup, "사용자 정의 에이전트 관리", "Manage custom agents",
        &["preview", "recommend", "create", "apply", "validate", "preflight", "attest", "route",
          "disable", "remove"], AGENT_OPTIONS, &["hive agent --help"]),
    command("role", Group::Setup, "역할 확인과 인계 기록", "Validate roles and record handoffs",
        &["validate", "handoff"], &["--request", "--role", "--target"],
        &["hive role validate --target . --role <role-id>"]),
    command("roster", Group::Setup, "하위 기능 이름 목록과 역할 배정 보기", "Show named roles and assignments",
        &["check", "models"], &["--capabilities", "--difficulty", "--from-host", "--host", "--refresh", "--role",
          "--session-model", "--pre-stable-review", "--product-version", "--review-permit", "--target",
          "--user-root"],
        &["hive roster --target . --user-root <home>",
          "hive roster models --host claude --role worker --target . --user-root <home> --output json"]),
    command("design", Group::Setup, "동봉 디자인 묶음 보기", "Show the bundled design sources",
        &["status"], &["--output"], &["hive design status"]),
    command("summon", Group::Setup, "하위 기능 이름으로 호출", "Call a function by its named role",
        &[], SUMMON_OPTIONS, &["hive summon --help"]),
    command("msg", Group::Setup, "역할 사이 메시지 보내기·받기", "Send and read role messages",
        &["send", "inbox", "claim", "ack", "status", "flow", "decide", "cancel-ack", "prune", "hooks", "hook"], MSG_OPTIONS,
        &["hive msg inbox --target . --user-root ~",
          "hive msg send --to artemis --from athena --file a.md --target . --user-root ~",
          "hive msg status --id <message-id> --target . --user-root ~",
          "hive msg flow start --builder hephaistos --reviewer athena --task t1 --file a.md --target . --user-root ~",
          "hive msg hooks preview --host claude --role athena --target . --user-root ~",
          "hive msg decide list --state open --target . --user-root ~"]),
    command("stop", Group::Setup, "새 메시지 중지와 취소 요청", "Stop new messages and request cancel",
        &["status", "clear"], STOP_OPTIONS,
        &["hive stop --target . --user-root ~",
          "hive stop status --target . --user-root ~",
          "hive stop clear --confirm <stop-digest> --target . --user-root ~"]),
    command("knowledge", Group::Knowledge, "지식 저장·검색·관리", "Save, find and manage knowledge",
        &["ingest", "add", "query", "graph", "list", "read", "promote", "lint", "delete",
          "suppress", "remember", "retrieve", "prompt-context", "rule-reminder", "optimize", "cloud", "subjects", "host-memory", "authorize-confidential",
          "authorize-collection", "collection", "refresh", "scan", "export", "import", "transfer",
          "vector"], KNOWLEDGE_OPTIONS,
        &["hive knowledge lint --target .",
          "hive knowledge query --target . --text build",
          "hive knowledge retrieve --user-root <home> --target . --query build",
          "hive knowledge remember --user-root <home> --scope global --user-statement \"Use pnpm\" --claim-key build-tool",
          "hive knowledge list --target ."]),
    command("source-wiki", Group::Knowledge, "Hive 소스 위키 검사·검색", "Check or search the Hive source Wiki",
        &["lint", "index", "query", "graph", "vector"], SOURCE_WIKI_OPTIONS,
        &["hive source-wiki lint --target .",
          "hive source-wiki query --target . --language ko --text help"]),
    command("index", Group::Knowledge, "지식 검색 색인 다시 만들기", "Rebuild the knowledge index",
        &["rebuild"], &["--target", "--user-root"],
        &["hive index rebuild --user-root <home>", "hive index rebuild --target <legacy-project>"]),
    command("update", Group::Update, "Hive 갱신 또는 새 버전 확인", "Update Hive or check for a new version",
        &["repair"], UPDATE_OPTIONS,
        &["hive update", "hive update --channel test --confirm",
          "hive update --check", "hive update repair"]),
    command("migration", Group::Update, "갱신 뒤 AI 에이전트용 이전 안내", "Show the AI agent migration guide",
        &["guide", "old-formats"], &["--from", "--user-root"],
        &["hive migration guide", "hive migration guide --from 0.16.1 --output json",
          "hive migration old-formats"]),
    command("uninstall", Group::Update, "사용자 환경에서 Hive 제거", "Remove Hive from your user",
        &[], UNINSTALL_OPTIONS, &["hive uninstall --dry-run"]),
    command("release", Group::Update, "내려받은 릴리스 묶음 검증", "Verify a downloaded release bundle",
        &["verify"], &["--bundle"], &["hive release verify --bundle <release-dir>"]),
    command("usage", Group::Diagnose, "사용량 확인과 사용량 모니터", "Check usage and the usage monitor",
        &["check", "probe-native", "monitor", "show", "status", "threshold", "session",
          "capture", "statusline", "relay", "summarize-tokens", "fallback-install", "authorize",
          "exception"],
        USAGE_OPTIONS,
        &["hive usage threshold --user-root <home> --remaining-percent 20",
          "hive usage monitor status --user-root <home>",
          "hive usage monitor set --tool claude --limit weekly --threshold 15",
          "hive usage monitor set --auto weekly_floor_percent=10",
          "hive usage monitor set --advice off --automatic-limit off",
          "hive usage monitor continue --session <id>",
          "hive usage monitor approvals --target .",
          "hive usage status --target . --session-id <id> --process-id <pid>",
          "hive usage show --host codex --user-root <home>"]),
    command("storage", Group::Diagnose, "Hive 저장 공간 측정", "Measure Hive storage",
        &["backup", "home", "worktree", "scratch"],
        &["--base", "--confirm", "--date", "--dry-run", "--host", "--id", "--idle-hours", "--move",
          "--path", "--plan-item", "--user-root"],
        &["hive storage", "hive storage backup list", "hive storage home",
          "hive storage worktree register --path <worktree>",
          "hive storage scratch register --path <folder> --plan-item <id>"]),
    command("workspace", Group::Setup, "세션 작업 폴더 규칙 확인·저장", "Show or save session workspace rules",
        &["show", "set", "hook"], &["--host", "--stdin-json", "--target", "--user-root"],
        &["hive workspace show --target .", "hive workspace set --target . workspace"]),
    command("host", Group::Setup, "오래된 호스트 프로그램 갱신", "Update a host program that is too old",
        &["update"], &["--confirm", "--host", "--later", "--never-ask", "--user-root"],
        &["hive host update --host codex", "hive host update --host codex --confirm"]),
    command("prune", Group::Diagnose, "정리할 파일 미리 보기·삭제", "Preview or remove old files",
        &[], &["--confirm", "--dry-run", "--user-root"], &["hive prune --dry-run"]),
    command("report", Group::Diagnose, "문제 보고 자료 만들기", "Prepare a problem report",
        &["preview", "collect", "export"],
        &["--destination", "--issue-code", "--report", "--summary", "--target"],
        &["hive report preview --target ."]),
    command("korean", Group::Diagnose, "한국어 출력 검사", "Check Korean output",
        &["inspect", "verify", "sanitize", "pack"], KOREAN_OPTIONS, &["hive korean --help"]),
    command("session", Group::Advanced, "자동 편집 세션 예약·확인", "Reserve or check edit sessions",
        &["id", "begin", "check", "update", "close", "recover", "slot", "title-hook"],
        &["--approval", "--branch", "--difficulty", "--generation", "--hard", "--host", "--model", "--once",
          "--outcome", "--output", "--path", "--previous-owner-ended", "--process-id",
          "--product-version", "--pull-request", "--purpose", "--retry", "--review-permit", "--session-id", "--size", "--slot", "--state", "--stdin-json", "--target", "--task",
          "--ticket", "--user-root", "--worker", "--worker-ended", "--worktree"],
        &["hive session id", "hive session recover --target .", "hive session slot status --target ."]),
    command("overclock", Group::Advanced, "작업자 수 제한을 잠시 풀기", "Lift the worker limit for a while",
        &["on", "off", "status", "renew"],
        &["--for", "--output", "--target", "--task", "--user-root"],
        &["hive overclock status", "hive overclock on --for 4h", "hive overclock off"]),
    command("run", Group::Advanced, "작업 체크포인트·재개·종료 확인", "Checkpoint, resume or close work",
        &["checkpoint", "resume", "closure", "continuation", "policy-review", "auto-handoff", "open-work"], RUN_OPTIONS,
        &["hive run closure --target . --run <run-id>", "hive run auto-handoff show --target ."]),
    command("orchestration", Group::Advanced, "여러 작업 배정·조율", "Assign and coordinate work",
        &["status", "plan", "dispatch", "receipt", "cancel", "recover", "authority", "migrate"],
        ORCHESTRATION_OPTIONS, &["hive orchestration status --target ."]),
    command("judge", Group::Advanced, "독립 검증 패키지·판정", "Package and judge independent checks",
        &["package", "receipt", "quorum"],
        &["--assignment", "--package", "--request", "--target", "--trust-root"],
        &["hive judge --help"]),
    command("advanced", Group::Advanced, "요청 경로 결정·프롬프트 검증 (에이전트용)",
        "Route requests or check prompts (for agents)",
        &["route", "prompt"],
        &["--confirm-refined-prompt", "--digest", "--request", "--result", "--target-host"],
        &["hive advanced route --request <request.json>",
          "hive advanced prompt validate --request <input.json> --result <result.json>"]),
    command("hook", Group::Advanced, "호스트 hook 처리 (호스트 전용)", "Handle host hooks (hosts only)",
        &[], &["--capabilities", "--capability", "--event", "--input"],
        &["hive hook --help"]),
    command("policy", Group::Advanced, "정책 평가·hook 설정", "Evaluate policy or configure hooks",
        &["evaluate", "hook", "hooks"], POLICY_OPTIONS, &["hive policy --help"]),
    command("discord", Group::Advanced, "Discord 질문·알림 시험·답변자 등록", "Ask on Discord, test notices, register answerer",
        &["ask", "wait", "answer", "inbound", "test", "bot-check", "register"],
        &["--cancel", "--category", "--channel-id", "--choice", "--fields", "--host", "--id", "--language", "--option", "--question", "--timeout", "--user-root"],
        &["hive discord ask --help"]),
];

pub(crate) fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// Top-level spellings retired in 0.16.0. Each now runs only as `hive advanced <name>`.
/// No shipped hook, Skill, template or installer calls them, so the old spelling only explains
/// the move and never runs the command.
pub(crate) const MOVED_TO_ADVANCED: &[&str] = &["route", "prompt"];

/// Explains a retired top-level command and exits 2 without running it.
/// A command or option this Hive renamed does not run: one line names the current one. An old host hook
/// ends with 1, which no host reads as "stop this call".
pub(crate) fn renamed_command(arguments: &[String]) -> Option<ExitCode> {
    use hive_core::usage_name_migration::{retired_command, retired_option};
    let (old, new, option) = if let Some((old, new)) = retired_command(arguments) {
        (old, new, false)
    } else {
        let (old, new) = retired_option(arguments)?;
        (old.to_owned(), new.to_owned(), true)
    };
    let hook = !option && arguments.get(1).is_some_and(|action| action == "hook");
    let message = if crate::human_output::language() == InterfaceLanguage::Ko {
        let kind = if option { "옵션" } else { "명령" };
        format!("{old} {kind}의 이름이 {new}(으)로 바뀜")
    } else {
        format!("{old} is now {new}")
    };
    if hook || !crate::human_output::machine() {
        errln!("{message}");
        return Some(ExitCode::from(if hook { 1 } else { 2 }));
    }
    Some(crate::emit_action_result(&crate::ActionResult {
        schema_version: 1,
        action: "UnknownAction",
        status: "error",
        exit_code: 2,
        code: "hive.command-renamed",
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: Some(new.clone()),
        data: Some(serde_json::json!({"retired_command": old, "replacement": new})),
    }))
}

/// `hive loop` ran 14 actions until 0.17.0 (OV170-432). Whatever follows the word, one line names
/// what to use now and the command ends with 2. It reads and writes no file, so the records an
/// older Hive left in `.hive/loops/` and `.hive/runs/*/graph/` stay as they are.
pub(crate) fn removed_command(arguments: &[String]) -> Option<ExitCode> {
    if arguments.first()? != "loop" {
        return None;
    }
    let message = removed_loop_text(crate::human_output::language());
    if !crate::human_output::machine() {
        errln!("{message}");
        return Some(ExitCode::from(2));
    }
    Some(crate::emit_action_result(&crate::ActionResult {
        schema_version: 1,
        action: "UnknownAction",
        status: "error",
        exit_code: 2,
        code: "hive.loop-removed",
        message: message.to_owned(),
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(serde_json::json!({"removed_command": "hive loop"})),
    }))
}

fn removed_loop_text(language: InterfaceLanguage) -> &'static str {
    if language == InterfaceLanguage::Ko {
        "`hive loop`는 0.17.0에서 삭제. 앱의 `/goal`이나 `autonomous-workflow` Skill 사용. 남은 기록은 그대로 보존"
    } else {
        "`hive loop` was removed in 0.17.0. Use the app's `/goal` or the `autonomous-workflow` Skill. Existing records stay as they are"
    }
}

pub(crate) fn moved_command(arguments: &[String]) -> Option<ExitCode> {
    let name = arguments.first()?.as_str();
    if !MOVED_TO_ADVANCED.contains(&name) {
        return None;
    }
    let replacement = format!("hive advanced {name}");
    let example = moved_example(name);
    if crate::human_output::machine() {
        let result = crate::ActionResult {
            schema_version: 1,
            action: "UnknownAction",
            status: "error",
            exit_code: 2,
            code: "hive.command-moved",
            message: format!("hive {name} moved to {replacement}"),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: Some(example.to_owned()),
            data: Some(serde_json::json!({
                "retired_command": format!("hive {name}"),
                "replacement": replacement,
                "help_command": "hive advanced --help",
            })),
        };
        return Some(crate::emit_action_result(&result));
    }
    out!(
        "{}",
        moved_text(name, example, crate::human_output::language())
    );
    Some(ExitCode::from(2))
}

/// The `hive advanced` example for a moved command.
fn moved_example(name: &str) -> &'static str {
    let prefix = format!("hive advanced {name} ");
    find("advanced")
        .and_then(|entry| {
            entry
                .examples
                .iter()
                .find(|example| example.starts_with(&prefix))
        })
        .copied()
        .unwrap_or("hive advanced --help")
}

fn moved_text(name: &str, example: &str, language: InterfaceLanguage) -> String {
    if language == InterfaceLanguage::Ko {
        format!(
            "처리 실패: hive {name} 명령은 hive advanced {name}로 옮겨졌습니다.\n\
             예시: {example}\n\
             다음 단계: hive advanced --help 로 옵션과 예시를 확인하세요.\n"
        )
    } else {
        format!(
            "Failed. hive {name} moved to hive advanced {name}.\n\
             Example: {example}\n\
             Next: see hive advanced --help for options and examples.\n"
        )
    }
}

/// Every option some Hive parser accepts. Only a token outside this set is rejected early,
/// so a registry gap can cost a suggestion but never blocks a valid command.
fn known_anywhere(option: &str) -> bool {
    GLOBAL_OPTIONS.contains(&option)
        || COMMANDS
            .iter()
            .any(|command| command.options.contains(&option))
}

fn looks_like_option(argument: &str) -> bool {
    argument.strip_prefix("--").is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

/// Optimal string alignment distance: insert, delete, substitute or swap neighbours.
fn distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut rows = vec![vec![0usize; right.len() + 1]; left.len() + 1];
    for (index, row) in rows.iter_mut().enumerate() {
        row[0] = index;
    }
    for (index, cell) in rows[0].iter_mut().enumerate() {
        *cell = index;
    }
    for i in 1..=left.len() {
        for j in 1..=right.len() {
            let cost = usize::from(left[i - 1] != right[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && left[i - 1] == right[j - 2] && left[i - 2] == right[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[left.len()][right.len()]
}

/// Allowed edits grow with the typed length so short words do not match everything.
fn limit(length: usize) -> usize {
    match length {
        0..=3 => 1,
        4..=6 => 2,
        _ => 3,
    }
}

/// At most three real candidates, closest first. Leading dashes are ignored when comparing.
pub(crate) fn suggest<'a>(input: &str, candidates: &[&'a str]) -> Vec<&'a str> {
    let typed = input.trim_start_matches('-').to_ascii_lowercase();
    if typed.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &str)> = candidates
        .iter()
        .filter(|candidate| **candidate != input)
        .filter_map(|candidate| {
            let name = candidate.trim_start_matches('-');
            let prefix = typed.len() >= 2 && name.starts_with(&typed);
            let edits = distance(&typed, name);
            if prefix {
                Some((0, *candidate))
            } else {
                (edits <= limit(typed.chars().count())).then_some((edits, *candidate))
            }
        })
        .collect();
    scored.sort_unstable();
    scored.dedup_by(|a, b| a.1 == b.1);
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, candidate)| candidate)
        .collect()
}

fn top_level_candidates() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = COMMANDS.iter().map(|command| command.name).collect();
    names.extend(
        hive_core::sub_functions::SUB_FUNCTIONS
            .iter()
            .map(|sub_function| sub_function.name),
    );
    names.extend(["--help", "--version"]);
    names
}

/// The example for a command, preferring one that uses the named subcommand.
pub(crate) fn example_for(command: &str, subcommand: Option<&str>) -> Option<&'static str> {
    let entry = find(command)?;
    subcommand
        .and_then(|sub| {
            let prefix = format!("hive {command} {sub} ");
            entry
                .examples
                .iter()
                .find(|example| example.starts_with(&prefix))
        })
        .or_else(|| entry.examples.first())
        .copied()
}

pub(crate) fn help_command(command: &str) -> String {
    if command == "project" {
        "hive project upgrade --help".to_owned()
    } else {
        format!("hive {command} --help")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Problem {
    Command,
    Subcommand,
    Option,
}

struct Rejection<'a> {
    problem: Problem,
    command: Option<&'static Command>,
    input: &'a str,
    suggestions: Vec<&'static str>,
    example: Option<String>,
    help: String,
}

/// Rejects an unknown command, subcommand or option before a parser runs, with suggestions.
/// An unknown subcommand is left to its parser unless a close candidate exists.
pub(crate) fn precheck(arguments: &[String]) -> Option<ExitCode> {
    let first = arguments.first()?;
    if first.starts_with('-') || first.starts_with("__") {
        return None;
    }
    let Some(command) = find(first) else {
        let suggestions = suggest(first, &top_level_candidates());
        let (example, help) = match suggestions.first() {
            Some(name) if name.starts_with("--") => {
                (Some(format!("hive {name}")), "hive --help".to_owned())
            }
            Some(name) => match find(name) {
                Some(entry) => (
                    entry.examples.first().map(|e| (*e).to_owned()),
                    help_command(name),
                ),
                // A named sub-function has its own help.
                None => (None, format!("hive {name} --help")),
            },
            None => (None, "hive --help".to_owned()),
        };
        return Some(reject(&Rejection {
            problem: Problem::Command,
            command: None,
            input: first,
            suggestions,
            example,
            help,
        }));
    };
    // Host wire protocols keep their own exact result shapes.
    if crate::human_output::machine_protocol(arguments) {
        return None;
    }
    let rest = &arguments[1..];
    let subcommand = rest
        .first()
        .map(String::as_str)
        .filter(|s| !s.starts_with('-'));
    if let Some(sub) = subcommand
        .filter(|sub| !command.subcommands.is_empty() && !command.subcommands.contains(sub))
    {
        let suggestions = suggest(sub, command.subcommands);
        if !suggestions.is_empty() {
            return Some(reject(&Rejection {
                problem: Problem::Subcommand,
                command: Some(command),
                input: sub,
                example: example_for(command.name, suggestions.first().copied()).map(str::to_owned),
                suggestions,
                help: help_command(command.name),
            }));
        }
    }
    // An option-looking word right after a known option may be that option's value (for example
    // `--text --verbose`), so only the command's own parser may reject it.
    let unknown = rest.iter().enumerate().find_map(|(index, argument)| {
        let after_known_option = index
            .checked_sub(1)
            .and_then(|previous| rest.get(previous))
            .is_some_and(|previous| looks_like_option(previous) && known_anywhere(previous));
        (looks_like_option(argument) && !known_anywhere(argument) && !after_known_option)
            .then_some(argument)
    })?;
    let mut candidates: Vec<&'static str> = command.options.to_vec();
    candidates.extend(
        GLOBAL_OPTIONS
            .iter()
            .filter(|o| **o != "--quiet" && **o != "--version"),
    );
    let known_sub = subcommand.filter(|sub| command.subcommands.contains(sub));
    let narrow = narrowed(arguments);
    if let Some((_, lines)) = &narrow {
        let accepted: Vec<&str> = lines
            .iter()
            .flat_map(|line| line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')))
            .collect();
        candidates.retain(|option| GLOBAL_OPTIONS.contains(option) || accepted.contains(option));
    }
    let narrow = narrow.map(|(name, _)| name);
    Some(reject(&Rejection {
        problem: Problem::Option,
        command: Some(command),
        input: unknown,
        suggestions: suggest(unknown, &candidates),
        // The family's example may use options that the narrower command refuses.
        example: narrow
            .as_deref()
            .map_or_else(|| example_for(command.name, known_sub), narrowed_example)
            .map(str::to_owned),
        help: help_command(narrow.as_deref().unwrap_or(command.name)),
    }))
}

fn reject(rejection: &Rejection) -> ExitCode {
    let name = rejection.command.map_or("", |command| command.name);
    let message = match rejection.problem {
        Problem::Command => format!("unknown top-level action: {}", rejection.input),
        Problem::Subcommand => format!("unknown {name} action: {}", rejection.input),
        Problem::Option => format!("unknown option: {}", rejection.input),
    };
    if crate::human_output::machine() {
        let result = crate::ActionResult {
            schema_version: 1,
            action: "UnknownAction",
            status: "error",
            exit_code: 2,
            code: if rejection.problem == Problem::Command {
                "hive.unknown-action"
            } else {
                "hive.invalid-input"
            },
            message,
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: rejection.example.clone(),
            data: Some(serde_json::json!({
                "suggestions": rejection.suggestions,
                "help_command": rejection.help,
            })),
        };
        return crate::emit_action_result(&result);
    }
    out!(
        "{}",
        rejection_text(rejection, crate::human_output::language())
    );
    ExitCode::from(2)
}

fn rejection_text(rejection: &Rejection, language: InterfaceLanguage) -> String {
    let ko = language == InterfaceLanguage::Ko;
    let name = rejection.command.map_or("", |command| command.name);
    let input = rejection.input;
    let mut text = match (rejection.problem, ko) {
        (Problem::Command, true) => format!("처리 실패: 알 수 없는 명령입니다: {input}\n"),
        (Problem::Command, false) => format!("Failed. Unknown command: {input}\n"),
        (Problem::Subcommand, true) => {
            format!("처리 실패: hive {name}에 없는 하위 명령입니다: {input}\n")
        }
        (Problem::Subcommand, false) => format!("Failed. hive {name} has no action {input}\n"),
        (Problem::Option, true) => format!("처리 실패: hive {name}에 없는 옵션입니다: {input}\n"),
        (Problem::Option, false) => format!("Failed. hive {name} has no option {input}\n"),
    };
    if !rejection.suggestions.is_empty() {
        let list = rejection.suggestions.join(", ");
        if ko {
            writeln!(text, "혹시 이것인가요? {list}").expect("formatting a String");
        } else {
            writeln!(text, "Did you mean? {list}").expect("formatting a String");
        }
    }
    if let Some(example) = &rejection.example {
        if ko {
            writeln!(text, "예시: {example}").expect("formatting a String");
        } else {
            writeln!(text, "Example: {example}").expect("formatting a String");
        }
    }
    let help = &rejection.help;
    if ko {
        writeln!(text, "다음 단계: {help} 로 옵션과 예시를 확인하세요.")
    } else {
        writeln!(text, "Next: see {help} for options and examples.")
    }
    .expect("formatting a String");
    text
}

/// Display width with Hangul and other wide characters counted as two columns.
pub(crate) fn width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            if matches!(u32::from(c),
                0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
                    | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6)
            {
                2
            } else {
                1
            }
        })
        .sum()
}

/// Pads with spaces to a display width.
fn pad(text: &str, columns: usize) -> String {
    format!("{text}{}", " ".repeat(columns.saturating_sub(width(text))))
}

/// Wraps one line at spaces. A wrapped `hive ...` syntax line continues four columns deeper.
pub(crate) fn wrap_into(line: &str, output: &mut String) {
    if width(line) <= COLUMNS {
        output.push_str(line);
        output.push('\n');
        return;
    }
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    let continuation = if body.starts_with("hive ") {
        format!("{indent}    ")
    } else {
        indent.to_owned()
    };
    let mut current = indent.to_owned();
    let mut empty = true;
    // A list of values wider than a whole line breaks after a `|`.
    let words = body.split(' ').flat_map(|word| {
        if width(&continuation) + width(word) <= COLUMNS {
            vec![word]
        } else {
            let middle = word
                .match_indices('|')
                .take_while(|(at, _)| *at <= word.len() / 2)
                .last()
                .map_or(word.len(), |(at, _)| at + 1);
            vec![&word[..middle], &word[middle..]]
        }
    });
    for word in words.filter(|word| !word.is_empty()) {
        if !empty && width(&current) + 1 + width(word) > COLUMNS {
            output.push_str(&current);
            output.push('\n');
            current.clone_from(&continuation);
            empty = true;
        }
        if !empty {
            current.push(' ');
        }
        current.push_str(word);
        empty = false;
    }
    output.push_str(&current);
    output.push('\n');
}

pub(crate) fn wrap(text: &str) -> String {
    let mut output = String::new();
    for line in text.lines() {
        wrap_into(line, &mut output);
    }
    output
}

pub(crate) fn top_help(language: InterfaceLanguage) -> String {
    let ko = language == InterfaceLanguage::Ko;
    let mut text = if ko {
        "Aigent Hive: AI 코딩 도구에 지침·지식·안전 장치를 더하는 로컬 도우미

사용법: hive <명령> [옵션]
명령별 옵션 표와 예시: hive <명령> --help
결과는 저장한 언어로 표시. 기계용 출력: --output json
"
    } else {
        "Aigent Hive: a local helper that adds rules, knowledge and safety to AI tools

Usage: hive <command> [options]
Options and examples for one command: hive <command> --help
Results use your saved language. Machine output: --output json
"
    }
    .to_owned();
    for (group, ko_title, en_title) in GROUPS {
        text.push('\n');
        text.push_str(if ko { ko_title } else { en_title });
        text.push('\n');
        for command in COMMANDS.iter().filter(|command| command.group == group) {
            let summary = if ko { command.ko } else { command.en };
            writeln!(text, "  {} {summary}", pad(command.name, 15)).expect("formatting a String");
        }
        if group == Group::Setup {
            let (name, summary) = if ko {
                (
                    "<하위 기능>",
                    "하위 기능 이름으로 Skill 실행 (hive roster --help)",
                )
            } else {
                (
                    "<sub-function>",
                    "Run a Skill by its named role (hive roster --help)",
                )
            };
            writeln!(text, "  {} {summary}", pad(name, 15)).expect("formatting a String");
        }
    }
    text.push_str(if ko {
        "\n버전: hive --version\n"
    } else {
        "\nVersion: hive --version\n"
    });
    text
}

type Row = (&'static str, &'static str, &'static str);

#[derive(Clone, Copy)]
struct Detailed {
    title: &'static str,
    summary: (&'static str, &'static str),
    about: (&'static str, &'static str),
    required: &'static [Row],
    optional: &'static [Row],
    /// Exit codes and what each means for this command. Empty means the common meaning.
    exits: &'static [Row],
    examples: &'static [&'static str],
}

#[rustfmt::skip]
const INSTALL_HELP: Detailed = Detailed {
    title: "hive install",
    summary: ("사용자 환경에 Hive 설치·확인", "install or check Hive for your user"),
    about: ("사용자 폴더에 Hive를 설치하고 고른 AI 도구(호스트)에 연결.\n먼저 --dry-run으로 바뀔 내용을 본 뒤 --apply로 적용.\n--validate는 고른 호스트를 모두 확인했을 때만 종료 번호 0. 확인하지 못하면 5.",
            "Installs Hive in your user folder and connects the chosen AI tools (hosts).\nPreview with --dry-run first, then apply with --apply.\n--validate exits 0 only when every chosen host was checked; 5 when one was not."),
    required: &[
        ("--scope user", "설치 범위 (항상 user)", "Install scope (always user)"),
        ("--hosts <목록>", "쉼표로 구분한 호스트 목록", "Comma-separated hosts"),
        ("", "codex, claude, antigravity 중 선택", "Choose from codex, claude, antigravity"),
        ("", "또는 --host <호스트>를 여러 번", "Or repeat --host <host>"),
        ("--dry-run|--apply|--validate", "미리 보기 | 적용 | 설치 확인", "Preview | apply | check the install"),
    ],
    optional: &[
        ("--recover", "중단된 설치 복구", "Recover an interrupted install"),
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive install --scope user --hosts codex,claude --dry-run",
                "hive install --scope user --hosts codex,claude --apply"],
};

#[rustfmt::skip]
const SETUP_HELP: Detailed = Detailed {
    title: "hive setup",
    summary: ("처음 설정 또는 프로젝트 설정", "first-time or project setup"),
    about: ("옵션 없이 실행하면 사용자 전역 설정을 질문으로 진행.\n--target을 주면 그 프로젝트 폴더를 설정.",
            "Without options, asks the questions for your global user setup.\nWith --target, sets up that project folder."),
    required: &[
        ("--target <폴더>", "설정할 프로젝트 폴더 (프로젝트 설정)", "Project folder (project setup)"),
    ],
    optional: &[
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--interactive", "터미널에서 질문으로 진행", "Ask questions in the terminal"),
        ("--non-interactive", "질문 없이 진행", "Never wait for input"),
        ("--resume", "중단한 설정 이어서 진행", "Continue an interrupted setup"),
        ("--discard-pending", "적용 전 미완료 설정 보관 후 정리", "Keep a copy of an unapplied setup, then clear it"),
        ("--show [--summary]", "현재 설정 보기 (짧은 요약)", "Show the setup (short summary)"),
        ("--describe --section <id>", "설정 항목 설명 보기", "Describe one setup section"),
        ("--answers <yml>", "답변 파일로 설정 (모드 필요)", "Use an answers file (needs a mode)"),
        ("--dry-run|--apply|--validate", "미리 보기 | 적용 | 확인", "Preview | apply | validate"),
        ("--capabilities <json>", "호스트 기능 정보 파일", "Host capability file"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive setup", "hive setup --target .", "hive setup --target . --show"],
};

#[rustfmt::skip]
const JOIN_HELP: Detailed = Detailed {
    title: "hive setup --join",
    summary: ("다른 컴퓨터의 지식을 이 컴퓨터에 연결", "use another computer's knowledge here"),
    about: ("다른 컴퓨터가 클라우드에 올려 둔 Hive 지식을 이 컴퓨터에서도 사용.\n새 컴퓨터에서는 처음 설정(hive setup)이 먼저.\n단계마다 다음에 할 일을 하나씩 표시. 그 일을 마치고 같은 명령을 다시 실행.\n확인하기 전에는 지식을 받거나 보내지 않음.",
            "Uses the Hive knowledge another computer keeps in the cloud on this one too.\nOn a new computer, the first setup (hive setup) comes first.\nEach step names one thing to do. Do it, then run the same command again.\nNo knowledge is received or sent before you confirm."),
    required: &[],
    optional: &[
        ("neon|mongodb|supabase", "다른 컴퓨터가 쓰는 서비스", "Service the other computer uses"),
        ("unsure", "서비스를 기억하지 못할 때", "You do not remember the service"),
        ("separate", "이 컴퓨터의 지식을 따로 사용", "Keep this computer's knowledge separate"),
        ("first", "다른 컴퓨터 없음", "There is no other computer"),
        ("--project <id>", "여러 개를 찾았을 때 쓸 프로젝트", "Project to use when several are found"),
        ("--plan <plan>", "화면에서 물은 요금제의 답", "Answer to the plan question"),
        ("--address <answer>", "인터넷 주소 등록 질문의 답", "Answer to the internet address question"),
        ("--key-file yes", "key를 파일에 보관하는 데 동의", "Agree to keep the key in a file"),
        ("--merge cloud|one-by-one", "지식이 서로 다를 때 합치는 방법", "How to merge knowledge that differs"),
        ("--confirm <code>", "화면에 나온 코드로 연결 확인", "Confirm with the code on the screen"),
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive setup --join neon", "hive setup --join unsure"],
};

#[rustfmt::skip]
const UPDATE_HELP: Detailed = Detailed {
    title: "hive update",
    summary: ("Hive 갱신 또는 새 버전 확인", "update Hive or check for a new version"),
    about: ("설치한 Hive와 사용자 환경 연결을 새 버전으로 갱신.\n기본 채널은 stable. 시험판은 --channel test를 직접 지정.",
            "Updates the installed Hive package and its user connections.\nThe default channel is stable. The test channel needs --channel test."),
    required: &[],
    optional: &[
        ("--channel stable|test", "갱신 채널 (기본 stable)", "Update channel (default stable)"),
        ("--confirm", "소프트웨어 갱신만 승인", "Accept only the software update"),
        ("", "설정 질문에는 답하지 않음", "Does not answer setup questions"),
        ("", "AI 에이전트는 --non-interactive와 함께", "AI agents add --non-interactive"),
        ("--interactive", "터미널에서 질문 (JSON과 함께 불가)", "Ask in the terminal (not with JSON)"),
        ("--non-interactive", "입력을 기다리지 않음", "Never wait for input"),
        ("--check", "설치 없이 새 버전만 확인", "Only check for a newer version"),
        ("--finish --request <json>", "repair: 파일별 결정으로 합치기 마무리", "repair: finish with per-file decisions"),
        ("--user-root <폴더>", "사용자 폴더 (--check에는 필수)", "User folder (required with --check)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive update", "hive update --non-interactive --confirm",
                "hive update --check", "hive update repair"],
};

#[rustfmt::skip]
const KNOWLEDGE_HELP: Detailed = Detailed {
    title: "hive knowledge",
    summary: ("지식 저장·검색·관리", "save, find and manage knowledge"),
    about: ("프로젝트와 사용자 지식을 Markdown 원본으로 저장하고 검색.\n하위 명령 하나의 형식: hive knowledge <하위 명령> --help\n주요 하위 명령: remember, retrieve, query, list, read, lint,\nexport, import, transfer, scan, graph, vector",
            "Saves and finds project and user knowledge as canonical Markdown.\nOne subcommand's syntax: hive knowledge <subcommand> --help\nMain subcommands: remember, retrieve, query, list, read, lint,\nexport, import, transfer, scan, graph, vector"),
    required: &[
        ("--target <폴더>", "대상 프로젝트 폴더 (대부분)", "Project folder (most subcommands)"),
        ("--user-root <폴더>", "사용자 폴더 (remember, retrieve 등)", "User folder (remember, retrieve, ...)"),
    ],
    optional: &[
        ("--text <검색어>", "검색어 (query)", "Search text (query)"),
        ("--query <검색어>", "검색어 (retrieve)", "Search text (retrieve)"),
        ("--limit <1..100>", "결과 수 제한", "Result limit"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive knowledge lint --target .",
                "hive knowledge query --target . --text build",
                "hive knowledge retrieve --user-root <home> --target . --query build"],
};

#[rustfmt::skip]
const USAGE_HELP: Detailed = Detailed {
    title: "hive usage",
    summary: ("사용량 확인과 사용량 모니터", "check usage and the usage monitor"),
    about: ("AI 도구 사용량을 확인하고, 남은 양이 기준보다 적으면 알림.\nHive의 자동 작업만 새로 시작하지 않으며, 직접 시킨 일은 그대로 진행.\n하위 명령: show, status, threshold, session, monitor, check,\nprobe-native, capture, relay, summarize-tokens, fallback-install",
            "Checks AI tool usage and tells you when little remains.\nOnly new Hive automatic work is held back; work you ask for goes on.\nSubcommands: show, status, threshold, session, monitor, check,\nprobe-native, capture, relay, summarize-tokens, fallback-install"),
    required: &[
        ("--user-root <폴더>", "사용자 폴더 (show, threshold, monitor)", "User folder (show, threshold, monitor)"),
        ("--target <폴더>", "프로젝트 폴더 (status, check, session)", "Project folder (status, check, session)"),
        ("--session-id <id>", "현재 세션 id, 확인: hive session id", "Current session id, from: hive session id"),
        ("--process-id <번호>", "현재 프로세스 번호 (확인 방법 같음)", "Current process id (same command)"),
    ],
    optional: &[
        ("--host <호스트>", "codex, claude, antigravity 중 하나", "One of codex, claude, antigravity"),
        ("--window <five-hour|weekly|all>", "호스트별로 확인할 한도", "Limit to check, per host"),
        ("--threshold-used-percent <1..100>", "사용한 비율 기준 (호스트별)", "Used-percent threshold (per host)"),
        ("--threshold-remaining-percent <0..99>", "남은 비율 기준 (호스트별)", "Remaining-percent threshold (per host)"),
        ("--confirm", "사용한 비율 50 미만 확인", "Confirm a used value below 50"),
        ("--remaining-percent <0..99>", "확인하는 모든 한도의 남은 양 기준 % (threshold)", "Threshold %, all checked limits (threshold)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive usage threshold --user-root <home> --remaining-percent 20",
                "hive usage threshold --user-root <home> --host claude --window weekly --threshold-used-percent 80",
                "hive usage monitor status --user-root <home>"],
};

#[rustfmt::skip]
const PROJECT_HELP: Detailed = Detailed {
    title: "hive project upgrade",
    summary: ("프로젝트 Hive 지침 갱신", "upgrade a project's Hive harness"),
    about: ("설치한 프로젝트 하네스를 현재 Hive 버전에 맞게 갱신.\n사용자가 고친 내용은 보존. 먼저 --scan 또는 --dry-run으로 확인.",
            "Upgrades an installed project harness to this Hive version.\nYour edits are kept. Check with --scan or --dry-run first."),
    required: &[
        ("--target <폴더>", "갱신할 프로젝트 폴더", "Project folder to upgrade"),
        ("--scan|--dry-run|--apply", "검사 | 미리 보기 | 적용", "Scan | preview | apply"),
        ("--validate|--recover", "또는 확인 | 복구 중 하나", "Or validate | recover"),
    ],
    optional: &[
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--skill-merge-inputs <skill>", "Skill 병합 입력 보기", "Show Skill merge inputs"),
        ("--skill-merges <json>", "Skill 병합 결과 파일", "Skill merge result file"),
        ("--approve-skill-merge <digest>", "확인한 병합 승인", "Approve the reviewed merge"),
        ("--approve-protected <digest>", "답변·승인 파일 변경 승인", "Approve changes to answer and approval files"),
        ("--finish <json>", "repair: 파일별 결정으로 멈춘 갱신 마무리", "repair: finish with per-file decisions"),
        ("--id <이름>", "register: git 기록 없는 폴더의 이름", "register: name for a folder without git"),
        ("--alias <별칭>", "register: 프로젝트 별칭 (최대 5개)", "register: project alias (up to 5)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive project upgrade --target . --scan",
                "hive project upgrade --target . --dry-run",
                "hive project upgrade --target . --apply",
                "hive project repair --target .",
                "hive project register --target . --alias my-app",
                "hive project list"],
};

#[rustfmt::skip]
const SYNC_HELP: Detailed = Detailed {
    title: "hive project sync",
    summary: ("프로젝트를 이 컴퓨터의 Hive에 맞춤", "bring a project in step with this Hive"),
    about: ("프로젝트의 Hive 파일을 이 컴퓨터에 설치된 Hive 버전에 맞춤.\n사용자가 고친 내용은 보존하고 커밋은 하지 않음.\n바꿀 수 없는 사정이 있으면 파일을 그대로 두고 이유를 표시.\n지금 상태만 보려면 --check.",
            "Brings the project's Hive files to the Hive version on this computer.\nYour edits are kept and nothing is committed.\nWhen something stands in the way, files stay as they are and the reason is shown.\nUse --check to only look at the current state."),
    required: &[
        ("--target <dir>", "맞출 프로젝트 폴더", "Project folder to bring in step"),
    ],
    optional: &[
        ("--check", "바꾸지 않고 project.lock과 비교만", "Only compare with project.lock"),
        ("--apply", "맞추기 실행 (기본 동작)", "Bring in step (the default)"),
        ("--hook codex|claude|antigravity", "세션 시작 훅 전용. --check와 함께 불가", "For session start hooks only; not with --check"),
        ("--stdin-json", "훅이 보낸 입력에서 폴더 읽기", "Read the folder from the hook input"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[
        ("0", "맞춤, 바꿀 것 없음 또는 이유를 알리고 보류", "In step, or left as it is with the reason"),
        ("2", "옵션이나 설정 값이 잘못됨", "A wrong option or setting"),
        ("3", "충돌 또는 멈춘 갱신 복구 필요", "A conflict, or a stopped upgrade to recover"),
        ("4", "지원하지 않는 상태", "A state Hive cannot handle"),
        ("5", "맞지 않거나 확인 실패. 다음 행동 표시", "Out of step or a failed check; shows what to do"),
        ("10", "Hive 내부 오류", "An internal Hive error"),
    ],
    examples: &["hive project sync --target .",
                "hive project sync --target . --check"],
};

#[rustfmt::skip]
const REGISTER_HELP: Detailed = Detailed {
    title: "hive project register",
    summary: ("프로젝트를 목록에 등록", "add a project to the catalog"),
    about: ("프로젝트 폴더를 사용자 프로젝트 목록에 등록.\n이름은 git 기록에서 정하고, git 기록이 없는 폴더는 --id로 지정.",
            "Adds a project folder to your project catalog.\nThe name comes from git history; a folder without it needs --id."),
    required: &[],
    optional: &[
        ("--target <폴더>", "등록할 폴더 (기본: 현재 폴더)", "Folder to add (default: current folder)"),
        ("--id <이름>", "git 기록 없는 폴더의 이름", "Name for a folder without git"),
        ("--alias <별칭>", "프로젝트 별칭 (최대 5개)", "Project alias (up to 5)"),
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive project register --target . --alias my-app",
                "hive project register --target . --id notes"],
};

#[rustfmt::skip]
const LIST_HELP: Detailed = Detailed {
    title: "hive project list",
    summary: ("등록한 프로젝트 목록 보기", "show the projects in the catalog"),
    about: ("사용자 프로젝트 목록을 표시.", "Shows the projects in your project catalog."),
    required: &[],
    optional: &[
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive project list", "hive project list --output json"],
};

#[rustfmt::skip]
const STORAGE_HELP: Detailed = Detailed {
    title: "hive storage",
    summary: ("Hive 저장 공간 측정", "measure Hive storage"),
    about: ("하위 명령 없이 실행하면 Hive 파일 용량과 드라이브 여유만 표시하고 변경 없음.\nHades는 Hive가 남긴 임시 항목을 정리하는 기능.",
            "Without an action, reports Hive file sizes and free drive space; changes nothing.\nHades is the part of Hive that removes the temporary items Hive left behind."),
    required: &[],
    optional: &[
        ("backup list|restore|move", "Hive 백업 보기, 복원, 고른 폴더로 옮기기", "List, restore or move Hive backups"),
        ("home", "홈 폴더 바로 아래의 정리 후보 보기", "List items to tidy directly under home"),
        ("worktree", "에이전트 작업 폴더(worktree) 정리 등록", "Register agent worktrees for cleanup"),
        ("", "register | unregister | list | config", "register | unregister | list | config"),
        ("", "병합·clean·PR 없음·미사용 때만 Hades가 삭제", "Removed only when merged, clean, no PR, idle"),
        ("scratch", "계획 항목의 임시 폴더 정리 등록", "Register scratch folders of plan items"),
        ("", "register | close | unregister | list", "register | close | unregister | list"),
        ("", "close로 항목을 닫은 뒤에만 Hades가 삭제", "Removed only after close marks the item closed"),
        ("--id <backup>", "backup restore: 복원할 백업", "backup restore: backup to restore"),
        ("--move <이름>", "home: 보관 폴더로 옮길 항목 (반복 가능)", "home: item to archive (repeatable)"),
        ("--confirm", "home: --move한 항목을 실제로 옮김", "home: really move the --move items"),
        ("--confirm <sha256>", "backup restore|move: 미리 본 내용 승인", "backup restore|move: approve the preview"),
        ("--date <YYYY-MM-DD>", "home: 보관 폴더의 날짜 (기본 오늘)", "home: archive folder date (default today)"),
        ("--path <폴더>", "worktree, scratch: 대상 폴더", "worktree, scratch: the folder"),
        ("", "backup restore: 파일 하나만 복원", "backup restore: restore one file only"),
        ("--base <branch>", "worktree register: 병합 기준 브랜치", "worktree register: branch to merge into"),
        ("--host <이름>", "worktree register: 만든 앱 (기본 hive)", "worktree register: creator (default hive)"),
        ("--idle-hours <n>", "worktree config: 미사용 시간 (기본 24)", "worktree config: idle hours (default 24)"),
        ("--plan-item <id>", "scratch register|close: 계획 항목", "scratch register|close: the plan item"),
        ("--user-root <폴더>", "사용자 폴더 (기본: 홈 폴더)", "User folder (default: home)"),
        ("--dry-run", "hive prune 전용. 삭제 대상 미리 보기", "For hive prune: preview what it removes"),
        ("--output json", "기계용 JSON 출력", "Machine-readable JSON output"),
    ],
    exits: &[],
    examples: &["hive storage", "hive storage home",
                "hive storage worktree register --path <worktree>",
                "hive storage scratch close --plan-item <id>"],
};

/// The Korean placeholders of the option column and the words an English screen uses for them.
const PLACEHOLDERS: &[(&str, &str)] = &[
    ("<검색어>", "<text>"),
    ("<목록>", "<list>"),
    ("<번호>", "<number>"),
    ("<별칭>", "<alias>"),
    ("<이름>", "<name>"),
    ("<말>", "<words>"),
    ("<폴더>", "<dir>"),
    ("<호스트>", "<host>"),
    ("<시간>", "<time>"),
    ("<파일>", "<file>"),
    ("<값>", "<value>"),
];

fn push_rows(text: &mut String, rows: &[Row], ko: bool) {
    for (option, ko_text, en_text) in rows {
        let description = if ko { ko_text } else { en_text };
        let mut option = (*option).to_owned();
        if !ko {
            for (korean, english) in PLACEHOLDERS {
                option = option.replace(korean, english);
            }
        }
        if width(&option) > 28 {
            writeln!(text, "  {option}\n  {} {description}", pad("", 28))
                .expect("formatting a String");
        } else {
            writeln!(text, "  {} {description}", pad(&option, 28)).expect("formatting a String");
        }
    }
}

fn detailed_text(help: &Detailed, syntax: &[String], ko: bool) -> String {
    let (summary, about) = if ko {
        (help.summary.0, help.about.0)
    } else {
        (help.summary.1, help.about.1)
    };
    let mut text = format!("{}: {summary}\n\n{about}\n", help.title);
    // A command that only programs call has no options and no example to show.
    let short = help.required.is_empty() && help.optional.is_empty() && help.examples.is_empty();
    if !short {
        text.push('\n');
        for (heading, rows) in [
            (
                if ko {
                    "필수 옵션"
                } else {
                    "Required options"
                },
                help.required,
            ),
            (if ko { "선택 옵션" } else { "Optional" }, help.optional),
        ] {
            writeln!(text, "{heading}").expect("formatting a String");
            if rows.is_empty() {
                text.push_str(if ko { "  없음\n" } else { "  None\n" });
            }
            push_rows(&mut text, rows, ko);
            text.push('\n');
        }
        text.pop();
    }
    if !help.exits.is_empty() {
        text.push_str(if ko {
            "\n종료 번호\n"
        } else {
            "\nExit codes\n"
        });
        push_rows(&mut text, help.exits, ko);
    }
    if !short {
        text.push_str(if ko { "\n예시\n" } else { "\nExamples\n" });
    }
    for example in help.examples {
        writeln!(text, "  {example}").expect("formatting a String");
    }
    text.push_str(if ko {
        "\n전체 형식\n"
    } else {
        "\nFull syntax\n"
    });
    for line in syntax {
        text.push_str(line);
        text.push('\n');
    }
    wrap(&text)
}

/// Syntax lines (`hive ...`) from a usage text, with no prose.
fn syntax_lines(text: &str, prefix: &str) -> Vec<String> {
    text.lines()
        .filter(|line| {
            let line = line.trim_start();
            (line == prefix || line.starts_with(&format!("{prefix} ")))
                && !line.trim_end().ends_with("--help")
        })
        .map(|line| format!("    {}", line.trim()))
        .collect()
}

fn update_syntax() -> Vec<String> {
    let mut lines = syntax_lines(crate::USAGE, "hive update");
    lines.extend(syntax_lines(crate::update::UPDATE_USAGE, "hive update"));
    lines.push(
        "    hive update --target <dir> --bundle <release-dir> --apply --exact-major-target <X.Y.Z> --major-confirmation <confirmation.json> [--output json]"
            .to_owned(),
    );
    lines
}

fn setup_syntax(ko: bool) -> Vec<String> {
    let mut lines = syntax_lines(crate::USAGE, "hive setup");
    lines.push(String::new());
    lines.push(
        if ko {
            "전역 설정의 전체 형식: hive setup --scope user --help"
        } else {
            "Global user setup syntax: hive setup --scope user --help"
        }
        .to_owned(),
    );
    lines.push(String::new());
    lines.push("MODES:".to_owned());
    let modes = crate::SETUP_USAGE.split("MODES:").nth(1).unwrap_or("");
    // Table rows stay as they are; a hard-wrapped prose paragraph becomes one line to rewrap.
    let mut paragraph = String::new();
    for line in modes.lines().skip(1) {
        if line.starts_with(' ') || line.is_empty() {
            lines.push(line.to_owned());
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(line);
        }
    }
    if !paragraph.is_empty() {
        lines.push(paragraph);
    }
    lines
}

fn knowledge_usage() -> String {
    let usage = crate::knowledge::KNOWLEDGE_USAGE.to_owned();
    #[cfg(feature = "notion-preview")]
    let usage = usage + crate::knowledge::NOTION_KNOWLEDGE_USAGE;
    usage
}

/// The narrowest command that `arguments` name below its family (`setup --join`,
/// `knowledge cloud status`), with its syntax lines. Help and the option check both read it, so
/// a refused option is only ever answered with options and help of the same command.
fn narrowed(arguments: &[String]) -> Option<(String, Vec<String>)> {
    let (family, rest) = arguments.split_first()?;
    match family.as_str() {
        "setup" if rest.iter().any(|argument| argument == "--join") => {
            let name = "setup --join".to_owned();
            let lines = syntax_lines(crate::user_setup::USER_SETUP_USAGE, &format!("hive {name}"));
            Some((name, lines))
        }
        "project" if rest.first().is_some_and(|sub| sub == "sync") => {
            let name = "project sync".to_owned();
            let lines = syntax_lines(crate::USAGE, &format!("hive {name}"));
            Some((name, lines))
        }
        // `vector` has its own help.
        "knowledge" if rest.first().is_some_and(|sub| sub != "vector") => {
            let usage = knowledge_usage();
            let words = rest
                .iter()
                .take(3)
                .take_while(|word| !word.starts_with('-'))
                .count();
            (1..=words).rev().find_map(|count| {
                let name = format!("knowledge {}", rest[..count].join(" "));
                let lines = syntax_lines(&usage, &format!("hive {name}"));
                (!lines.is_empty()).then_some((name, lines))
            })
        }
        _ => None,
    }
}

/// An example of exactly the command `name`.
fn narrowed_example(name: &str) -> Option<&'static str> {
    if name == "setup --join" {
        return JOIN_HELP.examples.first().copied();
    }
    let prefix = format!("hive {name} ");
    let family = find(name.split(' ').next()?)?;
    let mut examples = family.examples.iter();
    examples
        .find(|example| example.starts_with(&prefix))
        .copied()
}

/// Help for one knowledge subcommand, or `None` when the subcommand has its own help.
fn knowledge_subcommand_help(arguments: &[String], ko: bool) -> Option<String> {
    let (name, lines) = narrowed(arguments)?;
    let mut text = format!("hive {name}\n\n");
    text.push_str(if ko { "형식\n" } else { "Syntax\n" });
    for line in lines {
        text.push_str(&line);
        text.push('\n');
    }
    if let Some(example) = narrowed_example(&name) {
        text.push_str(if ko { "\n예시\n" } else { "\nExample\n" });
        writeln!(text, "  {example}").expect("formatting a String");
    }
    text.push_str(if ko {
        "\n전체 지식 명령: hive knowledge --help\n"
    } else {
        "\nAll knowledge commands: hive knowledge --help\n"
    });
    Some(wrap(&text))
}

/// Knowledge options whose value is free text, which may itself read `--help`.
const FREE_TEXT_OPTIONS: &[&str] = &[
    "--alias",
    "--category",
    "--expansions",
    "--query",
    "--reason",
    "--tag",
    "--text",
    "--user-statement",
];

/// Whether a help word stands anywhere except as the value of a free-text option.
fn asks_knowledge_help(arguments: &[String]) -> bool {
    arguments.iter().enumerate().any(|(index, argument)| {
        (argument == "--help" || argument == "-h")
            && !index
                .checked_sub(1)
                .is_some_and(|before| FREE_TEXT_OPTIONS.contains(&arguments[before].as_str()))
    })
}

fn asks_help(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
}

fn only_help(arguments: &[String]) -> bool {
    matches!(arguments, [argument] if argument == "--help" || argument == "-h")
}

/// Detailed help for the main commands. Other commands keep their existing help paths.
pub(crate) fn help_request(arguments: &[String], language: InterfaceLanguage) -> Option<String> {
    let ko = language == InterfaceLanguage::Ko;
    let rest = arguments.get(1..)?;
    if asks_help(rest) {
        if let Some(text) = screens::help(arguments, language) {
            return Some(text);
        }
    }
    match arguments.first()?.as_str() {
        "install" if asks_help(rest) => Some(detailed_text(
            &INSTALL_HELP,
            &syntax_lines(crate::USAGE, "hive install"),
            ko,
        )),
        "setup" if only_help(rest) => Some(detailed_text(&SETUP_HELP, &setup_syntax(ko), ko)),
        "setup" if asks_help(rest) && rest.iter().any(|word| word == "--join") => {
            let (_, syntax) = narrowed(arguments)?;
            Some(detailed_text(&JOIN_HELP, &syntax, ko))
        }
        "update" if only_help(rest) => Some(detailed_text(&UPDATE_HELP, &update_syntax(), ko)),
        "knowledge" if only_help(rest) => Some(detailed_text(
            &KNOWLEDGE_HELP,
            &syntax_lines(&knowledge_usage(), "hive knowledge"),
            ko,
        )),
        "knowledge" if asks_knowledge_help(rest) => knowledge_subcommand_help(arguments, ko),
        "usage" if rest.is_empty() || only_help(rest) => Some(detailed_text(
            &USAGE_HELP,
            &syntax_lines(crate::USAGE, "hive usage"),
            ko,
        )),
        // The shared slot record (OV170-157) has its own help, checked as a snapshot.
        "session" => match rest {
            [slot, rest @ ..] if slot == "slot" && asks_help(rest) => {
                Some(crate::session::SLOT_USAGE.to_owned())
            }
            _ => None,
        },
        // Overclock (OV170-197) has its own help, checked as a snapshot.
        "overclock" if asks_help(rest) => Some(crate::session::OVERCLOCK_USAGE.to_owned()),
        "storage" if asks_help(rest) => Some(detailed_text(
            &STORAGE_HELP,
            &syntax_lines(crate::storage::STORAGE_USAGE, "hive storage"),
            ko,
        )),
        "project" if asks_help(rest) => Some(match rest[0].as_str() {
            "sync" => detailed_text(&SYNC_HELP, &narrowed(arguments)?.1, ko),
            "repair" => wrap(crate::project_upgrade::repair::usage(language)),
            "registry" => wrap(crate::project_upgrade::registry::usage(language)),
            action @ ("register" | "list") => detailed_text(
                if action == "list" {
                    &LIST_HELP
                } else {
                    &REGISTER_HELP
                },
                &syntax_lines(crate::USAGE, &format!("hive project {action}")),
                ko,
            ),
            _ => detailed_text(
                &PROJECT_HELP,
                &syntax_lines(crate::USAGE, "hive project"),
                ko,
            ),
        }),
        _ => None,
    }
}

mod screens;
#[cfg(test)]
mod tests;
