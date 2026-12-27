//! Answer transport records provenance without claiming that an assistant is the user.
use crate::user_setup::{self, Arguments, SetupBase, SetupError, SetupMode, UserSetupConfig};
use crate::ActionResult;
use hive_core::preferences::{
    DecisionOrigin, PreferenceDecision, PreferenceInput, PreferenceScope,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone)]
pub(in crate::user_setup) struct FileOptions {
    pub channel: PreferenceInput,
    pub quick: bool,
    pub index_rebuild_scope: Option<String>,
    pub monitor_confirm: Option<String>,
}

impl Default for FileOptions {
    fn default() -> Self {
        Self {
            channel: PreferenceInput::AnswersFile,
            quick: false,
            index_rebuild_scope: None,
            monitor_confirm: None,
        }
    }
}

impl FileOptions {
    fn validate_mode(&self, mode: SetupMode) -> Result<(), SetupError> {
        if self.index_rebuild_scope.is_some() && mode != SetupMode::Apply {
            return Err(SetupError::Input(
                "index rebuild approval requires --apply".into(),
            ));
        }
        if self.monitor_confirm.is_some() && mode != SetupMode::Apply {
            return Err(SetupError::Input(
                "monitor confirmation requires --apply".into(),
            ));
        }
        Ok(())
    }
}

pub(in crate::user_setup) fn file_options(
    arguments: &[String],
) -> Result<(Vec<String>, FileOptions), SetupError> {
    let mut options = FileOptions {
        quick: arguments.iter().any(|arg| arg == "--quick-answers"),
        ..FileOptions::default()
    };
    let mut filtered = Vec::new();
    let mut seen = false;
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--input-channel" {
            if seen {
                return Err(SetupError::Input("duplicate input channel".into()));
            }
            options.channel = match arguments.get(index + 1).map(String::as_str) {
                Some("answers-file") => PreferenceInput::AnswersFile,
                Some("agent") => PreferenceInput::Agent,
                _ => {
                    return Err(SetupError::Input(
                        "answer input channel must be answers-file or agent".into(),
                    ))
                }
            };
            seen = true;
            index += 2;
        } else if matches!(
            arguments[index].as_str(),
            "--index-rebuild-scope" | "--monitor-confirm"
        ) {
            let monitor = arguments[index] == "--monitor-confirm";
            let digest = arguments
                .get(index + 1)
                .filter(|value| {
                    value.len() == 71
                        && value.starts_with("sha256:")
                        && value[7..]
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
                .ok_or_else(|| {
                    SetupError::Input(if monitor {
                        "monitor confirmation requires a SHA-256 digest".into()
                    } else {
                        "index rebuild scope requires a SHA-256 digest".into()
                    })
                })?;
            let previous = if monitor {
                options.monitor_confirm.replace(digest.clone())
            } else {
                options.index_rebuild_scope.replace(digest.clone())
            };
            if previous.is_some() {
                return Err(SetupError::Input(
                    "duplicate operation scope approval".into(),
                ));
            }
            index += 2;
        } else {
            filtered.push(arguments[index].clone());
            index += 1;
        }
    }
    Ok((filtered, options))
}

pub(in crate::user_setup) fn execute(
    arguments: &Arguments,
    options: &FileOptions,
) -> Result<ActionResult, SetupError> {
    options.validate_mode(arguments.mode)?;
    let input =
        user_setup::read_bounded_regular(&arguments.answers, user_setup::MAX_ANSWERS_BYTES)?;
    let existing = crate::user_install::read_user_setup_file(
        &arguments.root_cap,
        Path::new(user_setup::USER_SETUP_RELATIVE),
        user_setup::MAX_USER_SETUP_BYTES,
    )
    .map_err(SetupError::Conflict)?;
    let current = existing
        .as_deref()
        .map(user_setup::parse_and_validate_installed_config)
        .transpose()
        .map_err(|error| {
            SetupError::Conflict(format!(
                "installed user setup is invalid: {}",
                error.message()
            ))
        })?;
    let patch = super::answer_patch::read(&input)?;
    let prepared = patch
        .as_ref()
        .map(|_| super::file_policy::prepare_baseline(&arguments.user_root, current.as_ref()))
        .transpose()?;
    let input = if let Some(supplied) = &patch {
        merge_answers_patch(
            supplied,
            prepared.as_ref().and_then(|value| value.baseline.as_ref()),
        )?
    } else {
        input
    };
    let allow_legacy = existing.as_deref() == Some(input.as_slice())
        && user_setup::has_legacy_recommended_skill_selection(&input)?;
    let mut config = if allow_legacy {
        user_setup::parse_and_validate_installed_config(&input)?
    } else {
        user_setup::parse_and_validate_config(&input)?
    };
    let mut supplied: Value = if let Some(patch) = patch {
        patch
    } else {
        serde_yaml::from_slice(&input)
            .map_err(|_| SetupError::Input("invalid answer document".into()))?
    };
    hive_core::usage_name_migration::user_setup(&mut supplied);
    user_setup::migrate_legacy_skill_names(&mut supplied)?;
    user_setup::migrate_legacy_single_profile(&mut supplied);
    let legacy_input = (config.schema_version == 1).then(|| config.clone());
    let normalized = match prepared {
        Some(prepared) => prepared,
        None => super::file_policy::normalize(
            &arguments.user_root,
            &mut config,
            &mut supplied,
            current.as_ref(),
            options.quick,
            arguments.mode,
        )?,
    };
    if arguments.mode == SetupMode::Validate {
        // Validation is not a new answer and must not invent provenance for an old file.
        config.preference_decisions = current
            .as_ref()
            .map_or_else(std::collections::BTreeMap::new, |config| {
                config.preference_decisions.clone()
            });
    } else {
        annotate(
            &mut config,
            &supplied,
            normalized.baseline.as_ref(),
            options,
            if arguments.mode == SetupMode::Apply {
                Some(user_setup::feature_now_unix()?)
            } else {
                None
            },
        )?;
    }
    if arguments.mode == SetupMode::Apply {
        let mut result = super::file_apply::apply(
            arguments,
            &config,
            existing.as_deref(),
            legacy_input.as_ref(),
            normalized.migration,
            options,
        )?;
        describe_dashboard(&config, &mut result)?;
        return Ok(result);
    }
    let bytes =
        serde_json::to_vec(&config).map_err(|error| SetupError::Internal(error.to_string()))?;
    let mut result =
        user_setup::execute_answers(arguments, &bytes, SetupBase::Expected(existing.as_deref()))?;
    complete(arguments, existing.as_deref(), &config, &mut result)?;
    Ok(result)
}

/// Name the channel a turned-on slot dashboard goes to, in the preview and the applied result.
fn describe_dashboard(
    config: &UserSetupConfig,
    result: &mut ActionResult,
) -> Result<(), SetupError> {
    let answers =
        serde_json::to_value(config).map_err(|error| SetupError::Internal(error.to_string()))?;
    let korean = config.interface_language == user_setup::InterfaceLanguage::Ko;
    if let Some(target) = super::discord_channels::dashboard_target(&answers, korean) {
        if let Some(data) = result
            .data
            .get_or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
        {
            data.insert("discord_dashboard".to_owned(), target);
        }
    }
    Ok(())
}

/// What a preview adds to its result, and what a check makes of a host it could not look at.
fn complete(
    arguments: &Arguments,
    existing: Option<&[u8]>,
    config: &UserSetupConfig,
    result: &mut ActionResult,
) -> Result<(), SetupError> {
    if arguments.mode == SetupMode::DryRun {
        describe_dashboard(config, result)?;
        super::index_rebuild::describe(arguments, config, result)?;
        super::monitor_stop::describe(arguments, config, result)?;
        super::monitor_start::describe(arguments, existing, config, result)?;
    }
    if arguments.mode == SetupMode::Validate {
        // OV170-330: a check that could not look at every selected host is not a success.
        crate::user_install::verdict::settle_setup(
            &arguments.user_root,
            &config.selected_hosts,
            result,
        );
    }
    Ok(())
}

fn merge_answers_patch(
    supplied: &Value,
    baseline: Option<&UserSetupConfig>,
) -> Result<Vec<u8>, SetupError> {
    let mut base = if let Some(current) = baseline {
        serde_json::to_value(current).map_err(|error| SetupError::Internal(error.to_string()))?
    } else {
        super::answer_patch::require_initial(supplied, &["interface_language", "selected_hosts"])?;
        let language = serde_json::from_value(supplied["interface_language"].clone())
            .map_err(|_| SetupError::Input("invalid initial interface language".into()))?;
        super::default_answers(Some(language))
    };
    super::answer_patch::merge(&mut base, supplied)?;
    serde_json::to_vec(&base).map_err(|error| SetupError::Internal(error.to_string()))
}

fn declarations(config: &UserSetupConfig) -> Result<BTreeMap<String, Value>, SetupError> {
    let mut value =
        serde_json::to_value(config).map_err(|error| SetupError::Internal(error.to_string()))?;
    let object = value.as_object_mut().expect("typed user settings");
    object.remove("schema_version");
    object.remove("preference_decisions");
    let mut declarations = BTreeMap::new();
    collect("", &value, &mut declarations);
    for question in super::host_windows::expand(&super::catalog()?.questions, &value)
        .into_iter()
        .filter(|q| q.scope == PreferenceScope::User)
    {
        if let Some(declaration) = value.pointer(&question.key) {
            let prefix = format!("{}/", question.key);
            declarations.retain(|key, _| !key.starts_with(&prefix));
            declarations.insert(question.key, declaration.clone());
        }
    }
    Ok(declarations)
}

fn collect(pointer: &str, value: &Value, output: &mut BTreeMap<String, Value>) {
    if let Some(object) = value.as_object().filter(|object| !object.is_empty()) {
        for (key, value) in object {
            collect(
                &format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1")),
                value,
                output,
            );
        }
    } else {
        output.insert(pointer.into(), value.clone());
    }
}

fn annotate(
    config: &mut UserSetupConfig,
    supplied: &Value,
    current: Option<&UserSetupConfig>,
    options: &FileOptions,
    answered_at: Option<u64>,
) -> Result<(), SetupError> {
    let defaults = super::default_answers(Some(config.interface_language));
    let values = declarations(config)?;
    let mut choices: BTreeMap<_, _> = current
        .into_iter()
        .flat_map(|c| c.preference_decisions.iter())
        .filter(|(key, decision)| {
            !values.contains_key(*key)
                && decision.matches_declaration(&Value::Null).unwrap_or(false)
        })
        .map(|(key, decision)| (key.clone(), decision.clone()))
        .collect();
    for (key, value) in values {
        let provided = supplied.pointer(&key).is_some();
        if let Some(prior) = current
            .and_then(|c| c.preference_decisions.get(&key))
            .filter(|d| d.matches_declaration(&value).unwrap_or(false))
            .filter(|d| {
                !(provided
                    && d.input_channel == PreferenceInput::Migration
                    && matches!(
                        d.origin,
                        DecisionOrigin::LegacyUnknown | DecisionOrigin::Default
                    ))
            })
        {
            choices.insert(key, prior.clone());
            continue;
        }
        let origin = if !provided {
            DecisionOrigin::Default
        } else if options.channel == PreferenceInput::Agent {
            DecisionOrigin::ExternalChange
        } else if options.quick
            && key != "/interface_language"
            && defaults.pointer(&key) == Some(&value)
        {
            DecisionOrigin::AcceptedDefault
        } else {
            DecisionOrigin::Explicit
        };
        let time = if matches!(
            origin,
            DecisionOrigin::Explicit | DecisionOrigin::AcceptedDefault
        ) {
            answered_at
        } else {
            None
        };
        let choice = PreferenceDecision::new(
            &value,
            origin,
            options.channel,
            PreferenceScope::User,
            env!("CARGO_PKG_VERSION"),
            time,
        )
        .map_err(SetupError::Input)?;
        choices.insert(key, choice);
    }
    config.preference_decisions = choices;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_setup::InterfaceLanguage;
    use serde_json::json;

    #[test]
    fn index_scope_option_requires_one_exact_digest_and_is_not_implied_by_apply() {
        let args = ["--apply".into(), "--answers".into(), "input.yml".into()];
        assert!(file_options(&args).unwrap().1.index_rebuild_scope.is_none());
        assert!(file_options(&["--index-rebuild-scope".into(), "yes".into()]).is_err());
        let digest = format!("sha256:{}", "a".repeat(64));
        let args = [
            "--apply".into(),
            "--index-rebuild-scope".into(),
            digest.clone(),
        ];
        let (filtered, options) = file_options(&args).unwrap();
        assert_eq!(filtered, ["--apply"]);
        assert_eq!(
            options.index_rebuild_scope.as_deref(),
            Some(digest.as_str())
        );
        let doubled = [args.as_slice(), &args[1..]].concat();
        assert!(file_options(&doubled).is_err());
    }

    fn input() -> Value {
        super::super::default_answers(Some(InterfaceLanguage::Ko))
    }

    #[test]
    fn monitor_confirmation_is_not_implied_by_apply_and_rejects_duplicate_or_invalid_tokens() {
        let digest = format!("sha256:{}", "a".repeat(64));
        assert!(file_options(&["--apply".into()])
            .unwrap()
            .1
            .monitor_confirm
            .is_none());
        let args = ["--apply".into(), "--monitor-confirm".into(), digest.clone()];
        let (filtered, options) = file_options(&args).unwrap();
        assert_eq!(filtered, ["--apply"]);
        assert_eq!(options.monitor_confirm.as_deref(), Some(digest.as_str()));
        assert!(options.index_rebuild_scope.is_none());
        assert!(file_options(&[args.as_slice(), &args[1..]].concat()).is_err());
        assert!(file_options(&["--monitor-confirm".into(), "yes".into()]).is_err());
    }
    fn parse(value: &Value) -> UserSetupConfig {
        user_setup::parse_and_validate_config(&serde_json::to_vec(value).unwrap()).unwrap()
    }

    #[test]
    fn supplied_v2_choices_replace_unknown_migration_origins_even_when_values_match() {
        let root = tempfile::tempdir().unwrap();
        let mut old = input();
        old["schema_version"] = json!(1);
        old["usage_monitor"] = json!({"enabled":false,"threshold_remaining_percent":5});
        let current = parse(&old);
        let baseline = user_setup::migration::inspect(root.path(), &current)
            .unwrap()
            .unwrap()
            .candidate;
        let supplied = serde_json::to_value(&baseline).unwrap();
        let mut config = baseline.clone();
        annotate(
            &mut config,
            &supplied,
            Some(&baseline),
            &FileOptions::default(),
            Some(42),
        )
        .unwrap();
        let record = &config.preference_decisions["/usage_monitor/monitor_enabled"];
        assert_eq!(record.origin, DecisionOrigin::Explicit);
        assert_eq!(record.input_channel, PreferenceInput::AnswersFile);
        assert_eq!(record.decided_at, Some(42));
        assert_eq!(
            user_setup::migration::pending_questions(&config),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn explicit_optional_removal_keeps_its_record_when_the_file_omits_that_value() {
        let mut supplied = input();
        let mut current = parse(&supplied);
        let removal = PreferenceDecision::new(
            &Value::Null,
            DecisionOrigin::Explicit,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.14.0",
            Some(42),
        )
        .unwrap();
        current
            .preference_decisions
            .insert("/profile/description".into(), removal.clone());
        let mut config = parse(&supplied);
        annotate(
            &mut config,
            &supplied,
            Some(&current),
            &FileOptions::default(),
            Some(99),
        )
        .unwrap();
        assert_eq!(config.preference_decisions["/profile/description"], removal);
        supplied["profile"]["description"] = json!("New details");
        let mut changed = parse(&supplied);
        annotate(
            &mut changed,
            &supplied,
            Some(&current),
            &FileOptions::default(),
            Some(99),
        )
        .unwrap();
        assert_eq!(
            changed.preference_decisions["/profile/description"].input_channel,
            PreferenceInput::AnswersFile
        );
        assert_eq!(
            changed.preference_decisions["/profile/description"].decided_at,
            Some(99)
        );
    }

    #[test]
    fn quick_bundle_direct_values_and_automatic_defaults_have_different_origins() {
        let mut value = input();
        value.as_object_mut().unwrap().remove("update_check");
        let mut config = parse(&value);
        annotate(
            &mut config,
            &value,
            None,
            &FileOptions {
                quick: true,
                ..FileOptions::default()
            },
            Some(42),
        )
        .unwrap();
        let choices = &config.preference_decisions;
        assert_eq!(
            choices["/interface_language"].origin,
            DecisionOrigin::Explicit
        );
        assert_eq!(
            choices["/interface_language"].input_channel,
            PreferenceInput::AnswersFile
        );
        assert_eq!(
            choices["/usage_monitor/monitor_enabled"].origin,
            DecisionOrigin::AcceptedDefault
        );
        assert_eq!(
            choices["/usage_monitor/monitor_enabled"].decided_at,
            Some(42)
        );
        assert_eq!(
            choices["/update_check/enabled"].origin,
            DecisionOrigin::Default
        );
        assert_eq!(choices["/update_check/enabled"].decided_at, None);
        assert_eq!(choices["/skills"].origin, DecisionOrigin::AcceptedDefault);
        assert!(!choices.contains_key("/skills/mode"));
        user_setup::parse_and_validate_config(&serde_json::to_vec(&config).unwrap()).unwrap();
    }

    #[test]
    fn agent_quick_patch_preserves_unmentioned_unknown_choices_without_claiming_human_acceptance() {
        let value = input();
        let mut previous = parse(&value);
        annotate(
            &mut previous,
            &value,
            None,
            &FileOptions::default(),
            Some(42),
        )
        .unwrap();
        let key = "/usage_monitor/monitor_enabled";
        previous.preference_decisions.insert(
            key.into(),
            PreferenceDecision::new(
                &value["usage_monitor"]["monitor_enabled"],
                DecisionOrigin::LegacyUnknown,
                PreferenceInput::Migration,
                PreferenceScope::User,
                env!("CARGO_PKG_VERSION"),
                None,
            )
            .unwrap(),
        );
        let supplied = json!({"persona":{"id":"friendly"}});
        let mut merged = serde_json::to_value(&previous).unwrap();
        super::super::answer_patch::merge(&mut merged, &supplied).unwrap();
        let mut config = parse(&merged);
        annotate(
            &mut config,
            &supplied,
            Some(&previous),
            &FileOptions {
                channel: PreferenceInput::Agent,
                quick: true,
                ..FileOptions::default()
            },
            Some(99),
        )
        .unwrap();
        assert_eq!(
            config.preference_decisions[key],
            previous.preference_decisions[key]
        );
        assert_eq!(
            config.preference_decisions["/persona/id"].origin,
            DecisionOrigin::ExternalChange
        );
        assert_eq!(config.preference_decisions["/persona/id"].decided_at, None);
        let mut defaults = parse(&value);
        annotate(
            &mut defaults,
            &value,
            None,
            &FileOptions {
                channel: PreferenceInput::Agent,
                quick: true,
                ..FileOptions::default()
            },
            Some(99),
        )
        .unwrap();
        assert_eq!(
            defaults.preference_decisions[key].origin,
            DecisionOrigin::ExternalChange
        );
        assert_eq!(defaults.preference_decisions[key].decided_at, None);
    }

    #[test]
    fn agent_input_cannot_claim_a_terminal_answer_from_its_own_metadata() {
        let mut value = input();
        let forged = PreferenceDecision::new(
            &json!(false),
            DecisionOrigin::Explicit,
            PreferenceInput::Terminal,
            PreferenceScope::User,
            "0.14.0",
            Some(1),
        )
        .unwrap();
        value["preference_decisions"]["/usage_monitor/monitor_enabled"] = json!(forged);
        let mut config = parse(&value);
        annotate(
            &mut config,
            &value,
            None,
            &FileOptions {
                channel: PreferenceInput::Agent,
                quick: false,
                ..FileOptions::default()
            },
            Some(42),
        )
        .unwrap();
        let choice = &config.preference_decisions["/usage_monitor/monitor_enabled"];
        assert_eq!(choice.origin, DecisionOrigin::ExternalChange);
        assert_eq!(choice.input_channel, PreferenceInput::Agent);
        assert_eq!(choice.decided_at, None);
        assert_eq!(choice.question_id, None);
    }

    #[test]
    fn unchanged_choices_keep_their_original_record_across_repeated_requests() {
        let value = input();
        let mut original = parse(&value);
        annotate(
            &mut original,
            &value,
            None,
            &FileOptions::default(),
            Some(42),
        )
        .unwrap();
        let mut repeated = parse(&value);
        annotate(
            &mut repeated,
            &value,
            Some(&original),
            &FileOptions {
                channel: PreferenceInput::Agent,
                quick: true,
                ..FileOptions::default()
            },
            Some(99),
        )
        .unwrap();
        assert_eq!(repeated, original);
        let mut changed = value.clone();
        changed["persona"]["id"] = json!("friendly");
        let mut revised = parse(&changed);
        annotate(
            &mut revised,
            &changed,
            Some(&original),
            &FileOptions::default(),
            Some(99),
        )
        .unwrap();
        assert_eq!(
            revised.preference_decisions["/persona/id"].decided_at,
            Some(99)
        );
        assert_eq!(
            revised.preference_decisions["/interface_language"],
            original.preference_decisions["/interface_language"]
        );
    }

    #[test]
    fn file_input_channel_is_explicit_and_cannot_select_terminal_or_migration() {
        let args: Vec<_> = [
            "--quick-answers",
            "answers.yml",
            "--input-channel",
            "agent",
            "--apply",
        ]
        .map(str::to_owned)
        .into();
        let (filtered, options) = file_options(&args).unwrap();
        assert_eq!(filtered, ["--quick-answers", "answers.yml", "--apply"]);
        assert_eq!(options.channel, PreferenceInput::Agent);
        assert!(options.quick);
        for channel in ["terminal", "migration", "unknown"] {
            assert!(file_options(&["--input-channel".into(), channel.into()]).is_err());
        }
        assert!(file_options(&["--input-channel".into()]).is_err());
        assert!(file_options(&[
            "--input-channel".into(),
            "agent".into(),
            "--input-channel".into(),
            "agent".into()
        ])
        .is_err());
    }

    /// Answer files and agents give channel IDs directly; the channel list is only an
    /// interactive aid. A category left out uses the default channel; names never pass.
    #[test]
    fn answers_file_takes_discord_channel_ids_directly_and_stays_strict() {
        use crate::user_setup::DiscordCategory::{Decision, Loop, Mediation, UsageMonitor};
        let previous = parse(&input());
        let supplied = json!({"usage_monitor": {"discord": {"enabled": true, "layout": "split",
            "default_channel_id": "100000000000000001",
            "category_channels": {"usage-monitor": "200000000000000002"}}}});
        let merged = merge_answers_patch(&supplied, Some(&previous)).unwrap();
        let mut config = user_setup::parse_and_validate_config(&merged).unwrap();
        annotate(
            &mut config,
            &supplied,
            Some(&previous),
            &FileOptions {
                channel: PreferenceInput::Agent,
                ..FileOptions::default()
            },
            Some(7),
        )
        .unwrap();
        let discord = &config.usage_monitor.discord;
        assert_eq!(
            discord.channel_for(UsageMonitor),
            Some("200000000000000002")
        );
        for category in [Loop, Decision, Mediation] {
            assert_eq!(discord.channel_for(category), Some("100000000000000001"));
        }
        assert_eq!(
            config.preference_decisions["/usage_monitor/discord/category_channels/usage-monitor"]
                .input_channel,
            PreferenceInput::Agent
        );
        for (patch, refusal) in [
            (
                json!({"category_channels": {"loop": "#loops"}}),
                "category_channels.loop must be a Discord channel ID",
            ),
            (
                json!({"layout": "single", "category_channels": {"loop": "300000000000000003"}}),
                "needs layout: split",
            ),
        ] {
            let mut bad = supplied.clone();
            super::super::answer_patch::merge(&mut bad["usage_monitor"]["discord"], &patch)
                .unwrap();
            let bytes = merge_answers_patch(&bad, Some(&previous)).unwrap();
            let error = user_setup::parse_and_validate_config(&bytes).unwrap_err();
            assert!(
                error.message().contains(refusal) || error.message().contains("schema"),
                "{}",
                error.message()
            );
        }
    }

    /// OV170-432: settings saved for the removed `hive loop` keep their values and choice records
    /// when another answer is saved, in the file bytes too.
    #[test]
    fn saved_loop_settings_survive_another_answer() {
        const DISCORD: &str = "/usage_monitor/discord";
        let previous = parse(&input());
        let supplied = json!({"usage_monitor": {"discord": {"enabled": true, "layout": "split",
            "default_channel_id": "100000000000000001",
            "category_channels": {"loop": "300000000000000003"},
            "allowed_user_ids": ["111111111111111111"],
            "no_reply_mode": "manual", "decision_wait_seconds": 7200}}});
        let save = |supplied: &Value, previous: &_, now| {
            let merged = merge_answers_patch(supplied, Some(previous)).unwrap();
            let mut config = user_setup::parse_and_validate_config(&merged).unwrap();
            annotate(
                &mut config,
                supplied,
                Some(previous),
                &FileOptions::default(),
                Some(now),
            )
            .unwrap();
            let bytes = serde_yaml::to_string(&config).unwrap();
            user_setup::parse_and_validate_config(bytes.as_bytes()).unwrap()
        };
        let old = save(&supplied, &previous, 7);
        let new = save(&json!({"persona": {"id": "friendly"}}), &old, 99);
        assert_eq!(new.persona.id, "friendly");
        let text = |config: &_| {
            let value = serde_json::to_value(config).unwrap();
            value.pointer(DISCORD).unwrap().to_string()
        };
        assert_eq!(text(&new), text(&old));
        for (key, value) in [
            ("category_channels/loop", json!("300000000000000003")),
            ("no_reply_mode", json!("manual")),
            ("decision_wait_seconds", json!(7200)),
        ] {
            let saved = serde_json::to_value(&new).unwrap();
            let pointer = format!("{DISCORD}/{key}");
            assert_eq!(saved.pointer(&pointer), Some(&value), "{key}");
            assert_eq!(
                new.preference_decisions[&pointer], old.preference_decisions[&pointer],
                "{key}"
            );
        }
    }

    /// OV170-373: an answer file sets the dashboard's channel, and the preview and applied result
    /// name the channel, in the short form too.
    #[test]
    fn answers_file_results_name_the_dashboard_channel() {
        let previous = parse(&input());
        for (channels, id, source) in [
            (json!({}), "100000000000000001", "default"),
            (
                json!({"loop": "200000000000000002"}),
                "200000000000000002",
                "loop",
            ),
            (
                json!({"loop": "200000000000000002", "orchestrator": "300000000000000003"}),
                "300000000000000003",
                "orchestrator",
            ),
        ] {
            let supplied = json!({"usage_monitor": {"discord": {"enabled": true,
                "layout": "split", "default_channel_id": "100000000000000001",
                "category_channels": channels, "dashboard": "on"}}});
            let merged = merge_answers_patch(&supplied, Some(&previous)).unwrap();
            let config = user_setup::parse_and_validate_config(&merged).unwrap();
            let mut result = ActionResult {
                schema_version: 1,
                action: "SetupHiveUser",
                status: "success",
                exit_code: 0,
                code: "hive.user-setup-dry-run-complete",
                message: String::new(),
                changed_paths: Vec::new(),
                evidence: Vec::new(),
                next_action: None,
                data: None,
            };
            describe_dashboard(&config, &mut result).unwrap();
            let data = super::super::compact_result(result, true).data.unwrap();
            assert_eq!(data["discord_dashboard"]["channel_id"], id);
            assert_eq!(data["discord_dashboard"]["source"], source);
            assert!(data["discord_dashboard"]["note"]
                .as_str()
                .unwrap()
                .contains(id));
        }
    }

    /// Answer files give the decision answerers directly (OV170-074); bad, repeated or too
    /// many IDs, and any ID while Discord is off, are refused.
    #[test]
    fn answers_file_takes_decision_answerers_directly_and_stays_strict() {
        let previous = parse(&input());
        let supplied = json!({"usage_monitor": {"discord": {"enabled": true,
            "default_channel_id": "100000000000000001",
            "allowed_user_ids": ["111111111111111111", "222222222222222222"]}}});
        let merged = merge_answers_patch(&supplied, Some(&previous)).unwrap();
        let config = user_setup::parse_and_validate_config(&merged).unwrap();
        assert_eq!(
            config.usage_monitor.discord.allowed_user_ids,
            ["111111111111111111", "222222222222222222"]
        );
        let nine: Vec<String> = (0..9).map(|n| format!("11111111111111111{n}")).collect();
        for (patch, refusal) in [
            (json!({"allowed_user_ids": ["me"]}), "Discord user IDs"),
            (
                json!({"allowed_user_ids": ["111111111111111111", "111111111111111111"]}),
                "repeat",
            ),
            (json!({"allowed_user_ids": nine}), "at most 8"),
            (
                json!({"enabled": false, "default_channel_id": null}),
                "must be absent while Discord notification is disabled",
            ),
        ] {
            let mut bad = supplied.clone();
            super::super::answer_patch::merge(&mut bad["usage_monitor"]["discord"], &patch)
                .unwrap();
            let bytes = merge_answers_patch(&bad, Some(&previous)).unwrap();
            let error = user_setup::parse_and_validate_config(&bytes).unwrap_err();
            assert!(
                error.message().contains(refusal) || error.message().contains("schema"),
                "{}",
                error.message()
            );
        }
    }

    /// Answer files give the no-reply mode and the waiting time in seconds directly
    /// (OV170-075); unknown modes, out-of-range times and either value with Discord off are
    /// refused.
    #[test]
    fn answers_file_takes_the_no_reply_mode_and_waiting_time_and_stays_strict() {
        let previous = parse(&input());
        let supplied = json!({"usage_monitor": {"discord": {"enabled": true,
            "default_channel_id": "100000000000000001",
            "no_reply_mode": "manual", "decision_wait_seconds": 3600}}});
        let merged = merge_answers_patch(&supplied, Some(&previous)).unwrap();
        let config = user_setup::parse_and_validate_config(&merged).unwrap();
        assert_eq!(
            config.usage_monitor.discord.no_reply_mode,
            Some(hive_core::discord_decision::NoReplyMode::Manual)
        );
        assert_eq!(
            config.usage_monitor.discord.decision_wait_seconds,
            Some(3600)
        );
        // Absent values stay absent: auto and 30 minutes.
        let plain = json!({"usage_monitor": {"discord": {"enabled": true}}});
        let config = user_setup::parse_and_validate_config(
            &merge_answers_patch(&plain, Some(&previous)).unwrap(),
        )
        .unwrap();
        assert_eq!(config.usage_monitor.discord.no_reply_mode, None);
        assert_eq!(config.usage_monitor.discord.decision_wait_seconds, None);
        for (patch, refusal) in [
            (json!({"no_reply_mode": "sometimes"}), "no_reply_mode"),
            (json!({"decision_wait_seconds": 59}), "60 to 86400"),
            (json!({"decision_wait_seconds": 86_401}), "60 to 86400"),
            (
                json!({"enabled": false, "default_channel_id": null}),
                "must be absent while Discord notification is disabled",
            ),
        ] {
            let mut bad = supplied.clone();
            super::super::answer_patch::merge(&mut bad["usage_monitor"]["discord"], &patch)
                .unwrap();
            let bytes = merge_answers_patch(&bad, Some(&previous)).unwrap();
            let error = user_setup::parse_and_validate_config(&bytes).unwrap_err();
            assert!(
                error.message().contains(refusal)
                    || error.message().contains("schema")
                    || error.message().contains("unknown variant"),
                "{}",
                error.message()
            );
        }
    }
}
