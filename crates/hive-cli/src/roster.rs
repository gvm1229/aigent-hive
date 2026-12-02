//! Read-only roster and host-reported capability inspection.
use crate::run::{parse_options, read_explicit_file, required};
use hive_core::roster::{CapabilityReport, Roster};
use serde_json::{json, Value};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "hive roster [check --role <name> --capabilities <host-report.json>] --target <dir> --user-root <home> [--output json]\n";

pub(crate) fn run(arguments: &[String]) -> ExitCode {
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
            let value = json!({"status":"unsupported","code":"hive.roster-unsupported","message":error,"enabled":false});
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

fn execute(arguments: &[String]) -> Result<Value, String> {
    let check = arguments.first().is_some_and(|s| s == "check");
    let options = parse_options(
        if check { &arguments[1..] } else { arguments },
        &["--target", "--user-root", "--role", "--capabilities"],
    )
    .map_err(|e| e.message().to_owned())?;
    let target = required(&options, "--target").map_err(|e| e.message().to_owned())?;
    let user = required(&options, "--user-root").map_err(|e| e.message().to_owned())?;
    let roster = Roster::load(Path::new(user), Path::new(target))?;
    if !check {
        return Ok(json!({"roster":roster,"notices":roster.notices,"enabled":false}));
    }
    let role = required(&options, "--role").map_err(|e| e.message().to_owned())?;
    let report_path = required(&options, "--capabilities").map_err(|e| e.message().to_owned())?;
    let bytes = read_explicit_file(Path::new(report_path), 1024 * 1024)
        .map_err(|e| e.message().to_owned())?;
    let report = CapabilityReport::from_json_bytes(&bytes)?;
    roster.check(role, &report)?;
    Ok(
        json!({"status":"host-reported-supported","enabled":false,"role":role,"provider":report.provider,"version":report.version,"evidence_limit":"supplied official output only; no authenticated runtime round trip"}),
    )
}

/// The user roster, relative to the user root.
const USER_ROSTER: &str = ".hive/roster.toml";

/// Rename the old `[gods]` table of the user roster to `[sub_functions]` during `hive update`
/// (OV170-072). A verified copy goes to `~/hive-backups/` first. Returns the entry for
/// `data.renamed_settings`, or `None` when there is nothing to rename. A roster Hive cannot
/// rename safely is left as it was and reported with the reason; the old table still reads.
pub(crate) fn rename_user_roster(user_root: &Path) -> Result<Option<Value>, String> {
    let cap = crate::user_install::open_user_root_for_setup(user_root)?;
    let Some(bytes) =
        crate::user_install::read_user_setup_file(&cap, Path::new(USER_ROSTER), 1024 * 1024)?
    else {
        return Ok(None);
    };
    let entry = |status: &str| json!({"path": USER_ROSTER, "from": "[gods]", "to": "[sub_functions]", "status": status});
    let Ok(text) = String::from_utf8(bytes.clone()) else {
        let mut refused = entry("refused");
        refused["reason"] = json!(format!("{USER_ROSTER} is not UTF-8"));
        return Ok(
            hive_core::roster::has_legacy_table(&String::from_utf8_lossy(&bytes))
                .then_some(refused),
        );
    };
    let renamed = match hive_core::roster::rename_legacy_table(&text) {
        Ok(None) => return Ok(None),
        Ok(Some(renamed)) => renamed,
        Err(reason) => {
            if !hive_core::roster::has_legacy_table(&text) {
                return Ok(None);
            }
            let mut refused = entry("refused");
            refused["reason"] = json!(reason);
            return Ok(Some(refused));
        }
    };
    let backup = crate::user_install::backup::before_roster_rename(user_root)?;
    crate::user_install::replace_user_setup_file(
        &cap,
        Path::new(USER_ROSTER),
        Some(&bytes),
        Some(renamed.as_bytes()),
    )?;
    let mut renamed_entry = entry("renamed");
    renamed_entry["backup"] = json!(backup.map(|path| path.to_string_lossy().replace('\\', "/")));
    Ok(Some(renamed_entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_roster_rename_backs_up_renames_and_reads_back() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".hive")).unwrap();
        assert_eq!(rename_user_roster(&root).unwrap(), None);
        let old = "# mine\n[gods]\nhades = 'hive-independent-judge'\n";
        std::fs::write(root.join(USER_ROSTER), old).unwrap();
        let entry = rename_user_roster(&root).unwrap().unwrap();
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
        assert_eq!(rename_user_roster(&root).unwrap(), None);
        // A form the text rewrite cannot prove is left alone and reported.
        let unsafe_form = "[gods]\nhades = 'x'\n[workspace]\ngods = 'y'\n";
        std::fs::write(root.join(USER_ROSTER), unsafe_form).unwrap();
        let entry = rename_user_roster(&root).unwrap().unwrap();
        assert_eq!(entry["status"], "refused");
        assert_eq!(
            std::fs::read_to_string(root.join(USER_ROSTER)).unwrap(),
            unsafe_form
        );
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
