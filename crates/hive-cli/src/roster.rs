//! Read-only roster and host-reported capability inspection.
use crate::run::{parse_options, read_explicit_file, required};
use hive_core::roster::{CapabilityReport, LoadError, Roster};
use serde_json::{json, Value};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "hive roster [check --role <name> --capabilities <host-report.json>] --target <dir> --user-root <home> [--output json]\n       hive roster check --role <name> --from-host <claude|codex|antigravity> [--capabilities <host-report.json>] --target <dir> --user-root <home> [--output json]\n       hive roster models --help\n";

/// Why a roster command has no answer (OV170-396). An agent reads "unsupported" as "this Hive has
/// no such thing", so a file the system refused or a damaged one never gets that word.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Failed {
    /// The request itself cannot be answered.
    Request(String),
    /// A roster or model table file is damaged.
    Damaged(String),
    /// The system did not let Hive read or write a file.
    Io(String),
}

impl From<String> for Failed {
    fn from(message: String) -> Self {
        Self::Request(message)
    }
}

impl From<LoadError> for Failed {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Io(message) => Self::Io(message),
            LoadError::Invalid(message) => Self::Damaged(message),
        }
    }
}

impl Failed {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Request(message) | Self::Damaged(message) | Self::Io(message) => message,
        }
    }

    /// The result; `request` is the status and code for a request that cannot be answered.
    pub(crate) fn result(&self, request: (&str, &str)) -> Value {
        let (status, code, next) = match self {
            Self::Request(_) => (request.0, request.1, None),
            Self::Damaged(_) => (
                "error",
                "hive.roster-invalid",
                Some("repair or remove the named file, then run this command again; until then no model was chosen, so start nothing on a guessed or inherited one"),
            ),
            Self::Io(_) => (
                "error",
                "hive.roster-io-error",
                Some("let Hive read the named file (a sandbox or folder permissions may refuse it), then run this command again; until then no model was chosen, so start nothing on a guessed or inherited one"),
            ),
        };
        let mut value = json!({"status": status, "code": code, "message": self.message()});
        if let Some(next) = next {
            value["next_action"] = json!(next);
        }
        value
    }
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments.first().is_some_and(|s| s == "models") {
        return crate::roster_models::run(&arguments[1..]);
    }
    if arguments.iter().any(|s| s == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match execute(arguments) {
        Ok(value) => {
            if !crate::human_output::emit_if_human(&value) {
                println!("{value}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            let mut value = error.result(("unsupported", "hive.roster-unsupported"));
            value["enabled"] = json!(false);
            if !crate::human_output::emit_if_human(&value) {
                println!("{value}");
            }
            ExitCode::from(2)
        }
    }
}

/// Add load-time roster notices to a dispatch result as `data.roster_notices` (OV170-038).
///
/// A 0.16.x roster that still selects Antigravity/Gemini runs with the default provider; the
/// person must see that the selection was replaced. JSON results only gain this field.
pub(crate) fn attach_notices(data: &mut Option<Value>, notices: &[String]) {
    if notices.is_empty() {
        return;
    }
    match data {
        Some(Value::Object(fields)) => {
            fields.insert("roster_notices".to_owned(), json!(notices));
        }
        Some(Value::Null) | None => *data = Some(json!({ "roster_notices": notices })),
        Some(_) => {}
    }
}

fn execute(arguments: &[String]) -> Result<Value, Failed> {
    let check = arguments.first().is_some_and(|s| s == "check");
    let options = parse_options(
        if check { &arguments[1..] } else { arguments },
        &[
            "--target",
            "--user-root",
            "--role",
            "--capabilities",
            "--from-host",
        ],
    )
    .map_err(|e| e.message().to_owned())?;
    let target = required(&options, "--target").map_err(|e| e.message().to_owned())?;
    let user = required(&options, "--user-root").map_err(|e| e.message().to_owned())?;
    let roster = Roster::load_checked(Path::new(user), Path::new(target))?;
    if !check {
        return Ok(json!({"roster":roster,"notices":roster.notices,"enabled":false}));
    }
    let role = required(&options, "--role").map_err(|e| e.message().to_owned())?;
    let option = |name: &str| {
        options
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
    };
    if let Some(host) = option("--from-host") {
        return provider_route(
            &roster,
            role,
            host,
            option("--capabilities"),
            Path::new(user),
            Path::new(target),
        )
        .map_err(Failed::from);
    }
    let report_path = required(&options, "--capabilities").map_err(|e| e.message().to_owned())?;
    let bytes = read_explicit_file(Path::new(report_path), 1024 * 1024)
        .map_err(|e| Failed::Io(e.message().to_owned()))?;
    let report = CapabilityReport::from_json_bytes(&bytes)?;
    roster.check(role, &report)?;
    Ok(
        json!({"status":"host-reported-supported","enabled":false,"role":role,"provider":report.provider,"version":report.version,"evidence_limit":"supplied official output only; no authenticated runtime round trip"}),
    )
}

/// Decide whether a role may cross from the current host to its provider (OV170-163).
///
/// The three checks run in order and stop at the first failure: the provider is declared in
/// setup (narrowed by the project), a confirmed bridge leaves this host, and the host-reported
/// status check passes. The host report is read only after the first two pass. Any failure is
/// a same-provider fallback with one report line, never an error or a stop.
fn provider_route(
    roster: &Roster,
    role_name: &str,
    host: &str,
    capabilities: Option<&str>,
    user_root: &Path,
    target: &Path,
) -> Result<Value, String> {
    use hive_core::provider_bridge::{decide, effective_providers, Decision};
    if !matches!(host, "claude" | "codex" | "antigravity") {
        return Err(format!(
            "unknown host {host}; use claude, codex or antigravity"
        ));
    }
    let (provider, role) = roster.resolve(role_name)?;
    let provider = provider.to_owned();
    let (user, project) = declared_providers(user_root, target)?;
    let declared = effective_providers(user.as_deref(), project.as_deref());
    let check = |path: &str| -> Result<(), String> {
        let bytes =
            read_explicit_file(Path::new(path), 1024 * 1024).map_err(|e| e.message().to_owned())?;
        let report = CapabilityReport::from_json_bytes(&bytes)?;
        roster.check_resolved(&provider, &role, &report)
    };
    let common = json!({"enabled":false,"role":role_name,"host":host,"provider":provider,
        "declared_providers":declared});
    let mut value = match decide(host, &provider, &declared, || {
        capabilities.map_or_else(
            || Err("no host status report supplied (--capabilities)".to_owned()),
            check,
        )
    }) {
        Decision::SameProvider => {
            if let Some(path) = capabilities {
                check(path)?;
            }
            json!({"status":"same-provider","use_provider":host})
        }
        Decision::CrossProvider { bridge } => json!({
            "status":"cross-provider-ready","use_provider":provider,"bridge":bridge,
            "checks":{"declared":"passed","bridge":"passed","status":"passed"},
            "evidence_limit":"supplied official output only; no authenticated runtime round trip"}),
        Decision::Fallback {
            failed_check,
            reason,
        } => json!({
            "status":"same-provider-fallback","use_provider":host,"fallback":"same-provider",
            "failed_check":failed_check.as_str(),"reason":reason,
            "report":format!("fallback: same-provider ({})", failed_check.as_str())}),
    };
    if let (Value::Object(fields), Value::Object(extra)) = (&mut value, common) {
        fields.extend(extra);
    }
    Ok(value)
}

/// One declared provider list; `None` when it was never set.
type Declared = Option<Vec<String>>;

/// The user's declared providers and a project's narrowing; `None` when either is unset.
fn declared_providers(user_root: &Path, target: &Path) -> Result<(Declared, Declared), String> {
    let user = match crate::user_install::open_user_root_for_setup(user_root) {
        Ok(root) => crate::user_setup::load_operational_config(&root)
            .map_err(|error| error.message().to_owned())?
            .and_then(|config| config.available_providers),
        Err(_) => None,
    };
    let answers = target.join(".hive/setup-answers.yml");
    let project = if answers.is_file() {
        let bytes =
            read_explicit_file(&answers, 1024 * 1024).map_err(|e| e.message().to_owned())?;
        let value: serde_yaml::Value = serde_yaml::from_slice(&bytes)
            .map_err(|error| format!("project setup answers are invalid: {error}"))?;
        match value.get("available_providers") {
            None | Some(serde_yaml::Value::Null) => None,
            Some(list) => {
                let list = serde_yaml::from_value::<Vec<String>>(list.clone())
                    .map_err(|error| format!("project available_providers is invalid: {error}"))?;
                validate_project_providers(&list)?;
                Some(list)
            }
        }
    } else {
        None
    };
    Ok((user, project))
}

/// Apply the user setup's rules to the project list: known providers only, and `none` alone.
fn validate_project_providers(list: &[String]) -> Result<(), String> {
    if let Some(unknown) = list
        .iter()
        .find(|item| !matches!(item.as_str(), "claude" | "codex" | "none"))
    {
        return Err(format!(
            "project available_providers lists an unsupported provider: {unknown}"
        ));
    }
    if list.len() > 1 && list.iter().any(|item| item == "none") {
        return Err("project available_providers lists none only on its own".to_owned());
    }
    Ok(())
}

/// The user roster, relative to the user root.
const USER_ROSTER: &str = ".hive/roster.toml";

/// Rename the old `[gods]` table of the user roster to `[sub_functions]` (OV170-072) during
/// `hive update`. A verified copy goes to `~/hive-backups/` first. Returns one `data.renamed_settings` entry per
/// old name, empty when there is nothing to rename. A roster Hive cannot rename safely is left
/// as it was and reported with the reason for a rename by hand.
pub(crate) fn rename_user_roster(user_root: &Path) -> Result<Vec<Value>, String> {
    let cap = crate::user_install::open_user_root_for_setup(user_root)?;
    let Some(bytes) =
        crate::user_install::read_user_setup_file(&cap, Path::new(USER_ROSTER), 1024 * 1024)?
    else {
        return Ok(Vec::new());
    };
    let entries = |names: &[(&str, &str)], status: &str, extra: (&str, Value)| {
        names
            .iter()
            .map(|(from, to)| {
                let mut entry =
                    json!({"path": USER_ROSTER, "from": from, "to": to, "status": status});
                entry[extra.0] = extra.1.clone();
                entry
            })
            .collect::<Vec<_>>()
    };
    let Ok(text) = String::from_utf8(bytes.clone()) else {
        let names = hive_core::roster::legacy_names(&String::from_utf8_lossy(&bytes));
        return Ok(entries(
            &names,
            "refused",
            ("reason", json!(format!("{USER_ROSTER} is not UTF-8"))),
        ));
    };
    let names = hive_core::roster::legacy_names(&text);
    let renamed = match hive_core::roster::rename_legacy_table(&text) {
        Ok(None) => return Ok(Vec::new()),
        Ok(Some(renamed)) => renamed,
        Err(reason) => return Ok(entries(&names, "refused", ("reason", json!(reason)))),
    };
    let backup = crate::user_install::backup::before_roster_rename(user_root)?;
    crate::user_install::replace_user_setup_file(
        &cap,
        Path::new(USER_ROSTER),
        Some(&bytes),
        Some(renamed.as_bytes()),
    )?;
    Ok(entries(
        &names,
        "renamed",
        (
            "backup",
            json!(backup.map(|path| path.to_string_lossy().replace('\\', "/"))),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_roster_rename_backs_up_renames_and_reads_back() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".hive")).unwrap();
        assert_eq!(rename_user_roster(&root).unwrap(), Vec::<Value>::new());
        let old = "# mine\n[gods]\nhades = 'hive-independent-judge'\n";
        std::fs::write(root.join(USER_ROSTER), old).unwrap();
        let entry = rename_user_roster(&root).unwrap().remove(0);
        assert_eq!(entry["status"], "renamed");
        assert_eq!(
            std::fs::read_to_string(root.join(USER_ROSTER)).unwrap(),
            "# mine\n[sub_functions]\nhades = 'hive-independent-judge'\n"
        );
        let backup = root.join(entry["backup"].as_str().unwrap());
        assert_eq!(
            std::fs::read_to_string(backup.join("files").join(USER_ROSTER)).unwrap(),
            old
        );
        let roster = Roster::load(&root, &root).unwrap();
        assert_eq!(roster.sub_functions["hades"], "hive-independent-judge");
        assert!(!roster
            .notices
            .contains(&hive_core::roster::LEGACY_TABLE_NOTICE.to_owned()));
        // A second update has nothing to rename.
        assert_eq!(rename_user_roster(&root).unwrap(), Vec::<Value>::new());
        // A form the text rewrite cannot prove is left alone and reported.
        let unsafe_form = "[gods]\nhades = 'x'\n[workspace]\ngods = 'y'\n";
        std::fs::write(root.join(USER_ROSTER), unsafe_form).unwrap();
        let entry = rename_user_roster(&root).unwrap().remove(0);
        assert_eq!(entry["status"], "refused");
        assert_eq!(
            std::fs::read_to_string(root.join(USER_ROSTER)).unwrap(),
            unsafe_form
        );
    }

    fn route_setup(providers: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("user-setup.yml"),
            format!(
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\n{providers}skills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n"
            ),
        )
        .unwrap();
        root
    }

    fn route(root: &Path, host: &str, capabilities: Option<&Path>) -> Value {
        let path = root.to_str().unwrap().to_owned();
        let mut args = vec![
            "check".to_owned(),
            "--role".to_owned(),
            "worker".to_owned(),
            "--from-host".to_owned(),
            host.to_owned(),
            "--target".to_owned(),
            path.clone(),
            "--user-root".to_owned(),
            path,
        ];
        if let Some(file) = capabilities {
            args.extend(["--capabilities".to_owned(), file.display().to_string()]);
        }
        execute(&args).unwrap()
    }

    /// The shipped Codex worker model and effort, so the report follows the role table.
    fn codex_worker() -> (String, String) {
        let table: toml::Value = toml::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../harness/roles/defaults.toml"
        )))
        .unwrap();
        let worker = &table["providers"]["codex"]["roles"]["worker"];
        (
            worker["model"].as_str().unwrap().to_owned(),
            worker["effort"].as_str().unwrap().to_owned(),
        )
    }

    fn codex_report(root: &Path, login: &str) -> std::path::PathBuf {
        let path = root.join("capabilities.json");
        let (model, effort) = codex_worker();
        std::fs::write(
            &path,
            serde_json::to_vec(&json!({
                "provider": "codex", "version": "0.167.2",
                "version_output": "codex-cli 0.167.2",
                "help_output": "--model -o --output-last-message --sandbox --skip-git-repo-check --ephemeral -C --cd",
                "login_status_output": login,
                "models": {model: [effort]},
                "project_hook_events": ["Stop", "UserPromptSubmit"]
            }))
            .unwrap(),
        )
        .unwrap();
        path
    }

    #[test]
    fn an_undeclared_provider_falls_back_without_reading_the_host_report() {
        for providers in [
            "",
            "available_providers:\n  - none\n",
            "available_providers:\n  - claude\n",
        ] {
            let root = route_setup(providers);
            // The report path does not exist: reading it would be an error, so a fallback
            // proves the status check never ran.
            let missing = root.path().join("absent.json");
            let value = route(root.path(), "claude", Some(&missing));
            assert_eq!(value["status"], "same-provider-fallback", "{value}");
            assert_eq!(value["failed_check"], "provider-not-declared");
            assert_eq!(value["use_provider"], "claude");
            assert_eq!(
                value["report"],
                "fallback: same-provider (provider-not-declared)"
            );
        }
    }

    #[test]
    fn a_declared_provider_needs_a_confirmed_bridge_and_a_passing_status_check() {
        let root = route_setup("available_providers:\n  - codex\n");
        let ready = codex_report(root.path(), "Logged in using ChatGPT");
        let value = route(root.path(), "claude", Some(&ready));
        assert_eq!(value["status"], "cross-provider-ready", "{value}");
        assert_eq!(value["use_provider"], "codex");
        assert_eq!(value["bridge"]["status"], "confirmed");

        let failed = codex_report(root.path(), "Not logged in");
        let value = route(root.path(), "claude", Some(&failed));
        assert_eq!(value["failed_check"], "status-check-failed", "{value}");
        assert_eq!(value["use_provider"], "claude");
        let value = route(root.path(), "claude", None);
        assert_eq!(value["failed_check"], "status-check-failed", "{value}");

        // No confirmed bridge from Antigravity: the report is never read.
        let missing = root.path().join("absent.json");
        let value = route(root.path(), "antigravity", Some(&missing));
        assert_eq!(value["failed_check"], "bridge-unconfirmed", "{value}");

        // The project narrows the declaration away.
        std::fs::write(
            root.path().join(".hive/setup-answers.yml"),
            "available_providers:\n  - none\n",
        )
        .unwrap();
        let value = route(root.path(), "claude", Some(&ready));
        assert_eq!(value["failed_check"], "provider-not-declared", "{value}");

        assert_eq!(route(root.path(), "codex", None)["status"], "same-provider");
    }

    #[test]
    fn the_project_list_follows_the_user_setup_rules() {
        let root = route_setup("available_providers:\n  - codex\n");
        let ready = codex_report(root.path(), "Logged in using ChatGPT");
        let answers = root.path().join(".hive/setup-answers.yml");
        let args = |host: &str| {
            let path = root.path().to_str().unwrap().to_owned();
            [
                "check",
                "--role",
                "worker",
                "--from-host",
                host,
                "--target",
                &path,
                "--user-root",
                &path,
                "--capabilities",
            ]
            .map(str::to_owned)
            .into_iter()
            .chain([ready.display().to_string()])
            .collect::<Vec<_>>()
        };

        // An explicit null is the same as leaving the key out.
        std::fs::write(&answers, "available_providers: null\n").unwrap();
        let value = route(root.path(), "claude", Some(&ready));
        assert_eq!(value["status"], "cross-provider-ready", "{value}");

        // none mixed with a provider, or an unknown provider, is refused and never widens use.
        for bad in ["[none, codex]", "[gemini]", "[antigravity]"] {
            std::fs::write(&answers, format!("available_providers: {bad}\n")).unwrap();
            let error = execute(&args("claude")).unwrap_err();
            assert!(
                error.message().contains("available_providers"),
                "{bad}: {error:?}"
            );
        }
    }

    #[test]
    fn roster_cli_defaults_and_unknown_options() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().to_str().unwrap();
        let args = ["--target", path, "--user-root", path, "--output", "json"].map(str::to_owned);
        assert_eq!(execute(&args).unwrap()["enabled"], false);
        assert!(execute(&["--unknown".into()]).is_err());
    }
}
