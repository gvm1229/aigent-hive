//! Display notices without changing machine-readable stdout or authority.
use crate::run::PinnedTarget;
use crate::user_setup::{load_operational_config, InterfaceLanguage};
use hive_core::sub_functions::{command_owner, SubFunction};
use std::path::Path;
pub(crate) fn decorate(
    value: &mut serde_json::Value,
    sub_function: &SubFunction,
    user_root: &Path,
) -> Result<(), String> {
    let root = PinnedTarget::open_usage(user_root).map_err(|e| e.message().to_owned())?;
    // A display preference must not prevent an otherwise valid command.
    let config = load_operational_config(root.target_dir()).unwrap_or_default();
    let korean = config.is_some_and(|c| c.interface_language == InterfaceLanguage::Ko);
    let announcement = sub_function.announcement(korean);
    let prefix = sub_function.prefix();
    let notice = if value.get("action").is_some() {
        &mut value["data"]
    } else {
        value
    };
    notice["sub_function"] = sub_function.name.into();
    notice["display_prefix"] = prefix.clone().into();
    notice["announcement"] = announcement.clone().into();
    if !crate::display_options::quiet() {
        eprintln!("{prefix} {announcement}");
    }
    Ok(())
}

/// 0.17.0 swapped Apollon (now knowledge) and Demeter (now writing). During 0.17.x an old call
/// prints one notice on stderr and runs under the new owner. Remove this table in 0.18.0.
fn transferred_owner(sub_function: &str, command: &str) -> Option<&'static str> {
    match (sub_function, command) {
        ("demeter", "knowledge" | "source-wiki" | "index") => Some("apollon"),
        ("apollon", "prompt" | "korean") => Some("demeter"),
        _ => None,
    }
}

fn transfer_notice(command: &str, owner: &SubFunction, korean: bool) -> String {
    let name = owner.display_name();
    if korean {
        format!("0.17.0부터 {command}은 {name} 담당입니다. {name}로 실행합니다.")
    } else {
        format!("Since 0.17.0, {command} belongs to {name}. Running it with {name}.")
    }
}

/// Resolve the sub-function that runs an alias call, following the 0.17.x transition table.
fn alias_owner<'a>(
    sub_function: &'a SubFunction,
    args: &[String],
) -> (&'a SubFunction, Option<&'static SubFunction>) {
    let Some(command) = args.first() else {
        return (sub_function, None);
    };
    match transferred_owner(sub_function.name, command).and_then(hive_core::sub_functions::find) {
        Some(owner) => (owner, Some(owner)),
        None => (sub_function, None),
    }
}

pub(crate) fn run_alias(sub_function: &SubFunction, args: &[String]) -> std::process::ExitCode {
    let (sub_function, transferred) = alias_owner(sub_function, args);
    if let Some(owner) = transferred {
        let korean = crate::user_install::resolve_user_root_path()
            .ok()
            .and_then(|user| PinnedTarget::open_usage(&user).ok())
            .and_then(|root| load_operational_config(root.target_dir()).ok().flatten())
            .is_some_and(|config| config.interface_language == InterfaceLanguage::Ko);
        eprintln!(
            "{} {}",
            owner.prefix(),
            transfer_notice(&args[0], owner, korean)
        );
    }
    let expanded = match alias_arguments(sub_function, args) {
        Ok(args) => args,
        Err(error) => {
            if !crate::human_output::machine() {
                return crate::human_output::error(&error);
            }
            eprintln!("{} {error}", sub_function.prefix());
            return std::process::ExitCode::from(2);
        }
    };
    if expanded.first().is_some_and(|command| command == "summon") {
        return crate::dispatch(expanded);
    }
    let user = args
        .windows(2)
        .find(|pair| pair[0] == "--user-root")
        .map(|pair| std::path::PathBuf::from(&pair[1]))
        .map_or_else(crate::user_install::resolve_user_root_path, Ok);
    match user.and_then(|user| decorate(&mut serde_json::json!({}), sub_function, &user)) {
        Ok(()) => crate::dispatch(expanded),
        Err(error) => {
            if !crate::human_output::machine() {
                return crate::human_output::error(&error);
            }
            eprintln!("{error}");
            std::process::ExitCode::from(2)
        }
    }
}
fn alias_arguments(sub_function: &SubFunction, args: &[String]) -> Result<Vec<String>, String> {
    let action = args.first().map_or("--help", String::as_str);
    if action == "--help" {
        return Ok(vec![
            "summon".into(),
            sub_function.name.into(),
            "--help".into(),
        ]);
    }
    let mut expanded: Vec<String> = match (sub_function.name, action) {
        (_, "summon") => vec!["summon".into(), sub_function.name.into()],
        ("hades", "plan") => {
            if args[1..]
                .iter()
                .any(|a| a == "--confirm" || a == "--dry-run")
            {
                return Err("hades plan is preview-only; no mode override".into());
            }
            vec!["prune".into(), "--dry-run".into()]
        }
        ("athena" | "poseidon", "plan") => vec!["orchestration".into(), "plan".into()],
        // A command moved under `hive advanced` keeps its named-role alias.
        (_, command)
            if command_owner(command) == Some(sub_function.name)
                && crate::cli_help::MOVED_TO_ADVANCED.contains(&command) =>
        {
            vec!["advanced".into(), command.into()]
        }
        (_, command) if command_owner(command) == Some(sub_function.name) => vec![command.into()],
        _ => {
            return Err(format!(
                "unsupported {} command: {action}",
                sub_function.name
            ))
        }
    };
    expanded.extend_from_slice(&args[1..]);
    Ok(expanded)
}
#[cfg(test)]
mod alias_tests {
    use super::*;
    #[test]
    fn sub_functions_invalid_language_config_uses_english_without_blocking_aliases() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("user-setup.yml"),
            b"interface_language: [broken",
        )
        .unwrap();
        let sub_function = hive_core::sub_functions::find("hades").unwrap();
        let mut value = serde_json::json!({"data":{}});
        decorate(&mut value, sub_function, root.path()).unwrap();
        assert_eq!(value["announcement"], "Calling upon Hades — cleanup");
        assert_eq!(
            alias_arguments(sub_function, &["plan".into()]).unwrap(),
            ["prune", "--dry-run"]
        );
    }

    #[test]
    fn sub_functions_prepared_notice_keeps_the_existing_action_result_schema() {
        let root = tempfile::tempdir().unwrap();
        let mut value = serde_json::json!({"schema_version":1,"action":"OrchestrationPlan","status":"success","exit_code":0,"code":"hive.orchestration-committed","message":"prepared","changed_paths":[],"evidence":[],"next_action":null,"data":{"state":"prepared"}});
        let mut invalid = value.clone();
        invalid["sub_function"] = "hades".into();
        assert!(hive_core::validate_json_schema(
            include_str!("../../../schemas/action-result.schema.json"),
            &invalid,
            "action result"
        )
        .is_err());
        decorate(
            &mut value,
            hive_core::sub_functions::find("hades").unwrap(),
            root.path(),
        )
        .unwrap();
        hive_core::validate_json_schema(
            include_str!("../../../schemas/action-result.schema.json"),
            &value,
            "action result",
        )
        .unwrap();
        assert_eq!(value["data"]["sub_function"], "hades");
        assert!(value.get("sub_function").is_none());
    }

    #[test]
    fn sub_functions_hades_plan_is_an_exact_non_destructive_alias() {
        let sub_function = hive_core::sub_functions::find("하데스").unwrap();
        assert_eq!(
            alias_arguments(
                sub_function,
                &["plan".into(), "--output".into(), "json".into()]
            )
            .unwrap(),
            ["prune", "--dry-run", "--output", "json"]
        );
        assert!(alias_arguments(sub_function, &["plan".into(), "--confirm".into()]).is_err());
        assert!(alias_arguments(sub_function, &["usage".into()]).is_err());
    }

    #[test]
    fn sub_functions_aliases_reach_commands_moved_under_advanced() {
        let artemis = hive_core::sub_functions::find("artemis").unwrap();
        assert_eq!(
            alias_arguments(
                artemis,
                &["route".into(), "--request".into(), "r.json".into()]
            )
            .unwrap(),
            ["advanced", "route", "--request", "r.json"]
        );
        let demeter = hive_core::sub_functions::find("demeter").unwrap();
        assert_eq!(
            alias_arguments(demeter, &["prompt".into(), "validate".into()]).unwrap(),
            ["advanced", "prompt", "validate"]
        );
        assert_eq!(
            alias_arguments(demeter, &["korean".into()]).unwrap(),
            ["korean"]
        );
    }

    #[test]
    fn sub_functions_swapped_commands_run_under_the_new_owner_during_0_17() {
        let apollon = hive_core::sub_functions::find("apollon").unwrap();
        let demeter = hive_core::sub_functions::find("demeter").unwrap();
        for command in ["knowledge", "source-wiki", "index"] {
            let args = vec![command.to_owned(), "status".to_owned()];
            let (owner, transferred) = alias_owner(demeter, &args);
            assert_eq!(owner.name, "apollon");
            assert_eq!(
                transferred.map(|sub_function| sub_function.name),
                Some("apollon")
            );
            assert_eq!(alias_arguments(owner, &args).unwrap()[0], command);
        }
        for command in ["prompt", "korean"] {
            let (owner, transferred) = alias_owner(apollon, &[command.to_owned()]);
            assert_eq!(owner.name, "demeter");
            assert!(transferred.is_some());
        }
        assert!(transfer_notice("knowledge", apollon, false)
            .starts_with("Since 0.17.0, knowledge belongs to Apollon"));
        assert!(transfer_notice("prompt", demeter, true)
            .starts_with("0.17.0부터 prompt은 Demeter 담당"));
        // Commands outside the transition table keep failing.
        let (owner, transferred) = alias_owner(demeter, &["install".to_owned()]);
        assert_eq!(owner.name, "demeter");
        assert!(transferred.is_none());
        assert!(alias_arguments(owner, &["install".into()]).is_err());
        let (owner, transferred) = alias_owner(apollon, &["knowledge".to_owned()]);
        assert_eq!(owner.name, "apollon");
        assert!(transferred.is_none(), "the new owner itself gets no notice");
    }
}
