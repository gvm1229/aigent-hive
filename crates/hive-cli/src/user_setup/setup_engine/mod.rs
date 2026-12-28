//! CLI adapters for the shared deterministic question contract.

use super::{InterfaceLanguage, SetupError};
use crate::{ActionResult, Evidence};
use hive_core::preferences::{DecisionOrigin, PreferenceScope};
use hive_core::setup::QuestionCatalog;
use serde_json::{json, Value};

mod answer_patch;
mod file_input;
mod interactive;
mod summary;
pub(crate) use summary::{arguments as summary_arguments, compact as compact_result};
mod application;
pub(in crate::user_setup) mod cloud_question;
mod file_apply;
mod file_policy;
mod index_rebuild;
mod monitor_review;
pub(in crate::user_setup) mod monitor_start;
mod monitor_stop;
mod project;
pub(in crate::user_setup) mod vector_choice;
pub(in crate::user_setup) mod work_style_question;
pub(in crate::user_setup) use cloud_question::after_update as ask_after_update;
#[cfg(test)]
pub(in crate::user_setup) use file_input::FileOptions;
pub(in crate::user_setup) use file_input::{execute as execute_file, file_options};
pub(in crate::user_setup) use project::execute_file as execute_project_file;
pub(in crate::user_setup) use project::project_error;
pub(in crate::user_setup) use project::run as run_project;
mod discord_channels;
mod discord_decision_user;
mod discord_decision_wait;
mod host_scope;
mod host_windows;
pub(in crate::user_setup) use host_scope::validate as validate_update_hosts;
mod layout;
mod legacy;
pub(in crate::user_setup) mod messages;
mod recovery;
pub(crate) mod shared_settings;
mod terminal;
mod update;
mod update_summary;
mod worker;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) use interactive::update_with_terminal;
pub(super) use interactive::{handles, run};
#[cfg(test)]
pub(in crate::user_setup) use project::migrated_saved_answers;
#[cfg(test)]
pub(in crate::user_setup) use update::accepts_handoff as accepts_completion_handoff;
pub(in crate::user_setup) use update::first_run as first_run_update;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(in crate::user_setup) use update::legacy_noninteractive as update_without_terminal;
pub(in crate::user_setup) use update::run as run_update_completion;
pub(in crate::user_setup) use worker::command_timeout;
pub(in crate::user_setup) use worker::run as run_apply_worker;

pub(super) const QUESTIONS: &str = include_str!("../../../../../harness/setup/questions.yml");

/// A per-app question generated from a template that the current catalog still has.
pub(in crate::user_setup) fn expanded_question(id: &str) -> bool {
    host_windows::instance(id).is_some()
}

pub(super) fn catalog() -> Result<QuestionCatalog, SetupError> {
    let catalog: QuestionCatalog = serde_yaml::from_str(QUESTIONS)
        .map_err(|error| SetupError::Internal(format!("invalid setup questions: {error}")))?;
    catalog.validate().map_err(SetupError::Internal)?;
    Ok(catalog)
}

pub(in crate::user_setup) fn default_answers(language: Option<InterfaceLanguage>) -> Value {
    let mut prefs = serde_json::to_value(hive_core::preferences::UsageMonitorPolicy::default())
        .expect("typed usage policy");
    prefs["threshold_remaining_percent"] = json!(super::EXPEDITED_DEFAULT_USAGE_THRESHOLD);
    prefs["codexbar_fallback_enabled"] = json!(false);
    prefs["popup_enabled"] = json!(false);
    prefs["discord"] =
        serde_json::to_value(super::DiscordNoticePreferences::default()).expect("typed notices");
    prefs["project_overrides"] = json!({});
    let wiki_language = if language == Some(InterfaceLanguage::Ko) {
        "ko"
    } else {
        "en"
    };
    let mut answers = json!({"schema_version":crate::user_setup::USER_SETUP_VERSION,"wiki":{"enabled":true,"language":wiki_language,"backend":"markdown"},
        "profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},"selected_hosts":["codex"],
        "skills":{"mode":"all"},"update_check":{"enabled":false},"judge_invocation":"explicit","ai_coauthor":"forbid","browser":{"target":"default-browser","reuse_active_tab":true},"design":{"bundle":"recommended"},"usage_monitor":prefs,"preference_decisions":{}});
    if let Some(language) = language {
        answers["interface_language"] = json!(language);
    }
    answers
}

pub(super) fn describe_section(arguments: &[String]) -> Result<ActionResult, SetupError> {
    let mut scope = None;
    let mut section = None;
    let mut question = None;
    let mut root = None;
    let mut output = None;
    let mut describe = false;
    let mut index = 0;
    while index < arguments.len() {
        let option = arguments[index].as_str();
        if option == "--describe" && !describe {
            describe = true;
            index += 1;
            continue;
        }
        let slot = match option {
            "--scope" => &mut scope,
            "--section" => &mut section,
            "--question" => &mut question,
            "--user-root" => &mut root,
            "--output" => &mut output,
            _ => return Err(SetupError::Input("unknown describe option".to_owned())),
        };
        let value = arguments
            .get(index + 1)
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| SetupError::Input("missing describe option value".to_owned()))?;
        if slot.replace(value.clone()).is_some() {
            return Err(SetupError::Input("duplicate describe option".to_owned()));
        }
        index += 2;
    }
    if !describe || output.as_deref().is_some_and(|value| value != "json") {
        return Err(SetupError::Input(
            "section description requires --describe --output json".to_owned(),
        ));
    }
    let scope = match scope.as_deref() {
        Some("user") => PreferenceScope::User,
        Some("project") => PreferenceScope::Project,
        _ => {
            return Err(SetupError::Input(
                "choose the user or project scope".to_owned(),
            ))
        }
    };
    // Agents often pass the answer key (`interface_language`); question ids use hyphens.
    let question = question.map(|id| id.replace('_', "-"));
    let section = question_section(scope, section, question.as_deref())?;
    let user_root = root.map_or_else(super::resolve_user_root, |path| Ok(path.into()))?;
    let root_cap =
        crate::user_install::open_user_root_for_setup(&user_root).map_err(SetupError::Conflict)?;
    let config = super::load_operational_config(&root_cap)?;
    let mut current = config
        .as_ref()
        .filter(|_| scope == PreferenceScope::User)
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| SetupError::Internal(format!("cannot inspect preferences: {error}")))?;
    if question.is_some() && scope == PreferenceScope::User {
        if let Some(config) = &config {
            if let Some(migration) = super::migration::inspect(&user_root, config)? {
                current = Some(
                    serde_json::to_value(migration.candidate)
                        .map_err(|e| SetupError::Internal(e.to_string()))?,
                );
            }
        }
    }
    if scope == PreferenceScope::User && section == "vector" {
        let (_, feature) = super::load_feature_answers(&root_cap)?;
        if let Some(answer) = feature.vector_search {
            let values = current.get_or_insert_with(|| json!({}));
            values["operation"] =
                json!({"vector_search":answer == super::VectorFeatureAnswer::Yes});
            values["preference_decisions"]["/operation/vector_search"] = json!(feature.decision);
        }
    }
    let mut questions = section_data(scope, &section, current.as_ref())?;
    let korean = config
        .as_ref()
        .is_some_and(|c| c.interface_language == InterfaceLanguage::Ko);
    if let Some(id) = &question {
        questions = summary::one_question(questions, id, korean)?;
    }
    Ok(description_result(
        scope,
        &section,
        &questions,
        question.is_some(),
        korean,
    ))
}

fn description_result(
    scope: PreferenceScope,
    section: &str,
    questions: &Value,
    single_question: bool,
    korean: bool,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: if single_question {
            "DescribeHiveSetupQuestion"
        } else {
            "DescribeHiveSetupSection"
        },
        status: "success",
        exit_code: 0,
        code: if single_question {
            "hive.setup-question-described"
        } else {
            "hive.setup-section-described"
        },
        message: if korean {
            "요청한 설정 질문 목록"
        } else {
            "Requested setup questions"
        }
        .to_owned(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "setup-questions",
            locator: "harness/setup/questions.yml".to_owned(),
            digest: hive_core::sha256_digest(QUESTIONS.as_bytes()),
        }],
        next_action: None,
        data: Some(json!({"section":section,"scope":scope,"questions":questions})),
    }
}

/// Prefix shared with `messages::failure`, which turns it into a localized suggestion.
pub(super) const UNKNOWN_QUESTION_HINT: &str = "unknown setup question; did you mean: ";

/// An unknown question id, with the closest catalog ids when any are near.
pub(super) fn unknown_question(id: &str, ids: &[&str]) -> SetupError {
    let hint = crate::cli_help::suggest(id, ids).join(", ");
    SetupError::Input(if hint.is_empty() {
        "unknown setup question".into()
    } else {
        format!("{UNKNOWN_QUESTION_HINT}{hint}")
    })
}

fn question_section(
    scope: PreferenceScope,
    section: Option<String>,
    question: Option<&str>,
) -> Result<String, SetupError> {
    match (section, question) {
        (Some(section), None) => Ok(section),
        (None, Some(id)) => {
            let questions: Vec<_> = catalog()?
                .questions
                .into_iter()
                .filter(|q| q.scope == scope)
                .collect();
            let template = host_windows::instance(id).map_or(id, |(template, _)| template);
            if let Some(found) = questions.iter().find(|q| q.id == template) {
                return Ok(found.section.clone());
            }
            let ids: Vec<&str> = questions.iter().map(|q| q.id.as_str()).collect();
            Err(unknown_question(id, &ids))
        }
        _ => Err(SetupError::Input(
            "choose one question or one section".into(),
        )),
    }
}

fn section_data(
    scope: PreferenceScope,
    section: &str,
    current: Option<&Value>,
) -> Result<Value, SetupError> {
    let catalog = catalog()?;
    // Without stored hosts the per-host questions stay templates that name `{host}`.
    let expanded = current.map_or_else(
        || catalog.questions.clone(),
        |current| host_windows::expand(&catalog.questions, current),
    );
    let questions: Vec<_> = expanded
        .iter()
        .filter(|q| q.scope == scope && q.section == section)
        .collect();
    if questions.is_empty() {
        return Err(SetupError::Input(
            "unknown setup question section".to_owned(),
        ));
    }
    let values = questions
        .iter()
        .map(|question| {
            let stored = current.and_then(|current| current.pointer(&question.key));
            let source = current
                .and_then(|current| current["preference_decisions"].get(&question.key))
                .and_then(|record| record.get("origin"))
                .cloned()
                .unwrap_or_else(|| {
                    json!(if stored.is_some() {
                        DecisionOrigin::LegacyUnknown
                    } else {
                        DecisionOrigin::Default
                    })
                });
            json!({"question":question,"current":stored,"source":source,
            "applicable":current.map(|current| question.applicable(current))})
        })
        .collect::<Vec<_>>();
    Ok(json!(values))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_id_with_underscores_finds_its_section() {
        assert_eq!(
            question_section(PreferenceScope::User, None, Some("user-hosts")).unwrap(),
            question_section(
                PreferenceScope::User,
                None,
                Some(&"user_hosts".replace('_', "-"))
            )
            .unwrap()
        );
        let error = question_section(PreferenceScope::User, None, Some("user-hostz")).unwrap_err();
        assert!(
            error.message().contains("did you mean: user-hosts"),
            "{}",
            error.message()
        );
    }

    #[test]
    fn canonical_questions_are_valid_and_section_output_is_bounded() {
        let catalog = catalog().unwrap();
        assert!(catalog.questions.len() > 30);
        let usage = section_data(PreferenceScope::User, "usage", None).unwrap();
        assert!(serde_json::to_vec(&usage).unwrap().len() < 16_384);
        assert!(usage
            .as_array()
            .unwrap()
            .iter()
            .all(|q| q["question"]["section"] == "usage"));
        assert!(section_data(PreferenceScope::User, "missing", None).is_err());
    }

    #[test]
    fn description_keeps_unanswered_defaults_separate_from_stored_choices() {
        let current = json!({"usage_monitor":{"monitor_enabled":true},
            "preference_decisions":{"/usage_monitor/monitor_enabled":{"origin":"explicit"}}});
        let data = section_data(PreferenceScope::User, "usage", Some(&current)).unwrap();
        let prefs = data
            .as_array()
            .unwrap()
            .iter()
            .find(|q| q["question"]["id"] == "usage-monitor-enabled")
            .unwrap();
        assert_eq!(prefs["current"], true);
        assert_eq!(prefs["question"]["default"], false);
        assert_eq!(prefs["source"], "explicit");
    }

    #[test]
    fn described_section_obeys_the_machine_result_contract() {
        let root = tempfile::tempdir().unwrap();
        let args = vec![
            "--scope".to_owned(),
            "user".to_owned(),
            "--describe".to_owned(),
            "--section".to_owned(),
            "usage".to_owned(),
            "--output".to_owned(),
            "json".to_owned(),
            "--user-root".to_owned(),
            root.path().display().to_string(),
        ];
        let result = describe_section(&args).unwrap();
        hive_core::validate_json_schema(
            include_str!("../../../../../schemas/action-result.schema.json"),
            &serde_json::to_value(result).unwrap(),
            "section result",
        )
        .unwrap();
        assert!(!root.path().join(".hive").exists());
    }
}
