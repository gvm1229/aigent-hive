//! OV170-396: a command that only answers a question works where Hive may read the user root but
//! not write it, as in a host sandbox. Every command of the registry is listed here, so a new one
//! must say which kind it is, and a new read command that needs to write fails this test.

#![allow(clippy::print_stderr)] // A test may say what it left unchecked.

#[path = "support/deny.rs"]
mod deny;
mod support;

use deny::Denied;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const SESSION: &str = "--session-id 11111111-2222-4333-8444-555555555555 --process-id 1";

/// A finished setup that keeps the network out: no update check.
const SETUP: &str = "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n";

/// Command line and the result code on an ordinary user root. `{u}` is the user root, `{p}` a
/// folder other commands use too, `{e}` an empty folder, `{r}` a registered project and `{s}` a session binding. An empty code
/// means that the answer depends on the computer; it must still be the same both times.
const READS: &[(&str, &str)] = &[
    ("doctor", ""),
    ("check-target {p}", ""),
    (
        "migration guide --user-root {u}",
        "hive.migration-guide-shown",
    ),
    ("migration old-formats --user-root {u}", ""),
    (
        "project list --user-root {u}",
        "hive.project-catalog-listed",
    ),
    (
        "project sync --target {e} --check",
        "hive.project-sync-no-hive",
    ),
    (
        "project registry rebuild --scan {r} --user-root {u}",
        "hive.project-registry-preview",
    ),
    ("roster --target {p} --user-root {u}", ""),
    (
        "roster models --host claude --role worker --target {p} --user-root {u}",
        "ok",
    ),
    ("design status", "ok"),
    ("msg inbox --target {p} --user-root {u}", "hive.msg-inbox"),
    (
        "msg decide list --state open --target {p} --user-root {u}",
        "hive.decision-list",
    ),
    (
        "msg hooks preview --host claude --role athena --target {p} --user-root {u}",
        "hive.msg-hooks-preview",
    ),
    (
        "stop status --target {p} --user-root {u}",
        "hive.stop-status",
    ),
    (
        "knowledge retrieve --target {p} --query pnpm --user-root {u}",
        "hive.knowledge-retrieved",
    ),
    (
        "knowledge retrieve --target {p} --project shop --query pnpm --user-root {u}",
        "hive.knowledge-retrieved",
    ),
    (
        "knowledge retrieve --target {p} --mode semantic --query pnpm --user-root {u}",
        "hive.knowledge-retrieved",
    ),
    (
        "knowledge query --target {u} --text pnpm --user-root {u}",
        "hive.knowledge-query-complete",
    ),
    (
        "knowledge list --target {u} --user-root {u}",
        "hive.knowledge-listed",
    ),
    (
        "knowledge lint --target {u} --user-root {u}",
        "hive.knowledge-lint-passed",
    ),
    (
        "knowledge subjects list --user-root {u}",
        "hive.knowledge-subjects-listed",
    ),
    (
        "knowledge subjects preview --user-root {u}",
        "hive.knowledge-subjects-previewed",
    ),
    (
        "knowledge optimize plan --user-root {u}",
        "hive.knowledge-optimize-planned",
    ),
    (
        "knowledge optimize schedule --user-root {u}",
        "hive.knowledge-optimize-schedule",
    ),
    (
        "knowledge host-memory list --user-root {u}",
        "hive.knowledge-host-memory-listed",
    ),
    (
        "knowledge cloud status --user-root {u}",
        "hive.cloud-status",
    ),
    (
        "knowledge cloud conflicts --user-root {u}",
        "hive.cloud-no-conflicts",
    ),
    ("knowledge cloud settings --user-root {u}", "hive.cloud-off"),
    (
        "knowledge cloud add-computer --user-root {u}",
        "hive.cloud-off",
    ),
    (
        "knowledge scan --target {r} --inventory --user-root {u}",
        "hive.knowledge-scan-complete",
    ),
    (
        "knowledge transfer export --preview --scope global --bundle {p}/x.hivekb --user-root {u}",
        "hive.knowledge-transfer-export-previewed",
    ),
    (
        "update --check --user-root {u}",
        "hive.update-check-disabled",
    ),
    (
        "uninstall --dry-run --user-root {u}",
        "hive.uninstall-preview",
    ),
    ("usage show --host claude --user-root {u}", ""),
    (
        "usage status --target {p} {s} --host claude --user-root {u}",
        "",
    ),
    (
        "usage check --target {p} {s} --host claude --user-root {u}",
        "",
    ),
    (
        "usage monitor status --user-root {u}",
        "hive.usage-monitor-complete",
    ),
    ("storage --user-root {u}", "hive.storage-reported"),
    ("storage backup list --user-root {u}", "hive.backups-listed"),
    (
        "storage home --user-root {u}",
        "hive.storage-home-previewed",
    ),
    (
        "storage worktree list --user-root {u}",
        "hive.storage-registry-listed",
    ),
    (
        "storage scratch list --user-root {u}",
        "hive.storage-registry-listed",
    ),
    (
        "prune --dry-run --user-root {u}",
        "hive.storage-prune-previewed",
    ),
    ("workspace show --target {p}", ""),
    ("session id", ""),
    ("session recover --target {p}", ""),
    ("session slot status --target {p}", "hive.slot-status"),
    (
        "overclock status --target {p} --user-root {u}",
        "hive.overclock-off",
    ),
    ("run auto-handoff show --target {p}", ""),
    ("report preview --target {p}", "hive.report-preview"),
    ("setup --show --target {p}", "hive.project-setup-shown"),
    (
        "setup feature status --id vector-search --user-root {u}",
        "hive.user-feature-status",
    ),
    (
        "install --scope user --hosts claude --validate --user-root {u}",
        "",
    ),
];

/// Registry entries without a read above, and why. A command whose reads and writes share one
/// name is listed above by its reading form.
const NOT_READS: &[(&str, &str)] = &[
    ("changes something", "agent create|agent apply|agent disable|agent remove|agent attest|project upgrade|project repair|project register|msg send|msg claim|msg ack|msg flow|msg cancel-ack|msg prune|stop clear|knowledge ingest|knowledge add|knowledge promote|knowledge delete|knowledge suppress|knowledge remember|knowledge authorize-confidential|knowledge authorize-collection|knowledge collection|knowledge refresh|knowledge export|knowledge import|index rebuild|update repair|usage threshold|usage session|usage capture|usage relay|usage fallback-install|usage exception|usage statusline|workspace set|host update|report collect|report export|korean sanitize|korean pack|session begin|session update|session close|overclock on|overclock off|overclock renew|run checkpoint|orchestration plan|orchestration dispatch|orchestration receipt|orchestration cancel|orchestration recover|orchestration authority|orchestration migrate|judge package|judge receipt|judge quorum|discord inbound|discord register|discord ask|discord wait|discord answer"),
    ("answers a host hook, whose own tests cover it", "msg hook|knowledge prompt-context|knowledge rule-reminder|workspace hook|session title-hook|policy hook|policy hooks|hook"),
    ("reads only the files its options name or the project", "agent preview|agent recommend|agent validate|agent preflight|agent route|role validate|role handoff|roster check|summon|msg status|knowledge read|knowledge graph|knowledge vector|source-wiki lint|source-wiki index|source-wiki query|source-wiki graph|source-wiki vector|release verify|usage summarize-tokens|usage authorize|korean inspect|korean verify|session check|run resume|run closure|run continuation|run policy-review|run open-work|orchestration status|advanced route|advanced prompt|policy evaluate"),
    ("calls a host program or a network service", "usage probe-native|discord test|discord bot-check"),
];

/// `(command, subcommands)` of the registry, read from its source.
fn registry() -> Vec<(String, Vec<String>)> {
    let source = include_str!("../src/cli_help.rs");
    let start = source.find("pub(crate) const COMMANDS").expect("registry");
    let table = &source[start..start + source[start..].find("\n];").expect("registry end")];
    let quoted = |text: &str| -> Vec<String> {
        text.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    };
    table
        .split("\n    command(")
        .skip(1)
        .map(|entry| {
            let name = quoted(entry).remove(0);
            // The first list after the two descriptions holds the subcommands.
            let list = &entry[entry.find("&[").expect("subcommands")..];
            (name, quoted(&list[..list.find(']').expect("list end")]))
        })
        .collect()
}

#[test]
fn every_registry_command_is_classified() {
    let registry = registry();
    assert!(registry.len() > 25, "{registry:?}");
    let mut listed: BTreeSet<String> = NOT_READS
        .iter()
        .flat_map(|(_, names)| names.split('|'))
        .map(str::to_owned)
        .collect();
    let mut known = BTreeSet::new();
    for (line, _) in READS {
        let words: Vec<&str> = line.split(' ').collect();
        listed.insert(words[0].to_owned());
        listed.insert(words[..words.len().min(2)].join(" "));
    }
    let mut missing = Vec::new();
    for (name, subcommands) in registry {
        let names: Vec<String> = if subcommands.is_empty() {
            vec![name]
        } else {
            subcommands
                .iter()
                .map(|sub| format!("{name} {sub}"))
                .collect()
        };
        for name in names {
            if !listed.contains(&name) {
                missing.push(name.clone());
            }
            known.insert(name);
        }
    }
    assert!(missing.is_empty(), "add to READS or NOT_READS: {missing:?}");
    let gone: Vec<&str> = NOT_READS
        .iter()
        .flat_map(|(_, names)| names.split('|'))
        .filter(|name| !known.contains(*name))
        .collect();
    assert!(gone.is_empty(), "not in the registry: {gone:?}");
}

/// OV170-449: Codex's Windows sandbox may list the user folder but not open it the usual way, and
/// may not write there either. Reading commands answer as on an ordinary folder.
#[cfg(windows)]
#[test]
fn every_read_command_answers_on_a_user_root_that_only_lists() {
    let computer = Computer::new();
    let ordinary: Vec<_> = READS.iter().map(|(line, _)| computer.run(line)).collect();
    let Some(denied) = computer.deny() else {
        return;
    };
    let restricted = deny::ListOnly::new(&computer.path("home"));
    let mut wrong = Vec::new();
    for ((line, _), (exit, value)) in READS.iter().zip(&ordinary) {
        let (refused_exit, refused) = computer.run(line);
        if (refused_exit, code(&refused)) != (*exit, code(value)) {
            wrong.push(format!(
                "{line}: {exit:?} {} became {refused_exit:?} {refused}",
                code(value)
            ));
        }
    }
    let output = computer
        .command("session id --host codex")
        .output()
        .expect("run Hive");
    let notices = String::from_utf8_lossy(&output.stderr);
    drop(restricted);
    drop(denied);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(notices.is_empty(), "{notices}");
}

/// The narrower open never follows a user folder that is a link.
#[cfg(windows)]
#[test]
fn a_linked_user_root_stays_refused() {
    let computer = Computer::new();
    let junction = computer.path("linked-home");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(computer.path("home"))
        .stdout(std::process::Stdio::null())
        .status()
        .expect("mklink runs");
    assert!(made.success(), "mklink /J");
    let line = "knowledge retrieve --target {p} --query pnpm --user-root {linked}";
    let refused = |computer: &Computer| {
        let (exit, value) =
            computer.run(&line.replace("{linked}", &junction.display().to_string()));
        assert_ne!(exit, Some(0), "{value}");
        assert!(value.to_string().contains("no-follow"), "{value}");
    };
    refused(&computer);
    let restricted = deny::ListOnly::new(&computer.path("home"));
    refused(&computer);
    drop(restricted);
    std::fs::remove_dir(&junction).expect("remove the junction only");
}

struct Computer {
    folder: tempfile::TempDir,
}

impl Computer {
    fn new() -> Self {
        let computer = Self {
            // macOS names its temporary folder through the link `/var`, which Hive refuses.
            folder: tempfile::tempdir_in(hive_core::normalize_platform_root(&std::env::temp_dir()))
                .expect("folder"),
        };
        for name in [
            "home/.hive/config",
            "home/.hive/knowledge/Wiki",
            "home/.hive/knowledge/Raw",
            "empty",
            "plain",
            "shop",
        ] {
            std::fs::create_dir_all(computer.path(name)).expect("folder");
        }
        std::fs::write(computer.path("home/.hive/config/user-setup.yml"), SETUP).expect("setup");
        // No network in a test.
        std::fs::write(
            computer.path("home/.hive/roster.toml"),
            "[model_table]\nrefresh = \"off\"\n",
        )
        .expect("roster");
        computer.ok("knowledge remember --scope global --user-statement Use-pnpm-for-builds --claim-key build-tool --subject build/tool --user-root {u}");
        computer.ok("project register --target {r} --id shop --user-root {u}");
        computer.ok("knowledge retrieve --target {p} --query pnpm --user-root {u}");
        computer
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn run(&self, line: &str) -> (Option<i32>, Value) {
        let mut command = self.command(line);
        if !line.starts_with("check-target") {
            command.args(["--output", "json"]);
        }
        let output = command.output().expect("run Hive");
        (
            output.status.code(),
            serde_json::from_slice(&output.stdout).unwrap_or(Value::Null),
        )
    }

    fn command(&self, line: &str) -> std::process::Command {
        let text = |name| self.path(name).display().to_string();
        let arguments = line.replace("{s}", SESSION);
        let mut command = support::hive();
        command
            .env("HOME", self.path("home"))
            .env("USERPROFILE", self.path("home"))
            .current_dir(self.path("plain"))
            .args(arguments.split(' ').map(|word| {
                word.replace("{u}", &text("home"))
                    .replace("{p}", &text("plain"))
                    .replace("{r}", &text("shop"))
                    .replace("{e}", &text("empty"))
            }));
        command
    }

    fn ok(&self, line: &str) {
        let (exit, value) = self.run(line);
        assert_eq!(exit, Some(0), "{line}: {value}");
    }

    fn deny(&self) -> Option<Denied> {
        let denied = Denied::new(&self.path("home"));
        if denied.is_none() {
            eprintln!("skipped: this account may write everywhere");
        }
        denied
    }
}

fn code(value: &Value) -> &str {
    value["code"]
        .as_str()
        .or_else(|| value["status"].as_str())
        .unwrap_or("")
}

fn files(folder: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in std::fs::read_dir(folder).expect("folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.insert(path.clone(), std::fs::read(&path).unwrap_or_default());
        }
    }
}

#[test]
fn every_read_command_answers_the_same_without_write_access() {
    let computer = Computer::new();
    let ordinary: Vec<_> = READS.iter().map(|(line, _)| computer.run(line)).collect();
    let mut before = BTreeMap::new();
    files(&computer.path("home"), &mut before);
    let Some(denied) = computer.deny() else {
        return;
    };
    let mut wrong = Vec::new();
    for ((line, expected), (exit, value)) in READS.iter().zip(&ordinary) {
        if !expected.is_empty() && code(value) != *expected {
            wrong.push(format!("{line}: ordinary result {exit:?} {value}"));
        }
        let (refused_exit, refused) = computer.run(line);
        if (refused_exit, code(&refused)) != (*exit, code(value)) {
            wrong.push(format!(
                "{line}: {exit:?} {} became {refused_exit:?} {refused}",
                code(value)
            ));
        }
    }
    drop(denied);
    let mut after = BTreeMap::new();
    files(&computer.path("home"), &mut after);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(before == after, "a read changed the user root");
}

/// OV170-414: `READS` runs `update --check` with the check turned off, so it never reaches the
/// record. Here the check is on, with no record, with an old one, and with one that a killed
/// check left in its claim folder. That last one also stopped the check in a writable folder. The registry answer comes from the debug-only fixture.
#[cfg(debug_assertions)]
#[test]
fn an_update_check_answers_whatever_record_it_cannot_replace() {
    const RUNTIME: &str = "home/.hive/runtime";
    const CLAIM: &str =
        ".hive-user-claim-1d8e6b033aadfe005e5f691c616484d35e9b7cd3d1d72232ce362892bedd82c8";
    let work = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/work");
    std::fs::create_dir_all(&work).expect("work folder");
    let folder = tempfile::Builder::new()
        .prefix("update-check-")
        .tempdir_in(work.canonicalize().expect("work folder"))
        .expect("fixture");
    let path = |name: &str| folder.path().join(name);
    let program = path(if cfg!(windows) { "hive.exe" } else { "hive" });
    let built = support::hive().get_program().to_owned();
    std::fs::copy(built, &program).expect("program");
    std::fs::write(path("fixture-only"), "0.14.0-direct-fixture").expect("marker");
    std::fs::write(
        path("registry.json"),
        r#"{"dist-tags":{"latest":"99.0.0","test":"99.0.0-test.1"},"versions":{}}"#,
    )
    .expect("registry");
    std::fs::create_dir_all(path("home/.hive/config")).expect("config");
    std::fs::write(
        path("home/.hive/config/user-setup.yml"),
        SETUP.replace(
            "update_check:\n  enabled: false",
            "update_check:\n  enabled: true",
        ),
    )
    .expect("setup");
    let record = format!(
        r#"{{"installed_version":"{}","last_success_unix":1,"latest_version":"0.1.0","schema_version":2}}"#,
        env!("CARGO_PKG_VERSION")
    );
    let left = format!("{CLAIM}/claimed.bin");
    for (state, writable) in [
        ("", false),
        ("update-check.json", false),
        (&left[..], false),
        (&left[..], true),
    ] {
        let runtime = path(RUNTIME);
        let _ = std::fs::remove_dir_all(&runtime);
        std::fs::create_dir_all(&runtime).expect("runtime");
        if !state.is_empty() {
            let file = runtime.join(state);
            std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
            std::fs::write(file, &record).expect("record");
        }
        let mut before = BTreeMap::new();
        files(&path("home"), &mut before);
        let denied = if writable {
            None
        } else if let Some(denied) = Denied::new(&path("home")) {
            Some(denied)
        } else {
            eprintln!("skipped: this account may write everywhere");
            continue;
        };
        // Same disposable environment as `support::hive`, but the fixture's own program.
        let mut command = std::process::Command::new(&program);
        for (name, value) in support::hive().get_envs() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let output = command
            .env("HOME", path("home"))
            .env("USERPROFILE", path("home"))
            .env("HIVE_TEST_UPDATE_FIXTURE", folder.path())
            .current_dir(folder.path())
            .args(["update", "--check", "--output", "json", "--user-root"])
            .arg(path("home"))
            .output()
            .expect("run Hive");
        drop(denied);
        let value: Value = serde_json::from_slice(&output.stdout).expect("JSON");
        assert_eq!(output.status.code(), Some(0), "{state}: {value}");
        assert_eq!(code(&value), "hive.update-available", "{state}: {value}");
        assert_eq!(
            value["not_refreshed"]["items"],
            serde_json::json!(["update-check-record"]),
            "{state}: {value}"
        );
        assert_eq!(
            value["not_refreshed"]["interrupted_update"],
            if state == left {
                Value::from(format!(".hive/runtime/{left}"))
            } else {
                Value::Null
            },
            "{state}: {value}"
        );
        let mut after = BTreeMap::new();
        files(&path("home"), &mut after);
        assert!(before == after, "{state}: the check changed the user root");
    }
}

#[test]
fn a_damaged_index_is_answered_from_markdown_and_named() {
    let computer = Computer::new();
    let index = computer.path("home/.hive/index/hive.sqlite3");
    std::fs::write(&index, b"damaged").expect("damage");
    let Some(denied) = computer.deny() else {
        return;
    };
    let (exit, found) =
        computer.run("knowledge retrieve --target {p} --query pnpm --user-root {u}");
    let (_, listed) = computer.run("knowledge subjects list --user-root {u}");
    let (_, projects) = computer.run("project list --user-root {u}");
    drop(denied);
    assert_eq!(exit, Some(0), "{found}");
    assert_eq!(found["data"]["hits"][0]["title"], "build-tool", "{found}");
    assert_eq!(
        found["not_refreshed"]["items"],
        serde_json::json!(["knowledge-index", "knowledge-usage-counts"]),
        "{found}"
    );
    assert_eq!(
        listed["data"]["subjects"][0]["subject"], "build/tool",
        "{listed}"
    );
    assert_eq!(code(&projects), "hive.project-catalog-listed", "{projects}");
    assert_eq!(std::fs::read(&index).expect("index"), b"damaged");
}

#[test]
fn a_command_that_must_write_names_the_sandbox() {
    let computer = Computer::new();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(computer.path("plain"))
        .status()
        .expect("git");
    assert!(git.success());
    let Some(denied) = computer.deny() else {
        return;
    };
    let (exit, saved) = computer.run("knowledge remember --scope global --user-statement x --claim-key other --subject a/b --user-root {u}");
    let (_, threshold) = computer.run("usage threshold --user-root {u} --remaining-percent 33");
    let (_, handoff) =
        computer.run("run auto-handoff save --target {p} --task OV-1 --user-root {u}");
    drop(denied);
    assert_eq!(exit, Some(10), "{saved}");
    assert_eq!(code(&saved), "hive.user-root-not-writable", "{saved}");
    assert_eq!(code(&handoff), "hive.user-root-not-writable", "{handoff}");
    for value in [&saved, &threshold, &handoff] {
        let next = value["next_action"].as_str().unwrap_or_default();
        assert!(next.contains("sandbox"), "{value}");
        assert_ne!(value["exit_code"], 0, "{value}");
    }
}

#[cfg(unix)]
#[test]
fn an_unreadable_roster_is_never_called_unsupported() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::new();
    let roster = computer.path("home/.hive/roster.toml");
    std::fs::set_permissions(&roster, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    if std::fs::read(&roster).is_ok() {
        return;
    }
    for line in [
        "roster models --host claude --target {p} --user-root {u}",
        "roster --target {p} --user-root {u}",
    ] {
        let (exit, value) = computer.run(line);
        assert_eq!(
            (exit, code(&value)),
            (Some(2), "hive.roster-io-error"),
            "{value}"
        );
    }
}

#[test]
fn a_damaged_roster_is_never_called_unsupported() {
    let computer = Computer::new();
    std::fs::write(computer.path("home/.hive/roster.toml"), "[[[").expect("damage");
    let (exit, value) = computer.run("roster models --host claude --target {p} --user-root {u}");
    assert_eq!(
        (exit, code(&value)),
        (Some(2), "hive.roster-invalid"),
        "{value}"
    );
}
