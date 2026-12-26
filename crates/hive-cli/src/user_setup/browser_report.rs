//! Tools-section report of the preview-browser choice (OV170-022).
//!
//! Shows which browser the guidance names, where that answer came from, the program location
//! of the default browser, and, for Codex, that only guidance and a reminder apply: Codex has no
//! per-tool switch that blocks just new tabs, and Hive does not change Codex settings. The
//! program path stays in this result and is never written into host instructions.
use crate::user_setup::{BrowserPreferences, BrowserTarget};
use crate::ActionResult;
use serde_json::{json, Value};
use std::path::Path;

const CODEX_LIMIT: &str = "Codex follows the browser choice through the guidance and a session-start reminder only: it has no per-tool switch that blocks just new tabs, and Hive does not change Codex settings";

/// Add the `browser` report to a successful tools-section result.
pub(crate) fn report(root: &Path, result: &mut ActionResult) {
    let Ok(dir) = crate::user_install::open_user_root_for_setup(root) else {
        return;
    };
    let Ok(Some(config)) = crate::user_setup::load_operational_config(&dir) else {
        return;
    };
    let codex = dir.is_dir(".codex");
    let report = build(&config.browser, crate::browser::detect_default, codex);
    if let Some(data) = result.data.get_or_insert_with(|| json!({})).as_object_mut() {
        data.insert("browser".to_owned(), report);
    }
}

fn build(
    browser: &BrowserPreferences,
    detect: impl FnOnce() -> Option<String>,
    codex: bool,
) -> Value {
    let mut report = match browser.target {
        BrowserTarget::InApp => json!({"target": "in-app"}),
        BrowserTarget::DefaultBrowser => {
            let (raw, source) = match browser.detected_default.clone() {
                Some(raw) => (Some(raw), "setup"),
                None => match detect() {
                    Some(raw) => (Some(raw), "os"),
                    None => (None, "none"),
                },
            };
            let preview = crate::browser::preview_browser(raw.as_deref());
            // The program is the default browser's own only when previews use that browser.
            let executable = raw
                .as_deref()
                .filter(|raw| crate::browser::recognize(raw) == Some(preview))
                .and_then(crate::browser::locate_executable);
            json!({
                "target": "default-browser",
                "preview_browser": preview.name,
                "detected_default": raw,
                "detected_from": source,
                "executable": executable,
            })
        }
    };
    report["reuse_active_tab"] = json!(browser.reuse_active_tab);
    if codex {
        report["codex"] = json!({"enforced": false, "limit": CODEX_LIMIT});
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(target: BrowserTarget, detected: Option<&str>) -> BrowserPreferences {
        BrowserPreferences {
            target,
            reuse_active_tab: true,
            detected_default: detected.map(str::to_owned),
        }
    }

    #[test]
    fn browser_report_names_source_and_codex_limit() {
        let recorded = build(
            &prefs(BrowserTarget::DefaultBrowser, Some("WhaleHTM")),
            || panic!("a recorded answer skips the OS query"),
            true,
        );
        assert_eq!(recorded["preview_browser"], "Whale");
        assert_eq!(recorded["detected_from"], "setup");
        assert_eq!(recorded["executable"], Value::Null, "tests never query");
        assert_eq!(recorded["codex"]["enforced"], false);
        assert_eq!(recorded["reuse_active_tab"], true);

        let os = build(
            &prefs(BrowserTarget::DefaultBrowser, None),
            || Some("FirefoxURL-308046B0AF4A39CB".to_owned()),
            false,
        );
        assert_eq!(os["preview_browser"], "Chrome");
        assert_eq!(os["detected_from"], "os");
        assert!(os.get("codex").is_none());

        let none = build(&prefs(BrowserTarget::DefaultBrowser, None), || None, false);
        assert_eq!(none["detected_from"], "none");
        assert_eq!(none["preview_browser"], "Chrome");

        let in_app = build(&prefs(BrowserTarget::InApp, None), || None, true);
        assert_eq!(in_app["target"], "in-app");
        assert!(in_app.get("preview_browser").is_none());
        assert_eq!(in_app["codex"]["enforced"], false);
    }
}
