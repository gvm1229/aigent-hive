use super::unwritable::{note_unsaved_check, UnsavedCheck};
use super::{emit_action_result, ActionResult, Evidence};
use hive_core::sha256_digest;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REGISTRY_METADATA_URL: &str = "https://registry.npmjs.org/aigent-hive";
const UPDATE_CHECK_STATE_RELATIVE: &str = ".hive/runtime/update-check.json";
const MAX_STATE_BYTES: u64 = 64 * 1024;
const MAX_METADATA_BYTES: usize = 1024 * 1024;
const SUCCESS_THROTTLE_SECONDS: i64 = 24 * 60 * 60;
const NETWORK_TIMEOUT: Duration = Duration::from_secs(10);
/// The exact npm package this program was built as, such as `0.17.0-test.18` (OV170-202).
const INSTALLED_PACKAGE: &str = env!("HIVE_PACKAGE_VERSION");
/// Version 2 names the installed package, so a record another install wrote is never reused.
const STATE_SCHEMA_VERSION: u32 = 2;

const UPDATE_CHECK_USAGE: &str = "\
Check the fixed npm registry metadata endpoint for a newer Aigent Hive version.

USAGE:
    hive update --check [--user-root <home>] [--output json]

--user-root defaults to the home folder; it is never the ~/.hive folder.
A test install compares with the npm test release, any other install with the stable release.
The check never installs or activates an update.
";

#[derive(Debug)]
struct Arguments {
    user_root: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UpdateCheckState {
    schema_version: u32,
    last_success_unix: i64,
    installed_version: String,
    latest_version: String,
}

trait MetadataClient {
    fn fetch(&self) -> Result<Vec<u8>, String>;
}

struct RegistryClient;

impl MetadataClient for RegistryClient {
    fn fetch(&self) -> Result<Vec<u8>, String> {
        fetch_https(REGISTRY_METADATA_URL, MAX_METADATA_BYTES)
    }
}

pub(crate) fn fetch_registry_metadata() -> Result<Vec<u8>, String> {
    RegistryClient.fetch()
}

pub(crate) fn fetch_https(url: &str, maximum: usize) -> Result<Vec<u8>, String> {
    #[cfg(debug_assertions)]
    if let Some(bytes) = crate::update_activation::qualification::download(url, maximum)? {
        return Ok(bytes);
    }
    if !url.starts_with("https://") {
        return Err("update download URL must use HTTPS".to_owned());
    }
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(NETWORK_TIMEOUT))
        .user_agent(concat!("aigent-hive/", env!("CARGO_PKG_VERSION")))
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| format!("update request failed: {error}"))?;
    response
        .body_mut()
        .with_config()
        .limit(maximum as u64)
        .read_to_vec()
        .map_err(|error| format!("update response could not be read: {error}"))
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments == ["--check", "--help"] {
        print!("{UPDATE_CHECK_USAGE}");
        return ExitCode::SUCCESS;
    }
    let result = parse_arguments(arguments).and_then(|arguments| {
        let now = current_unix_time()?;
        let mut result = check(&arguments, now, &RegistryClient)?;
        // The daily check also carries the due knowledge-optimization line (OV170-076 S12).
        if let (Some(instruction), Some(serde_json::Value::Object(data))) = (
            crate::knowledge::optimization_reminder(&arguments.user_root),
            result.data.as_mut(),
        ) {
            data.insert(
                "knowledge_optimization".to_owned(),
                serde_json::json!({"due": true, "instruction": instruction}),
            );
        }
        Ok(result)
    });
    emit_action_result(&result.unwrap_or_else(failure))
}

/// Whether the parser of `hive update --check` accepts the arguments. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    parse_arguments(arguments).map(drop)
}

fn parse_arguments(arguments: &[String]) -> Result<Arguments, String> {
    let mut check = false;
    let mut user_root = None;
    let mut output = None;
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        index += 1;
        match option {
            "--check" if !check => check = true,
            "--user-root" | "--output" => {
                let value = arguments
                    .get(index)
                    .ok_or_else(|| format!("missing value for {option}"))?;
                index += 1;
                let slot = if option == "--user-root" {
                    &mut user_root
                } else {
                    &mut output
                };
                if slot.replace(value.clone()).is_some() {
                    return Err(format!("duplicate update-check option: {option}"));
                }
            }
            _ => {
                return Err(format!(
                    "unknown or duplicate update-check option: {option}"
                ))
            }
        }
    }
    if !check || output.as_deref().is_some_and(|value| value != "json") {
        return Err("update check requires --check and --output json".to_owned());
    }
    let user_root = match user_root {
        Some(path) => PathBuf::from(path),
        None => super::user_install::resolve_user_root_path()?,
    };
    let absolute = if user_root.is_absolute() {
        user_root
    } else {
        std::env::current_dir()
            .map_err(|error| format!("cannot resolve current directory: {error}"))?
            .join(user_root)
    };
    let user_root = hive_core::normalize_platform_root(&absolute);
    super::user_install::reject_dot_hive_user_root(&user_root)?;
    Ok(Arguments { user_root })
}

#[allow(clippy::too_many_lines)]
fn check(
    arguments: &Arguments,
    now_unix: i64,
    client: &impl MetadataClient,
) -> Result<ActionResult, String> {
    check_installed(arguments, now_unix, client, INSTALLED_PACKAGE)
}

#[allow(clippy::too_many_lines)]
fn check_installed(
    arguments: &Arguments,
    now_unix: i64,
    client: &impl MetadataClient,
    installed: &str,
) -> Result<ActionResult, String> {
    let root = super::user_install::open_user_root_for_setup(&arguments.user_root)?;
    let config = super::user_setup::load_operational_config(&root)
        .map_err(|error| error.message().to_owned())?
        .ok_or_else(|| "global Hive setup is required before update checks".to_owned())?;
    if !config.update_check.enabled {
        return Ok(outcome(
            "hive.update-check-disabled",
            "daily update checking is disabled",
            None,
            None,
            false,
            None,
            Vec::new(),
            Vec::new(),
        ));
    }

    let relative = Path::new(UPDATE_CHECK_STATE_RELATIVE);
    let interrupted = interrupted_record(&root, relative);
    if let Some(place) = &interrupted {
        note_unsaved_check(UnsavedCheck::Interrupted(place.clone()));
    }
    let existing = super::user_install::read_user_setup_file(&root, relative, MAX_STATE_BYTES)?;
    let state = existing
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<UpdateCheckState>(bytes).ok())
        .filter(|state| {
            state.schema_version == STATE_SCHEMA_VERSION && state.installed_version == installed
        });
    if let Some(state) = state.as_ref().filter(|state| {
        now_unix >= state.last_success_unix
            && now_unix - state.last_success_unix < SUCCESS_THROTTLE_SECONDS
    }) {
        return Ok(
            match super::update_activation::recorded_check_target(&state.latest_version, installed)
                .ok()
            {
                Some(target) => compared(
                    "hive.update-check-throttled",
                    Some("the last successful update check is less than 24 hours old"),
                    installed,
                    &target,
                    Vec::new(),
                    Vec::new(),
                ),
                None => outcome(
                    "hive.update-check-throttled",
                    "the last successful update check is less than 24 hours old",
                    Some(installed),
                    Some(&state.latest_version),
                    false,
                    None,
                    Vec::new(),
                    Vec::new(),
                ),
            },
        );
    }

    let deferred = |error: String| {
        outcome(
            "hive.update-check-deferred",
            &format!("update check deferred until the next host session: {error}"),
            Some(installed),
            None,
            false,
            None,
            Vec::new(),
            Vec::new(),
        )
    };
    let metadata = match client.fetch() {
        Ok(metadata) => metadata,
        Err(error) => return Ok(deferred(error)),
    };
    let target = match super::update_activation::check_target(&metadata, installed) {
        Ok(target) => target,
        Err(error) => return Ok(deferred(error)),
    };
    let state = UpdateCheckState {
        schema_version: STATE_SCHEMA_VERSION,
        last_success_unix: now_unix,
        installed_version: installed.to_owned(),
        latest_version: target.exact.clone(),
    };
    let mut desired = serde_json_canonicalizer::to_vec(&state)
        .map_err(|error| format!("cannot serialize update-check state: {error}"))?;
    desired.push(b'\n');
    // The answer is known; only the record that spaces the checks may be missing (OV170-396,
    // OV170-414). What a cut-off update left is never touched here.
    let saved = interrupted.is_none()
        && match super::user_install::replace_user_setup_file(
            &root,
            relative,
            existing.as_deref(),
            Some(&desired),
        ) {
            Ok(()) => true,
            Err(error) => {
                if super::unwritable::refusal(&arguments.user_root).is_some() {
                    hive_core::write_access::note_skipped(super::unwritable::CHECK_RECORD);
                } else {
                    note_unsaved_check(UnsavedCheck::Failed(error));
                }
                false
            }
        };
    if !saved {
        let code = if target.newer {
            "hive.update-available"
        } else {
            "hive.update-check-current"
        };
        return Ok(compared(
            code,
            None,
            installed,
            &target,
            Vec::new(),
            Vec::new(),
        ));
    }
    Ok(compared(
        if target.newer {
            "hive.update-available"
        } else {
            "hive.update-check-current"
        },
        None,
        installed,
        &target,
        vec![UPDATE_CHECK_STATE_RELATIVE.to_owned()],
        vec![Evidence {
            kind: "report",
            locator: UPDATE_CHECK_STATE_RELATIVE.to_owned(),
            digest: sha256_digest(&desired),
        }],
    ))
}

/// What a cut-off replacement of the record left. Another check that is saving its record right
/// now holds the same folder for a moment, so only one that stays counts.
fn interrupted_record(root: &cap_std::fs::Dir, relative: &Path) -> Option<String> {
    super::user_install::interrupted_replacement(root, relative)?;
    std::thread::sleep(Duration::from_millis(200));
    super::user_install::interrupted_replacement(root, relative)
}

/// The command that installs `target`: test releases need the explicit test channel.
fn update_command(target: &super::update_activation::CheckTarget) -> &'static str {
    if target.test_channel {
        "hive update --channel test"
    } else {
        "hive update"
    }
}

/// The same update for an AI agent, after the user said yes: it never waits for an answer
/// (OV170-304). `--confirm` alone still asks setup questions in a terminal, also an agent's own.
fn agent_update_command(command: &str) -> String {
    format!("{command} --non-interactive --confirm")
}

/// The installed package compared with the registry target, said plainly (OV170-202).
fn compared(
    code: &'static str,
    prefix: Option<&str>,
    installed: &str,
    target: &super::update_activation::CheckTarget,
    changed_paths: Vec<String>,
    evidence: Vec<Evidence>,
) -> ActionResult {
    let release = if target.test_channel {
        "test release"
    } else {
        "stable release"
    };
    let comparison = if target.newer {
        format!(
            "installed Aigent Hive {installed} is older than the published {release} {}; run `{}` to update. No update was installed",
            target.exact,
            update_command(target)
        )
    } else {
        format!(
            "installed Aigent Hive {installed} is current (published {release} {}). No update was installed",
            target.exact
        )
    };
    let message = prefix.map_or(comparison.clone(), |prefix| {
        format!("{prefix}; {comparison}")
    });
    outcome(
        code,
        &message,
        Some(installed),
        Some(&target.exact),
        target.newer,
        Some(update_command(target)),
        changed_paths,
        evidence,
    )
}

/// JSON output is read by an agent, so it gets the command that cannot hang.
fn next_action(command: &str, machine: bool) -> String {
    if machine {
        format!(
            "after the user approves this update, run `{}`; in their own terminal the user runs `{command}`",
            agent_update_command(command)
        )
    } else {
        format!("run {command}")
    }
}

#[allow(clippy::too_many_arguments)]
fn outcome(
    code: &'static str,
    message: &str,
    current: Option<&str>,
    latest: Option<&str>,
    update_available: bool,
    command: Option<&str>,
    changed_paths: Vec<String>,
    evidence: Vec<Evidence>,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckHiveUpdate",
        status: "success",
        exit_code: 0,
        code,
        message: message.to_owned(),
        changed_paths,
        evidence,
        next_action: update_available.then(|| {
            next_action(
                command.unwrap_or("hive update"),
                crate::human_output::machine(),
            )
        }),
        data: Some(json!({
            "current_version": current,
            "latest_version": latest,
            "update_available": update_available,
            "update_command": command,
            "agent_update_command": command.map(agent_update_command),
            "installed": false
        })),
    }
}

fn failure(message: String) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckHiveUpdate",
        status: "error",
        exit_code: 2,
        code: "hive.update-check-invalid-input",
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: None,
    }
}

fn current_unix_time() -> Result<i64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "system clock precedes Unix epoch".to_owned())?
        .as_secs()
        .try_into()
        .map_err(|_| "system clock is out of range".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    struct FakeClient(Result<Vec<u8>, String>);

    impl MetadataClient for FakeClient {
        fn fetch(&self) -> Result<Vec<u8>, String> {
            self.0.clone()
        }
    }

    fn user_root(enabled: bool) -> tempfile::TempDir {
        let temporary = tempdir().expect("temporary user root");
        let config = temporary.path().join(".hive/config/user-setup.yml");
        fs::create_dir_all(config.parent().expect("config parent")).expect("config directory");
        fs::write(
            config,
            format!(
                "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: en\nprofile:\n  id: non-developer\npersona:\n  id: strict\nselected_hosts:\n  - codex\nskills:\n  mode: individual\n  selected:\n    - setup-hive\nupdate_check:\n  enabled: {enabled}\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n"
            ),
        )
        .expect("user config");
        temporary
    }

    #[test]
    fn relative_user_root_is_resolved_from_current_directory() {
        let arguments = parse_arguments(&[
            "--check".into(),
            "--user-root".into(),
            ".".into(),
            "--output".into(),
            "json".into(),
        ])
        .expect("relative user root");
        assert_eq!(
            arguments.user_root,
            hive_core::normalize_platform_root(&std::env::current_dir().unwrap())
        );
    }

    fn tags(latest: &str, test: Option<&str>) -> FakeClient {
        let test = test.map_or_else(String::new, |test| format!(r#","test":"{test}""#));
        FakeClient(Ok(format!(
            r#"{{"dist-tags":{{"latest":"{latest}"{test}}},"versions":{{}}}}"#
        )
        .into_bytes()))
    }

    fn arguments(temporary: &tempfile::TempDir) -> Arguments {
        Arguments {
            user_root: temporary.path().to_path_buf(),
        }
    }

    #[test]
    fn offline_checks_do_not_record_success_and_retry_next_session() {
        let temporary = user_root(true);
        let arguments = arguments(&temporary);
        let first = check_installed(
            &arguments,
            100,
            &FakeClient(Err("offline".to_owned())),
            "0.16.0",
        )
        .expect("deferred check");
        let second = check_installed(&arguments, 101, &tags("0.16.1", None), "0.16.0")
            .expect("retried check");

        assert_eq!(first.code, "hive.update-check-deferred");
        assert_eq!(first.changed_paths.len(), 0);
        assert_eq!(second.code, "hive.update-available");
        assert_eq!(second.changed_paths, [UPDATE_CHECK_STATE_RELATIVE]);
        assert_eq!(second.next_action.as_deref(), Some("after the user approves this update, run `hive update --non-interactive --confirm`; in their own terminal the user runs `hive update`"));
    }

    /// OV170-396: the answer does not depend on writing down when it was asked.
    #[test]
    fn a_check_that_cannot_be_recorded_still_answers_and_says_so() {
        let temporary = user_root(true);
        let Some(denied) = crate::deny::Denied::new(temporary.path()) else {
            return;
        };
        let result = check(&arguments(&temporary), 1_000, &tags("99.0.0", None));
        drop(denied);
        let result = result.expect("answer");
        assert_eq!(result.code, "hive.update-available");
        assert!(result.changed_paths.is_empty() && result.evidence.is_empty());
        assert_eq!(
            hive_core::write_access::take_skipped(),
            ["update-check-record"]
        );
        assert!(!temporary.path().join(UPDATE_CHECK_STATE_RELATIVE).exists());
    }

    /// OV170-414: a check stays a check, also when an earlier write was cut off. The commands that
    /// write refuse that place as before, and their repair still ends the files it owns.
    #[test]
    fn a_check_beside_a_cut_off_record_answers_and_leaves_the_repair_to_writes() {
        let temporary = user_root(true);
        let arguments = arguments(&temporary);
        let runtime = temporary.path().join(".hive/runtime");
        let relative = Path::new(UPDATE_CHECK_STATE_RELATIVE);
        let claim = runtime.join(crate::user_install::claim_name(relative));
        fs::create_dir_all(&claim).expect("claim");
        fs::write(claim.join("claimed.bin"), b"old").expect("old record");
        let record = |now| {
            format!(
                r#"{{"installed_version":"0.7.0","last_success_unix":{now},"latest_version":"0.7.0","schema_version":2}}"#
            )
        };
        for (record, code) in [
            (None, "hive.update-available"),
            (Some(record(1)), "hive.update-available"),
            (Some(record(999_999)), "hive.update-check-throttled"),
        ] {
            if let Some(record) = &record {
                fs::write(runtime.join("update-check.json"), record).expect("record");
            }
            let client = tags("0.8.0", None);
            let result = check_installed(&arguments, 1_000_000, &client, "0.7.0").expect("answer");
            assert_eq!(result.code, code);
            assert!(result.changed_paths.is_empty() && result.evidence.is_empty());
            let note = crate::unwritable::take().expect("note");
            assert!(note["interrupted_update"]
                .as_str()
                .unwrap()
                .ends_with("claimed.bin"));
            assert_eq!(fs::read(claim.join("claimed.bin")).unwrap(), b"old");
            assert_eq!(fs::read_dir(&claim).unwrap().count(), 1);
            let now = fs::read_to_string(runtime.join("update-check.json")).ok();
            assert_eq!(now, record);

            let root = crate::user_install::open_user_root_for_setup(temporary.path()).unwrap();
            let error = crate::user_install::replace_user_setup_file(
                &root,
                relative,
                now.as_deref().map(str::as_bytes),
                Some(b"new"),
            )
            .expect_err("a write still refuses");
            assert!(error.contains("requires recovery"), "{error}");
            assert_eq!(fs::read(claim.join("claimed.bin")).unwrap(), b"old");
        }
    }

    #[test]
    fn successful_checks_throttle_for_24_hours_without_network() {
        let temporary = user_root(true);
        let arguments = arguments(&temporary);
        check_installed(&arguments, 10, &tags("0.7.0", None), "0.7.0").expect("first check");
        let throttled = check_installed(
            &arguments,
            10 + SUCCESS_THROTTLE_SECONDS - 1,
            &FakeClient(Err("must not be observed".to_owned())),
            "0.7.0",
        )
        .expect("throttled check");

        assert_eq!(throttled.code, "hive.update-check-throttled");
        assert_eq!(throttled.changed_paths.len(), 0);
    }

    /// OV170-202: this PC ran 0.17.0-test.18 while npm `test` was 0.17.0-test.22, and the check
    /// compared with the stable 0.16.1 and reported "0.17.0" without the test number.
    #[test]
    fn a_test_install_compares_with_the_test_tag_and_names_the_full_versions() {
        let temporary = user_root(true);
        let result = check_installed(
            &arguments(&temporary),
            100,
            &tags("0.16.1", Some("0.17.0-test.22")),
            "0.17.0-test.18",
        )
        .expect("test-channel check");
        assert_eq!(result.code, "hive.update-available");
        let data = result.data.as_ref().expect("data");
        assert_eq!(data["current_version"], "0.17.0-test.18");
        assert_eq!(data["latest_version"], "0.17.0-test.22");
        assert_eq!(data["update_available"], true);
        assert_eq!(data["update_command"], "hive update --channel test");
        // OV170-304: the agent's command cannot stop at a question.
        assert_eq!(
            data["agent_update_command"],
            "hive update --channel test --non-interactive --confirm"
        );
        let agent = next_action("hive update --channel test", true);
        assert!(
            agent.contains("`hive update --channel test --non-interactive --confirm`"),
            "{agent}"
        );
        assert!(agent.starts_with("after the user approves"), "{agent}");
        assert_eq!(
            result.next_action.as_deref(),
            Some("after the user approves this update, run `hive update --channel test --non-interactive --confirm`; in their own terminal the user runs `hive update --channel test`")
        );
        assert!(
            result.message.contains(
                "installed Aigent Hive 0.17.0-test.18 is older than the published test release 0.17.0-test.22"
            ),
            "{}",
            result.message
        );

        // The throttled answer within 24 hours says the same, from the record alone.
        let throttled = check_installed(
            &arguments(&temporary),
            200,
            &FakeClient(Err("must not be observed".to_owned())),
            "0.17.0-test.18",
        )
        .expect("throttled check");
        assert_eq!(throttled.code, "hive.update-check-throttled");
        assert!(
            throttled
                .message
                .contains("is older than the published test release 0.17.0-test.22"),
            "{}",
            throttled.message
        );
        assert_eq!(
            throttled.data.as_ref().expect("data")["update_available"],
            true
        );
    }

    #[test]
    fn a_current_test_install_and_a_stable_install_report_current() {
        let temporary = user_root(true);
        let current = check_installed(
            &arguments(&temporary),
            100,
            &tags("0.16.1", Some("0.17.0-test.22")),
            "0.17.0-test.22",
        )
        .expect("current test install");
        assert_eq!(current.code, "hive.update-check-current");
        assert_eq!(
            current.data.as_ref().expect("data")["current_version"],
            "0.17.0-test.22"
        );
        assert!(current
            .message
            .contains("is current (published test release 0.17.0-test.22)"));

        // A stable install never moves to the test channel.
        let stable = user_root(true);
        let result = check_installed(
            &arguments(&stable),
            100,
            &tags("0.16.1", Some("0.17.0-test.22")),
            "0.16.1",
        )
        .expect("stable install");
        assert_eq!(result.code, "hive.update-check-current");
        assert_eq!(
            result.data.as_ref().expect("data")["latest_version"],
            "0.16.1"
        );
    }

    #[test]
    fn a_test_install_is_told_about_a_newer_stable_release() {
        let temporary = user_root(true);
        let result = check_installed(
            &arguments(&temporary),
            100,
            &tags("0.17.0", Some("0.17.0-test.23")),
            "0.17.0-test.23",
        )
        .expect("stable after test");
        assert_eq!(result.code, "hive.update-available");
        assert_eq!(
            result.data.as_ref().expect("data")["latest_version"],
            "0.17.0"
        );
        assert_eq!(result.next_action.as_deref(), Some("after the user approves this update, run `hive update --non-interactive --confirm`; in their own terminal the user runs `hive update`"));
    }

    #[test]
    fn a_record_from_another_install_or_the_old_format_is_never_reused() {
        let temporary = user_root(true);
        let state = temporary.path().join(UPDATE_CHECK_STATE_RELATIVE);
        fs::create_dir_all(state.parent().expect("runtime")).expect("runtime folder");
        fs::write(
            &state,
            br#"{"last_success_unix":90,"latest_version":"0.16.1","schema_version":1}"#,
        )
        .expect("old record");
        let fresh = check_installed(
            &arguments(&temporary),
            100,
            &tags("0.16.1", Some("0.17.0-test.22")),
            "0.17.0-test.18",
        )
        .expect("old format refetches");
        assert_eq!(fresh.code, "hive.update-available");

        // After the next test install the record of test.18 is not reused.
        let after_install = check_installed(
            &arguments(&temporary),
            101,
            &tags("0.16.1", Some("0.17.0-test.22")),
            "0.17.0-test.22",
        )
        .expect("new install refetches");
        assert_eq!(after_install.code, "hive.update-check-current");
    }

    #[test]
    fn the_compiled_package_version_is_reported_with_its_test_number() {
        let temporary = user_root(true);
        let result = check(
            &arguments(&temporary),
            100,
            &FakeClient(Err("offline".to_owned())),
        )
        .expect("deferred check");
        assert_eq!(
            result.data.as_ref().expect("data")["current_version"],
            INSTALLED_PACKAGE
        );
    }

    #[test]
    fn disabled_checks_never_call_the_registry_or_write_state() {
        let temporary = user_root(false);
        let result = check(
            &Arguments {
                user_root: temporary.path().to_path_buf(),
            },
            100,
            &FakeClient(Err("must not be observed".to_owned())),
        )
        .expect("disabled check");

        assert_eq!(result.code, "hive.update-check-disabled");
        assert_eq!(result.changed_paths.len(), 0);
        assert!(!temporary.path().join(UPDATE_CHECK_STATE_RELATIVE).exists());
    }

    #[test]
    fn parse_defaults_user_root_and_rejects_dot_hive_directory() {
        let parsed = parse_arguments(&[
            "--check".to_owned(),
            "--output".to_owned(),
            "json".to_owned(),
        ])
        .expect("update --check should default --user-root to home");
        assert!(parsed.user_root.is_absolute());

        let temporary = user_root(true);
        let dot_hive = temporary.path().join(".hive");
        let error = parse_arguments(&[
            "--check".to_owned(),
            "--user-root".to_owned(),
            dot_hive.to_string_lossy().into_owned(),
            "--output".to_owned(),
            "json".to_owned(),
        ])
        .expect_err(".hive directory should be rejected as --user-root");
        assert!(
            error.contains("--user-root must be the user's home directory"),
            "{error}"
        );
    }
}
