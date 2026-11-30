//! `hive migration guide`: the agent-facing migration guide shipped with this release
//! (OV170-052).
//!
//! The guide is embedded at build time. A user installation also writes it into each host's
//! plugin package (`PLUGIN_GUIDE_RELATIVE`), and update results point to it when the earlier
//! installation was older than the guide's version.
use crate::ActionResult;
use hive_core::sha256_digest;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The release this guide migrates to.
pub(crate) const GUIDE_VERSION: &str = "0.17.0";
/// The guide's canonical Markdown.
pub(crate) const GUIDE: &str = include_str!("../../../harness/release/0.17.0/migration-guide.md");
/// Where a user installation keeps its copy, relative to a host's plugin package root.
pub(crate) const PLUGIN_GUIDE_RELATIVE: &str = "docs/migrations/0.17.0.md";
/// The command that prints the guide.
pub(crate) const GUIDE_COMMAND: &str = "hive migration guide";
/// The update completion `data` key that carries the pointer sentence for an older `hive update`.
/// A 0.16.x program renders the new program's completion with its own printer: it shows a fixed
/// sentence instead of `message`, drops `migration_guide`, and lists only known `data` keys.
/// `message` is one of those keys (shown as "안내"/"Information"). This program removes it again.
pub(crate) const LEGACY_PRINTER_KEY: &str = "message";
const MIGRATION_TABLE: &str = include_str!("../../../harness/release/0.17.0/migration-table.json");
const HOSTS: [&str; 3] = ["codex", "claude", "antigravity"];
const USAGE: &str = "\
Usage:
  hive migration guide [--from <version>] [--user-root <path>] [--output json]

guide prints the AI agent migration guide for this Hive release. Text output is the Markdown
itself; JSON output returns it in data.guide with its version, digest and installed copies.
--from names the Hive version you updated from and reports whether a route exists.
";

type Version = (u64, u64, u64);

/// `MAJOR.MINOR.PATCH`, ignoring a package suffix such as `-test.2`.
fn version(text: &str) -> Option<Version> {
    let core = text.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| {
        (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let parsed = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(parsed)
}

fn guide_version() -> Version {
    version(GUIDE_VERSION).expect("guide version is valid")
}

/// Whether an installation recorded as `prior` predates this guide's layout.
pub(crate) fn predates_guide(prior: &str) -> bool {
    version(prior).is_some_and(|prior| prior < guide_version())
}

/// The installed copy of the guide for a host, relative to the user root.
pub(crate) fn installed_copy(host: &str) -> PathBuf {
    Path::new(".hive/marketplaces")
        .join(host)
        .join("plugins/aigent-hive")
        .join(PLUGIN_GUIDE_RELATIVE)
}

fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The pointer that update results carry when the earlier installation predates the guide.
/// `None` when no pointer is needed.
pub(crate) fn pointer(prior: Option<&str>, host: Option<&str>) -> Option<Value> {
    let prior = prior.filter(|prior| predates_guide(prior))?;
    Some(json!({
        "version": GUIDE_VERSION,
        "from_version": prior,
        "command": format!("{GUIDE_COMMAND} --from {prior}"),
        "path": host.map(|host| format!("~/{}", portable(&installed_copy(host)))),
        "digest": sha256_digest(GUIDE.as_bytes()),
        "instruction": "Before other Hive work, read the migration guide and follow it. Stop and ask the user at every approval point.",
    }))
}

/// The pointer that project results carry when they moved settings or need review; `section`
/// names the part of the guide that explains the result.
pub(crate) fn project_pointer(section: &str) -> Value {
    json!({
        "version": GUIDE_VERSION,
        "command": GUIDE_COMMAND,
        "section": section,
        "digest": sha256_digest(GUIDE.as_bytes()),
    })
}

/// The sentence update results append to their message or guidance.
pub(crate) fn pointer_sentence(pointer: &Value) -> String {
    format!(
        "Next: run `{}` and follow the {GUIDE_VERSION} migration guide; stop and ask the user at every approval point.",
        pointer["command"].as_str().unwrap_or(GUIDE_COMMAND)
    )
}

struct Arguments {
    from: Option<String>,
    user_root: Option<PathBuf>,
}

fn parse(arguments: &[String]) -> Result<Arguments, String> {
    let mut rest = arguments.iter().map(String::as_str);
    match rest.next() {
        Some("guide") => {}
        Some(other) => return Err(format!("unknown migration action: {other}; use guide")),
        None => return Err("migration requires the guide action".to_owned()),
    }
    let mut parsed = Arguments {
        from: None,
        user_root: None,
    };
    while let Some(argument) = rest.next() {
        match argument {
            "--from" => {
                let value = rest.next().ok_or("--from requires a version")?;
                if version(value).is_none() {
                    return Err(format!(
                        "--from must be a version such as 0.16.1, not {value}"
                    ));
                }
                parsed.from = Some(value.to_owned());
            }
            "--user-root" => {
                parsed.user_root = Some(PathBuf::from(
                    rest.next().ok_or("--user-root requires a directory")?,
                ));
            }
            "--output" => {
                rest.next();
            }
            other => return Err(format!("unknown migration guide option: {other}")),
        }
    }
    Ok(parsed)
}

/// The project route of the release migration table that accepts `from`.
fn route(from: &str) -> Value {
    let table: Value = serde_json::from_str(MIGRATION_TABLE).unwrap_or(Value::Null);
    let routes = table["routes"].as_array().cloned().unwrap_or_default();
    let found = version(from).and_then(|from| {
        routes.into_iter().find(|route| {
            let bound = |key: &str| route[key].as_str().and_then(version);
            bound("from_min").is_some_and(|min| min <= from)
                && bound("from_max").is_some_and(|max| from <= max)
        })
    });
    found.map_or_else(
        || json!({"supported": false}),
        |route| {
            json!({"supported": true, "route_id": route["route_id"],
                "from_min": route["from_min"], "from_max": route["from_max"],
                "to_version": route["to_version"]})
        },
    )
}

fn installed_copies(user_root: Option<&Path>) -> Vec<String> {
    let Some(root) = user_root else {
        return Vec::new();
    };
    HOSTS
        .iter()
        .map(|host| installed_copy(host))
        .filter(|relative| {
            std::fs::read(root.join(relative)).is_ok_and(|bytes| bytes == GUIDE.as_bytes())
        })
        .map(|relative| portable(&root.join(relative)))
        .collect()
}

fn result(code: &'static str, exit_code: u8, message: String, data: Option<Value>) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "ShowMigrationGuide",
        status: if exit_code == 0 { "success" } else { "error" },
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data,
    }
}

fn execute(arguments: &Arguments) -> ActionResult {
    let user_root = arguments
        .user_root
        .clone()
        .or_else(|| crate::user_install::resolve_user_root_path().ok());
    let copies = installed_copies(user_root.as_deref());
    let guide = json!({
        "version": GUIDE_VERSION,
        "digest": sha256_digest(GUIDE.as_bytes()),
        "bytes": GUIDE.len(),
        "source": "embedded",
        "path": copies.first(),
        "installed_copies": copies,
        "markdown": GUIDE,
    });
    let Some(from) = arguments.from.as_deref() else {
        return result(
            "hive.migration-guide-shown",
            0,
            format!("Hive {GUIDE_VERSION} migration guide for AI agents"),
            Some(json!({"guide": guide})),
        );
    };
    let route = route(from);
    if !predates_guide(from) {
        return result(
            "hive.migration-guide-not-needed",
            0,
            format!("Hive {from} already uses the {GUIDE_VERSION} layout; no migration is needed"),
            Some(json!({"guide": guide, "from_version": from, "route": route})),
        );
    }
    let message = if route["supported"] == true {
        format!(
            "Hive {from} to {GUIDE_VERSION} migration guide for AI agents; projects use route {}",
            route["route_id"].as_str().unwrap_or("")
        )
    } else {
        format!(
            "Hive {from} to {GUIDE_VERSION} migration guide for AI agents; no automatic project route starts at {from}, so stop and ask the user before moving a project"
        )
    };
    let mut shown = result(
        "hive.migration-guide-shown",
        0,
        message,
        Some(json!({"guide": guide, "from_version": from, "route": route})),
    );
    shown.next_action = Some(
        "follow the guide step by step; stop and ask the user at every approval point".to_owned(),
    );
    shown
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.iter().any(|argument| argument == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let shown = match parse(arguments) {
        Ok(parsed) => execute(&parsed),
        Err(message) => {
            let mut failed = result("hive.migration-invalid-input", 2, message, None);
            failed.next_action = Some("hive migration guide --help".to_owned());
            return crate::emit_action_result(&failed);
        }
    };
    if crate::human_output::machine() {
        return crate::emit_action_result(&shown);
    }
    // Text output is the guide itself, so an agent can read it without a JSON parser.
    if shown.code == "hive.migration-guide-not-needed" {
        println!("{}.", shown.message);
        return ExitCode::SUCCESS;
    }
    if shown
        .data
        .as_ref()
        .is_some_and(|data| data["route"]["supported"] == false)
    {
        println!("Note: {}.\n", shown.message);
    }
    print!("{GUIDE}");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn guide_is_embedded_and_names_the_hard_rules_and_commands() {
        assert!(GUIDE.starts_with("# Aigent Hive 0.17.0 migration guide for AI agents\n"));
        for needle in [
            "Never hand-edit `.hive/project.lock`",
            "Never delete `.hive/project.toml`",
            "`--approve-protected <digest>`",
            "hive project sync --target . --check",
            "`.hive/backups/project-store/`",
            "`~/hive-backups/",
            "hive migration guide",
            PLUGIN_GUIDE_RELATIVE,
        ] {
            assert!(GUIDE.contains(needle), "guide lacks {needle}");
        }
        assert_eq!(env!("CARGO_PKG_VERSION"), GUIDE_VERSION);
    }

    #[test]
    fn json_returns_the_guide_with_version_digest_and_markdown() {
        let root = crate::test_tempdir();
        let mut arguments = strings(&["guide", "--user-root"]);
        arguments.push(root.path().display().to_string());
        let shown = execute(&parse(&arguments).unwrap());
        assert_eq!(shown.code, "hive.migration-guide-shown");
        assert_eq!(shown.action, "ShowMigrationGuide");
        let data = shown.data.expect("data");
        assert_eq!(data["guide"]["version"], GUIDE_VERSION);
        assert_eq!(data["guide"]["markdown"], GUIDE);
        assert_eq!(data["guide"]["digest"], sha256_digest(GUIDE.as_bytes()));
        assert_eq!(data["guide"]["path"], Value::Null);
        assert_eq!(data["guide"]["installed_copies"], json!([]));

        let copy = root.path().join(installed_copy("claude"));
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, GUIDE).unwrap();
        let other = root.path().join(installed_copy("codex"));
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, "changed").unwrap();
        let shown = execute(&Arguments {
            from: None,
            user_root: Some(root.path().to_path_buf()),
        });
        let data = shown.data.expect("data");
        let expected = portable(&copy);
        assert_eq!(data["guide"]["path"], json!(expected));
        assert_eq!(data["guide"]["installed_copies"], json!([expected]));
    }

    #[test]
    fn from_reports_the_route_and_when_no_migration_is_needed() {
        let root = crate::test_tempdir();
        let run = |from: &str| {
            execute(&Arguments {
                from: Some(from.to_owned()),
                user_root: Some(root.path().to_path_buf()),
            })
        };
        let shown = run("0.16.1");
        assert_eq!(shown.code, "hive.migration-guide-shown");
        let data = shown.data.as_ref().unwrap();
        assert_eq!(data["route"]["supported"], true);
        assert_eq!(data["route"]["route_id"], "same-major-0-to-0-v1");
        assert!(shown.next_action.is_some());
        assert_eq!(run("0.9.1").data.unwrap()["route"]["supported"], true);
        let old = run("0.8.0");
        assert_eq!(old.data.as_ref().unwrap()["route"]["supported"], false);
        assert!(old.message.contains("no automatic project route"));
        for current in ["0.17.0", "0.17.0-test.2", "0.17.3", "0.18.0"] {
            assert_eq!(
                run(current).code,
                "hive.migration-guide-not-needed",
                "{current}"
            );
        }
    }

    #[test]
    fn parser_refuses_unknown_actions_options_and_versions() {
        assert!(parse(&strings(&["guide"])).is_ok());
        assert!(parse(&strings(&["guide", "--output", "json"])).is_ok());
        assert!(parse(&[]).is_err());
        assert!(parse(&strings(&["show"])).is_err());
        assert!(parse(&strings(&["guide", "--to", "0.17.0"])).is_err());
        assert!(parse(&strings(&["guide", "--from"])).is_err());
        for bad in ["0.16", "latest", "0.16.x", "1.2.3.4", "v0.16.1"] {
            assert!(parse(&strings(&["guide", "--from", bad])).is_err(), "{bad}");
        }
    }

    #[test]
    fn pointer_appears_only_for_installations_older_than_the_guide() {
        let pointer = pointer(Some("0.16.1"), Some("claude")).expect("pointer");
        assert_eq!(pointer["command"], "hive migration guide --from 0.16.1");
        assert_eq!(
            pointer["path"],
            "~/.hive/marketplaces/claude/plugins/aigent-hive/docs/migrations/0.17.0.md"
        );
        assert!(pointer_sentence(&pointer).contains("hive migration guide --from 0.16.1"));
        assert!(super::pointer(Some("0.9.0"), None).is_some());
        for current in ["0.17.0", "0.17.1", "0.17.0-test.3"] {
            assert!(super::pointer(Some(current), None).is_none(), "{current}");
        }
        assert!(super::pointer(None, None).is_none());
        assert!(super::pointer(Some("unknown"), None).is_none());
    }
}
