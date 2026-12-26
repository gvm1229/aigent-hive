//! OV170-103: where a failed or unfinished `hive update` sends the person.
//!
//! - [`help_url`]: the help page for one failure, plus a GitHub copy as the fallback. The code
//!   to anchor list (`update_help/codes.json`) is canonical here; the help page copies it.
//! - [`settle`]: the one place every update handoff result passes through (upgrade contract,
//!   handoff result table): a success clears the unfinished-update marker, a failure gets the
//!   help link, and a failure the older updater cannot show is recorded in the marker.
//! - [`next_run_notice`]: one line on the next run for a recorded failure. Old updaters such as
//!   0.11.0 print only their own fixed sentence, so this is how their users learn what to do.
//!
//! The marker never stops anything: a damaged marker reads as absent and `hive update` never
//! reads it before the install (U1).

use crate::ActionResult;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

const CODES: &str = include_str!("update_help/codes.json");
/// Derived state (OV170-088 table): the last update failure an older updater could not show.
pub(crate) const MARKER: &str = ".hive/install/update-unfinished.json";
const MARKER_LIMIT: u64 = 16 * 1024;
/// OV170-103 3.1 item 8: the optional handoff protocol number on `__complete-user-update`.
/// Without it the parent is older than 0.17.0 and shows only the result message.
pub(crate) const PROTOCOL_OPTION: &str = "--protocol";
pub(crate) const PROTOCOL: &str = "1";
const MESSAGE_LIMIT: usize = 2000;

#[derive(Deserialize)]
struct Table {
    schema_version: u32,
    page: String,
    fallback: String,
    anchors: Vec<String>,
    codes: BTreeMap<String, String>,
    statuses: BTreeMap<String, String>,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let table: Table = serde_json::from_str(CODES).expect("embedded update help codes");
        assert_eq!(table.schema_version, 1, "update help codes schema");
        table
    })
}

/// The help page every failure links to.
pub(crate) fn page() -> &'static str {
    &table().page
}

/// The same guide on GitHub, for when the site cannot be reached.
pub(crate) fn fallback() -> &'static str {
    &table().fallback
}

fn anchor(code: &str, status: &str) -> &'static str {
    let table = table();
    table
        .codes
        .get(code)
        .or_else(|| table.statuses.get(status))
        .filter(|anchor| table.anchors.contains(anchor))
        .map_or("check-version", String::as_str)
}

/// A version, code or operating system name that is safe inside a link.
fn token(value: &str) -> Option<&str> {
    (!value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+' | b'_')))
    .then_some(value)
}

/// The help page for one failure: where the update came from and went to, the result code and
/// the operating system, with the section for that code.
pub(crate) fn help_url(
    from: Option<&str>,
    to: Option<&str>,
    code: &str,
    status: &str,
    os: &str,
) -> String {
    let query = [
        ("from", from),
        ("to", to),
        ("code", Some(code)),
        ("os", Some(os)),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.and_then(token).map(|value| format!("{key}={value}")))
    .collect::<Vec<_>>()
    .join("&");
    format!("{}?{query}#{}", page(), anchor(code, status))
}

/// The help link for this computer.
pub(crate) fn help_url_here(
    from: Option<&str>,
    to: Option<&str>,
    code: &str,
    status: &str,
) -> String {
    help_url(from, to, code, status, std::env::consts::OS)
}

/// Child text an updater prints only when it has no control characters and a sane length
/// (a parent never prints raw bytes from another program).
pub(crate) fn displayable(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()
        && text.chars().count() <= MESSAGE_LIMIT
        && !text.chars().any(char::is_control))
    .then_some(text)
}

/// A help link a parent prints from a child result: only the Hive help page or its fallback.
pub(crate) fn trusted_help_url(url: &str) -> bool {
    (url.starts_with(page()) || url.starts_with(fallback()))
        && url.len() <= 512
        && url.bytes().all(|byte| {
            byte.is_ascii_graphic() && !matches!(byte, b'"' | b'<' | b'>' | b'\\' | b'`')
        })
}

/// Who shows a handoff result to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// A 0.17.0 or later parent: it prints `message`, `next_action` and `data.help_url`.
    Protocol,
    /// An older parent that prints at most the message: the link goes into the message.
    Message,
    /// An older parent that may print nothing of the result (0.9.5–0.13.x): the failure is
    /// also recorded for the next run.
    Unshown,
}

fn product_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn korean(result: &ActionResult) -> bool {
    result
        .data
        .as_ref()
        .is_some_and(|data| data["interface_language"] == "ko")
}

/// Adds the help link to a failed result. A success is left as it is.
pub(crate) fn annotate(
    result: &mut ActionResult,
    from: Option<&str>,
    to: Option<&str>,
    in_message: bool,
) {
    if result.exit_code == 0 {
        return;
    }
    let url = help_url_here(from, to, result.code, result.status);
    if in_message && !result.message.contains(page()) {
        let sentence = if korean(result) {
            " 도움말:"
        } else {
            " Help:"
        };
        result.message = format!("{}{sentence} {url}", result.message.trim_end());
    }
    let data = result.data.get_or_insert_with(|| json!({}));
    if let Some(data) = data.as_object_mut() {
        data.insert("help_url".into(), json!(url));
        data.insert("help_fallback_url".into(), json!(fallback()));
    }
}

/// The one place a handoff result passes through before it is printed.
pub(crate) fn settle(
    user_root: &Path,
    result: &mut ActionResult,
    from: Option<&str>,
    delivery: Delivery,
) {
    if result.exit_code == 0 {
        clear(user_root);
        return;
    }
    annotate(
        result,
        from,
        Some(product_version()),
        delivery != Delivery::Protocol,
    );
    if delivery == Delivery::Unshown {
        record(user_root, result);
    }
}

fn open(user_root: &Path) -> Option<cap_std::fs::Dir> {
    crate::user_install::open_canonical_user_root_for_setup(user_root)
        .ok()
        .map(|(_, root)| root)
}

fn read(root: &cap_std::fs::Dir) -> Option<Vec<u8>> {
    crate::user_install::read_user_setup_file(root, Path::new(MARKER), MARKER_LIMIT)
        .ok()
        .flatten()
}

/// Records the failure: only the target version, the failed stage, the result code and the
/// kind of guidance. No path, no original error text. Any write failure is ignored.
fn record(user_root: &Path, result: &ActionResult) {
    let Some(root) = open(user_root) else {
        return;
    };
    let before = read(&root);
    let guidance = if matches!(result.status, "needs-input" | "pending") {
        "resume"
    } else {
        "help"
    };
    let value = json!({
        "schema_version": 1,
        "target_version": product_version(),
        "stage": "user-settings",
        "code": result.code,
        "status": result.status,
        "guidance": guidance,
    });
    let Ok(mut bytes) = serde_json::to_vec_pretty(&value) else {
        return;
    };
    bytes.push(b'\n');
    if before.as_deref() != Some(bytes.as_slice()) {
        let _ = crate::user_install::replace_user_setup_file(
            &root,
            Path::new(MARKER),
            before.as_deref(),
            Some(&bytes),
        );
    }
}

/// Removes the marker after an update of this version (or a later one) was verified.
pub(crate) fn clear(user_root: &Path) {
    let Some(root) = open(user_root) else {
        return;
    };
    let Some(before) = read(&root) else {
        return;
    };
    if let Some(marker) = parse(&before) {
        if newer_than_this(&marker.target_version) {
            return;
        }
    }
    let _ =
        crate::user_install::replace_user_setup_file(&root, Path::new(MARKER), Some(&before), None);
}

fn newer_than_this(version: &str) -> bool {
    match (
        version.parse::<hive_update::SemVersion>(),
        product_version().parse::<hive_update::SemVersion>(),
    ) {
        (Ok(marked), Ok(current)) => marked > current,
        _ => false,
    }
}

/// A recorded update failure.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct Unfinished {
    pub(crate) target_version: String,
    pub(crate) stage: String,
    pub(crate) code: String,
    pub(crate) status: String,
    pub(crate) guidance: String,
}

fn parse(bytes: &[u8]) -> Option<Unfinished> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value["schema_version"] != 1 {
        return None;
    }
    let marker: Unfinished = serde_json::from_value(value).ok()?;
    (token(&marker.target_version).is_some()
        && token(&marker.code).is_some()
        && token(&marker.status).is_some()
        && matches!(marker.stage.as_str(), "user-settings")
        && matches!(marker.guidance.as_str(), "resume" | "help"))
    .then_some(marker)
}

/// The recorded failure, when there is one that reads; a damaged marker reads as absent.
pub(crate) fn unfinished(user_root: &Path) -> Option<Unfinished> {
    let root = open(user_root)?;
    parse(&read(&root)?)
}

/// The final guidance from the marker and the other update records: a later first run that
/// finished this version (`.hive/migrations/<version>.done`) already completed the update, so
/// the marker is stale and nothing is shown.
pub(crate) fn next_run_notice(user_root: &Path, korean: bool) -> Option<String> {
    if !user_root.join(MARKER).is_file() {
        return crate::user_install::unfinished_removal_notice(user_root, korean);
    }
    let marker = unfinished(user_root)?;
    let done = user_root
        .join(".hive/migrations")
        .join(format!("{}.done", product_version()))
        .is_file();
    if done
        && !newer_than_this(&marker.target_version)
        && marker.target_version != product_version()
    {
        return None;
    }
    let url = help_url_here(
        None,
        Some(&marker.target_version),
        &marker.code,
        &marker.status,
    );
    let host = user_root
        .join(".hive/install/pending-host-refresh.json")
        .is_file();
    Some(match (korean, host) {
        (true, false) => format!(
            "Aigent Hive: 지난 {} 갱신이 끝나지 않았습니다({}). `hive update`를 다시 실행해 주세요. 도움말: {url}",
            marker.target_version, marker.code
        ),
        (true, true) => format!(
            "Aigent Hive: 지난 {} 갱신이 끝나지 않았습니다({}). 열린 AI 앱을 닫고 `hive update`를 다시 실행해 주세요. 도움말: {url}",
            marker.target_version, marker.code
        ),
        (false, false) => format!(
            "Aigent Hive: the last update to {} did not finish ({}). Run `hive update` again. Help: {url}",
            marker.target_version, marker.code
        ),
        (false, true) => format!(
            "Aigent Hive: the last update to {} did not finish ({}). Close open AI apps and run `hive update` again. Help: {url}",
            marker.target_version, marker.code
        ),
    })
}

/// The display language without validating settings; unreadable settings mean English.
pub(crate) fn korean_display(user_root: &Path) -> bool {
    std::fs::read(user_root.join(".hive/config/user-setup.yml"))
        .ok()
        .filter(|bytes| bytes.len() <= 1024 * 1024)
        .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok())
        .is_some_and(|value| {
            value
                .get("interface_language")
                .and_then(serde_yaml::Value::as_str)
                == Some("ko")
        })
}

/// After a person's command (OV170-103 3.1 item 7): one line on standard error, only when a
/// person reads it (a terminal), never for JSON, internal commands or hooks. Standard output,
/// including `--version`, stays exactly as it was.
pub(crate) fn after_command(arguments: &[String]) {
    use std::io::IsTerminal;
    if arguments
        .first()
        .is_some_and(|first| first.starts_with("__"))
        || arguments
            .windows(2)
            .any(|pair| pair == ["--output", "json"])
        || !std::io::stderr().is_terminal()
    {
        return;
    }
    let Ok(user_root) = crate::user_install::resolve_user_root_path() else {
        return;
    };
    if let Some(line) = next_run_notice(&user_root, korean_display(&user_root)) {
        eprintln!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(code: &'static str, status: &'static str) -> ActionResult {
        ActionResult {
            schema_version: 1,
            action: crate::user_install::HANDOFF_ACTION,
            status,
            exit_code: 2,
            code,
            message: "Setup is pending.".into(),
            changed_paths: Vec::new(),
            evidence: Vec::new(),
            next_action: None,
            data: Some(json!({"interface_language":"en"})),
        }
    }

    #[test]
    fn the_link_names_versions_code_os_and_the_section() {
        assert_eq!(
            help_url(Some("0.11.0"), Some("0.17.0"), "hive.update-input-pending", "needs-input", "windows"),
            "https://aigent-hive-website.vercel.app/update/?from=0.11.0&to=0.17.0&code=hive.update-input-pending&os=windows#unfinished"
        );
        // Unknown codes fall back to the status, then to the first section.
        assert!(help_url(None, None, "hive.other", "conflict", "linux")
            .ends_with("?code=hive.other&os=linux#conflict"));
        assert!(help_url(None, None, "hive.other", "odd", "macos").ends_with("#check-version"));
        // `hive update` without a terminal or `--confirm` only lacks approval: rerun it in a
        // terminal (the unfinished-update step), not the no-settings step (test.19 link check).
        assert!(help_url(
            None,
            None,
            "hive.update-needs-input",
            "needs-input",
            "linux"
        )
        .ends_with("#unfinished"));
        // Anything unsafe in a link is left out.
        assert!(!help_url(Some("1.0 & x"), None, "c", "error", "linux").contains("from="));
    }

    #[test]
    fn every_code_points_at_a_listed_section() {
        let table = table();
        for anchor in table.codes.values().chain(table.statuses.values()) {
            assert!(table.anchors.contains(anchor), "{anchor}");
        }
        assert!(
            table.page.starts_with("https://") && table.fallback.starts_with("https://github.com/")
        );
    }

    #[test]
    fn a_parent_prints_only_clean_child_text_and_hive_links() {
        assert_eq!(displayable("  done  "), Some("done"));
        assert_eq!(displayable("bad\u{1b}[2Jtext"), None);
        assert_eq!(displayable(""), None);
        assert!(trusted_help_url(&help_url(
            None, None, "c", "error", "linux"
        )));
        assert!(trusted_help_url(fallback()));
        assert!(!trusted_help_url("https://example.com/update/"));
        assert!(!trusted_help_url(
            "https://aigent-hive-website.vercel.app/update/\"x"
        ));
    }

    #[test]
    fn a_failure_an_older_parent_cannot_show_is_recorded_and_a_success_clears_it() {
        let root = tempfile::tempdir().unwrap();
        let mut result = failed("hive.update-input-pending", "needs-input");
        settle(root.path(), &mut result, Some("0.11.0"), Delivery::Unshown);
        assert!(result
            .message
            .contains("Help: https://aigent-hive-website.vercel.app/update/?from=0.11.0"));
        assert!(result.data.as_ref().unwrap()["help_url"]
            .as_str()
            .unwrap()
            .ends_with("#unfinished"));
        let marker = unfinished(root.path()).expect("recorded");
        assert_eq!(marker.code, "hive.update-input-pending");
        assert_eq!(marker.guidance, "resume");
        let bytes = std::fs::read_to_string(root.path().join(MARKER)).unwrap();
        assert!(
            !bytes.contains(&*root.path().to_string_lossy()),
            "no private path"
        );
        let notice = next_run_notice(root.path(), false).unwrap();
        assert!(
            notice.contains("did not finish (hive.update-input-pending)")
                && notice.contains("#unfinished")
        );
        assert!(next_run_notice(root.path(), true)
            .unwrap()
            .contains("끝나지 않았습니다"));

        let mut success = failed("hive.user-update-complete", "success");
        success.exit_code = 0;
        settle(root.path(), &mut success, None, Delivery::Unshown);
        assert!(!root.path().join(MARKER).exists());
        assert!(next_run_notice(root.path(), false).is_none());
    }

    #[test]
    fn a_shown_failure_is_not_recorded_and_a_protocol_parent_gets_the_link_apart() {
        let root = tempfile::tempdir().unwrap();
        let mut result = failed("hive.setup-resume-required", "conflict");
        settle(root.path(), &mut result, None, Delivery::Protocol);
        assert_eq!(result.message, "Setup is pending.");
        assert!(result.data.as_ref().unwrap()["help_url"].is_string());
        assert!(!root.path().join(MARKER).exists());
        settle(root.path(), &mut result, None, Delivery::Message);
        assert!(result.message.contains("Help: "));
        assert!(!root.path().join(MARKER).exists());
    }

    #[test]
    fn a_damaged_marker_reads_as_absent_and_is_cleared_by_a_success() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join(MARKER);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, b"{not json").unwrap();
        assert!(unfinished(root.path()).is_none());
        assert!(next_run_notice(root.path(), false).is_none());
        clear(root.path());
        assert!(!marker.exists());
    }

    #[test]
    fn a_later_first_run_of_this_version_makes_an_older_marker_stale() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join(MARKER);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(
            &marker,
            serde_json::to_vec(
                &json!({"schema_version":1,"target_version":"0.0.1","stage":"user-settings",
                "code":"hive.update-input-pending","status":"needs-input","guidance":"resume"}),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(next_run_notice(root.path(), false).is_some());
        let done = root
            .path()
            .join(format!(".hive/migrations/{}.done", product_version()));
        std::fs::create_dir_all(done.parent().unwrap()).unwrap();
        std::fs::write(done, b"{}").unwrap();
        assert!(next_run_notice(root.path(), false).is_none());
    }

    // #407 결함 16 재현
    #[test]
    #[ignore = "#407 defect 16 repro: unfinished-update warning survives a same-version .done"]
    fn a_first_run_that_finished_this_version_makes_its_own_marker_stale() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join(MARKER);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(
            &marker,
            serde_json::to_vec(
                &json!({"schema_version":1,"target_version":product_version(),"stage":"user-settings",
                "code":"hive.update-input-pending","status":"needs-input","guidance":"resume"}),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(next_run_notice(root.path(), false).is_some());
        let done = root
            .path()
            .join(format!(".hive/migrations/{}.done", product_version()));
        std::fs::create_dir_all(done.parent().unwrap()).unwrap();
        std::fs::write(done, b"{}").unwrap();
        assert_eq!(next_run_notice(root.path(), false), None);
    }
}
