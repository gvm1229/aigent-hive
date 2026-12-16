//! Read-only roster and host-reported capability inspection.
use crate::run::{parse_options, read_explicit_file, required};
use hive_core::roster::{CapabilityReport, Roster};
use serde_json::{json, Value};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "hive roster [check --role <name> --capabilities <host-report.json>] --target <dir> --user-root <home> [--output json]\n       hive roster models --help\n";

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

/// Rename the old `[gods]` table of the user roster to `[sub_functions]` (OV170-072) and the
/// provider key from before 0.17.0 to `autonomous_loop` (OV170-161) during `hive update`. A
/// verified copy goes to `~/hive-backups/` first. Returns one `data.renamed_settings` entry per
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

        // OV170-112: the old provider key is renamed with the table, one entry each.
        let both = "[gods]\nhades = 'hive-independent-judge'\n\n[providers.codex]\n# kept\novernight = \"deny\"\n";
        std::fs::write(root.join(USER_ROSTER), both).unwrap();
        let entries = rename_user_roster(&root).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1]["from"], "overnight");
        assert_eq!(entries[1]["to"], "autonomous_loop");
        assert_eq!(
            std::fs::read_to_string(root.join(USER_ROSTER)).unwrap(),
            "[sub_functions]\nhades = 'hive-independent-judge'\n\n[providers.codex]\n# kept\nautonomous_loop = \"deny\"\n"
        );
        assert!(!Roster::load(&root, &root)
            .unwrap()
            .autonomous_loop_allowed("codex"));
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
