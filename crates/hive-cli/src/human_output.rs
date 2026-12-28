//! One display boundary for action receipts. Machine serialization stays at its original call site.
use crate::user_setup::InterfaceLanguage;
use serde::Serialize;
use serde_json::Value;
use std::cell::RefCell;
use std::fmt::Write as _;

#[derive(Clone)]
struct Options {
    json: bool,
    language: InterfaceLanguage,
    family: String,
    subcommand: String,
}
thread_local! {
    // Unit tests of machine contracts keep their original mode until process configuration.
    static OPTIONS: RefCell<Options> = const { RefCell::new(Options {
        json: true, language: InterfaceLanguage::En, family: String::new(),
        subcommand: String::new(),
    }) };
}

pub(crate) fn configure(arguments: &[String]) {
    let json = arguments.windows(2).any(|pair| pair == ["--output", "json"])
        // Private worker names explicitly select an internal wire protocol, not a user command.
        || arguments.first().is_some_and(|argument| argument.starts_with("__"))
        // Hook, capture and inbound commands are read by hosts and scripts, never by a person.
        || machine_protocol(arguments);
    OPTIONS.with(|options| {
        *options.borrow_mut() = Options {
            json,
            language: crate::user_setup::output_language(arguments),
            family: arguments.first().cloned().unwrap_or_default(),
            subcommand: arguments
                .get(1)
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .unwrap_or_default(),
        }
    });
}

pub(crate) fn machine_protocol(arguments: &[String]) -> bool {
    let first = arguments.first().map(String::as_str);
    let second = arguments.get(1).map(String::as_str);
    matches!(
        (first, second),
        (Some("hook"), _)
            | (Some("policy" | "workspace"), Some("hook"))
            | (Some("usage"), Some("capture" | "statusline"))
            | (Some("discord"), Some("inbound"))
    ) || (first == Some("usage")
        && second == Some("monitor")
        && matches!(
            arguments.get(2).map(String::as_str),
            Some("remind" | "hook")
        ))
}

/// Scans, validations, previews and dry runs list paths that would change, not paths that did.
fn planned_only(value: &Value, data: &Value) -> bool {
    let action = value["action"].as_str().unwrap_or("");
    let code = value["code"].as_str().unwrap_or("");
    action.starts_with("Scan")
        || action.starts_with("Validate")
        || action.starts_with("Preview")
        || code.ends_with("-available")
        || code.ends_with("-planned")
        || code.contains("preview")
        || code.contains("dry-run")
        || data["mode"] == "dry-run"
}

pub(crate) fn emit_if_human(result: &impl Serialize) -> bool {
    OPTIONS.with(|options| {
        let options = options.borrow();
        if options.json { return false; }
        let Ok(value) = serde_json::to_value(result) else {
            outln!("{}", choose(options.language,
                "결과를 표시하지 못했습니다. 같은 명령을 --output json으로 다시 실행해 원인을 확인하세요.",
                "Could not display the result. Run the command with --output json to inspect the cause."));
            return true;
        };
        let mut value = value;
        crate::notice::decorate(&mut value, &options.family);
        let korean = options.language == InterfaceLanguage::Ko;
        let text = render(&value, options.language, &options.family);
        outln!("{text}");
        if let Some(line) = crate::knowledge::left_out::human_line(&value["data"], korean)
            .filter(|line| !text.contains(line.as_str()))
        {
            outln!("\n{line}");
        }
        if let Some(line) = crate::knowledge::index_state::human_line(
            &value["data"],
            options.language == InterfaceLanguage::Ko,
        ) {
            outln!("\n{line}");
        }
        if let Some(not_refreshed) = crate::unwritable::take() {
            outln!("\n{}", crate::unwritable::human_line(&not_refreshed, korean));
        }
        // What Hades removed on its own before this command (self-cleanup).
        if let Some(text) = crate::cleanup::take_automatic().and_then(|outcome| {
            crate::cleanup::notice_text(&outcome, options.language == InterfaceLanguage::Ko)
        }) {
            outln!("\n{text}");
        }
        true
    })
}

fn choose(language: InterfaceLanguage, ko: &str, en: &str) -> String {
    if language == InterfaceLanguage::Ko {
        ko
    } else {
        en
    }
    .to_owned()
}

// The topic names also form the bilingual action coverage inventory.
include!("human_output/actions.rs");
include!("human_output/codes.rs");
include!("human_output/families.rs");

#[allow(clippy::too_many_lines)]
pub(crate) fn render(value: &Value, language: InterfaceLanguage, family: &str) -> String {
    let action = value["action"].as_str().unwrap_or(family);
    let (ko, en) = topic(action, family);
    let failed = value["exit_code"].as_u64().is_some_and(|code| code != 0)
        || matches!(
            value["status"].as_str(),
            Some("error" | "unsupported" | "conflict" | "blocked")
        );
    let message = value["message"].as_str().unwrap_or("");
    let empty = Value::Null;
    let data = value
        .get("data")
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| {
            if value.get("action").is_some() {
                &empty
            } else {
                value
            }
        });
    if data["declined"] == true && matches!(action, "SetupHarness" | "SetupHiveUser") {
        return declined(value, language);
    }
    let korean = language == InterfaceLanguage::Ko;
    if action.starts_with("Overclock") {
        if let Some(text) = crate::session::overclock_human(value, korean) {
            return text;
        }
    }
    if let Some(text) = crate::knowledge::cloud_human(value, korean) {
        return text;
    }
    if let Some(text) = crate::discord::ask::human(value, korean) {
        return text;
    }
    if failed {
        let failure = failure(value, language, &ko, family);
        // A claim refused right after overclock ended names the limit it returned to (OV170-197).
        let failure = match crate::session::overclock_slot_notice(value, korean) {
            Some(line) => format!("{failure}\n{line}"),
            None => failure,
        };
        // A blocked remember that still lists its facts (no project store) keeps its notice,
        // as the JSON output does; other failures carry no `items` and render no notice.
        let failure = match crate::notice::render(value, language) {
            Some(notice) => format!("{notice}\n\n{failure}"),
            None => failure,
        };
        // A removal that could not finish says what is left as well (OV170-360).
        let failure = failure + &crate::user_install::removal_leftovers(data, korean);
        let failure = failure + &crate::session::identity_lines(action, data, korean);
        return with_roster_notices(failure, value, language, family);
    }
    if action == "SetUsageThreshold" {
        if let Some(text) = threshold_message(data, language) {
            return text;
        }
    }
    let coded = code_sentence(value["code"].as_str().unwrap_or(""));
    let message = readable(message);
    let notice = crate::notice::render(value, language);
    let mut output = if let Some(notice) = &notice {
        notice.clone()
    } else if language == InterfaceLanguage::Ko {
        if let Some((ko, _)) = coded {
            ko.to_owned()
        } else if has_hangul(&message) {
            // Setup already supplies complete localized messages.
            format!("완료. {message}")
        } else if message.is_empty() {
            // Topics already end with their outcome word (완료), so no second prefix.
            format!("{ko}.")
        } else {
            // Never replace a specific result with a generic topic; keep the original sentence.
            format!("{ko}.\n안내(영문 원문): {}", sentence(&message))
        }
    } else if let Some((_, en)) = coded.filter(|(_, en)| !en.is_empty()) {
        format!("Success. {en}")
    } else if message.is_empty() {
        format!("Success. {en}.")
    } else {
        format!("Success. {}", sentence(&message))
    };
    // A notice that reports nothing names no cause: keep the result's own sentence (why nothing
    // changed, what to do, guide pointers) unless the notice already says it.
    if notice
        .as_ref()
        .is_some_and(|notice| !message.is_empty() && !notice.contains(message.as_str()))
        && crate::notice::reports_nothing(value)
    {
        let line = match (language, coded) {
            (InterfaceLanguage::Ko, Some((ko, _))) => ko.to_owned(),
            (InterfaceLanguage::Ko, None) if has_hangul(&message) => message.clone(),
            (InterfaceLanguage::Ko, None) => format!("안내(영문 원문): {}", sentence(&message)),
            (_, Some((_, en))) if !en.is_empty() => en.to_owned(),
            _ => sentence(&message),
        };
        write!(output, "\n{line}").expect("formatting a String");
    }
    // The list of changed files does not say how a removal ended (OV170-360).
    if notice.is_some() && action == "UninstallHiveUser" && !output.contains(message.as_str()) {
        write!(output, "\n{message}").expect("formatting a String");
    }
    // What to do now with the usage that is left (OV170-257).
    if let Some(advice) = data["auto_notice"].as_str().filter(|_| family == "usage") {
        if !output.contains(advice) {
            write!(output, "\n{advice}").expect("formatting a String");
        }
    }
    output = with_roster_notices(output, value, language, family);
    // A removal changes hundreds of files; its details give the count and the full list's place.
    let counted = action == "UninstallHiveUser" && data["remaining"].is_array();
    if notice.is_none() && !counted && !value["changed_paths"].as_array().is_none_or(Vec::is_empty)
    {
        output.push_str(&if planned_only(value, data) {
            choose(language, "\n변경 예정 파일:", "\nPlanned file changes:")
        } else {
            choose(language, "\n바뀐 파일:", "\nChanged files:")
        });
        for path in value["changed_paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            write!(output, "\n- {path}").expect("formatting a String");
        }
    }
    output.push_str(&crate::session::identity_lines(action, data, korean));
    match family_details(action, value, data, language) {
        Some(text) => output.push_str(&text),
        None => details(&in_host_direction(data, false), language, &mut output, 0),
    }
    // A setup preview whose apply would refuse to turn the monitor on (OV170-359).
    let refusal = &data["monitor_activation"]["refusal"];
    if let Some(text) = refusal[if korean { "ko" } else { "en" }].as_str() {
        write!(output, "\n{text}").expect("formatting a String");
    }
    // Setup names the slot dashboard's channel before and after it is turned on (OV170-373).
    if let Some(note) = data["discord_dashboard"]["note"]
        .as_str()
        .filter(|note| !output.contains(note))
    {
        write!(output, "\nDiscord: {note}").expect("formatting a String");
    }
    // A finished setup names what Discord still needs (OV170-416).
    if let Some(note) = data["discord_missing"]["note"]
        .as_str()
        .filter(|note| !output.contains(note))
    {
        write!(output, "\n{note}").expect("formatting a String");
    }
    // Deleted Hive files that this command put back are named (OV170-425).
    if let Some(note) = data["restored_files"]["note"]
        .as_str()
        .filter(|note| !output.contains(note))
    {
        write!(output, "\n{note}").expect("formatting a String");
    }
    // A takeover with a title step says it as the next step; without one it says why (OV170-386).
    let title = &data["session_title"];
    if let Some(note) = title["note"].as_str().filter(|_| title["step"] == "none") {
        write!(output, "\n{note}").expect("formatting a String");
    }
    // `hive doctor` always shows every host version and what each feature needs (OV170-248).
    for line in data["host_versions"]["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        write!(output, "\n- {line}").expect("formatting a String");
    }
    if let Some(next) = value["next_action"]
        .as_str()
        .filter(|next| !next.is_empty())
    {
        output.push_str(&choose(language, "\n다음 단계: ", "\nNext: "));
        if language == InterfaceLanguage::Ko {
            output.push_str(&next_ko(next));
        } else {
            output.push_str(&readable_command(next));
        }
    }
    output.push_str(&terminal_resume(value, language));
    if data["session_recheck_required"] == true {
        output.push_str(&choose(
            language,
            "\n다음 단계: 현재 세션의 사용량 사전 확인을 다시 실행하세요.",
            "\nNext: run the usage preflight again for the current session.",
        ));
    }
    if action == "PruneStorage"
        && data["mode"] == "dry-run"
        && data["report"]["candidates"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    {
        output.push_str(&choose(language,
            "\n다음 단계: 삭제 예정 파일을 확인하고, 삭제를 원할 때 --dry-run을 --confirm으로 바꾸세요.",
            "\nNext: inspect the proposed files. To approve removal, replace --dry-run with --confirm."));
    }
    // The ticket is shown only once, so it leads the output where cut lines cannot lose it.
    if value["code"] == "hive.slot-claimed" {
        if let Some(ticket) = data["ticket"].as_str() {
            let label = choose(language, "예약표", "Ticket");
            output = format!("{label}: {ticket}\n{output}");
        }
    }
    output
}

fn threshold_message(data: &Value, language: InterfaceLanguage) -> Option<String> {
    let before = data["previous_remaining_percent"].as_u64()?;
    let after = data["threshold_remaining_percent"].as_u64()?;
    if let (Some(direction), Some(value), Some(host)) = (
        data["native_direction"].as_str(),
        data["native_threshold"].as_u64(),
        data["host"].as_str(),
    ) {
        let unit = if direction == "used" {
            "사용한 양"
        } else {
            "남은 양"
        };
        let english_unit = if direction == "used" {
            "used"
        } else {
            "remaining"
        };
        return Some(choose(
            language,
            &if direction == "used" {
                format!(
                    "{host}: {unit}이 {value}% 이상이면 알리고 자동 작업을 새로 시작하지 않습니다."
                )
            } else {
                format!(
                    "{host}: {unit}이 {value}% 이하이면 알리고 자동 작업을 새로 시작하지 않습니다."
                )
            },
            &if direction == "used" {
                format!("Set the {host} threshold to {value}% {english_unit} or more.")
            } else {
                format!("Set the {host} threshold to {value}% {english_unit} or less.")
            },
        ));
    }
    let mut text = if before == after {
        choose(
            language,
            &format!("확인 완료. 남은 사용량 기준은 이미 {after}%입니다. 변경한 설정이 없습니다."),
            &format!(
                "Success. Hive usage monitor threshold is already {after}%. No settings changed."
            ),
        )
    } else {
        let direction = if before > after { "lowered" } else { "raised" };
        choose(
            language,
            &format!("변경 완료. 남은 사용량 기준을 {before}%에서 {after}%로 바꿨습니다."),
            &format!(
                "Success. Hive usage monitor threshold {direction} from {before}% to {after}%."
            ),
        )
    };
    // The stored number counts down; say what it means on Claude's screen, which counts up.
    let claude_stop = 100_u64.saturating_sub(after);
    text.push_str(&choose(
        language,
        &format!("\nClaude 화면 기준: {claude_stop}% 사용"),
        &format!("\nThat is {after}% remaining; on Claude's screen, that is {claude_stop}% used."),
    ));
    if let Some(scope) = data["scope"]
        .as_str()
        .filter(|scope| matches!(*scope, "global" | "project"))
    {
        let (ko, en) = if scope == "global" {
            ("전역 설정", "global settings")
        } else {
            ("현재 프로젝트 설정", "current project settings")
        };
        text.push_str(&choose(
            language,
            &format!("\n대상: {ko}"),
            &format!("\nScope: {en}"),
        ));
        text.push_str(&choose(
            language,
            "\n기준 확인이 켜져 있을 때 전역과 프로젝트 중 더 높은 남은 사용량 기준을 적용합니다.",
            "\nWhen the threshold check is on, it uses the higher of the global and project thresholds.",
        ));
    }
    if data["session_recheck_required"] == true {
        text.push_str(&choose(
            language,
            "\n다음 단계: 현재 세션의 사용량 사전 확인을 다시 실행하세요.",
            "\nNext: run the usage preflight again for the current session.",
        ));
    }
    Some(text)
}

#[cfg(test)]
mod usage_direction_tests {
    use super::{threshold_message, InterfaceLanguage};
    use serde_json::json;

    #[test]
    fn host_threshold_output_uses_native_direction_and_value() {
        let message = threshold_message(
            &json!({"host":"claude","native_direction":"used","native_threshold":96,
                "previous_remaining_percent":10,"threshold_remaining_percent":4}),
            InterfaceLanguage::Ko,
        )
        .unwrap();
        assert_eq!(
            message,
            "claude: 사용한 양이 96% 이상이면 알리고 자동 작업을 새로 시작하지 않습니다."
        );
        let codex = threshold_message(
            &json!({"host":"codex","native_direction":"remaining","native_threshold":4,
                "previous_remaining_percent":10,"threshold_remaining_percent":4}),
            InterfaceLanguage::En,
        )
        .unwrap();
        assert_eq!(codex, "Set the codex threshold to 4% remaining or less.");
    }

    #[test]
    fn held_back_work_never_advises_fixing_the_input() {
        for code in [
            "hive.usage-limited",
            "hive.usage-unknown",
            "hive.usage-observation-unavailable",
        ] {
            let value = json!({"action":"CheckUsage","status":"blocked","exit_code":3,
                "code":code,"message":"usage stop","next_action":null});
            for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
                let screen = super::render(&value, language, "usage");
                assert!(!screen.contains("--help"), "{code}: {screen}");
                assert!(!screen.contains("입력을 고친"), "{code}: {screen}");
            }
        }
    }

    #[test]
    fn global_threshold_names_both_directions() {
        let message = threshold_message(
            &json!({"scope":"global","previous_remaining_percent":10,"threshold_remaining_percent":4}),
            InterfaceLanguage::Ko,
        )
        .unwrap();
        assert!(
            message.contains("남은 사용량 기준을 10%에서 4%"),
            "{message}"
        );
        assert!(message.contains("Claude 화면 기준: 96% 사용"), "{message}");
    }
}

fn sentence(message: &str) -> String {
    // Internal component tags such as "[Hades]" stay in the JSON message only.
    let message = message
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .map_or(message, |(_, rest)| rest);
    let mut chars = message.chars();
    let mut text = chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().collect::<String>());
    text.push_str(chars.as_str());
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    text
}

/// Held-back automatic work is not an input error, so it never advises fixing the input (OV160-024).
fn usage_next_step(code: &str, language: InterfaceLanguage) -> Option<String> {
    let (ko, en) = match code {
        "hive.usage-limited" => (
            "사용량이 초기화되거나 기준 안으로 돌아온 뒤 자동 작업을 다시 시작하세요.",
            "Start automatic work again after usage resets or returns within the threshold.",
        ),
        "hive.usage-unknown" | "hive.usage-observation-unavailable" => (
            "자동 작업을 시작하려면 사용량 측정을 먼저 복구하세요.",
            "Restore the usage measurement first to start automatic work.",
        ),
        _ => return None,
    };
    Some(choose(language, ko, en))
}

fn failure(value: &Value, language: InterfaceLanguage, ko: &str, family: &str) -> String {
    let original = value["message"]
        .as_str()
        .unwrap_or("The request could not be completed.");
    let message = readable(original.lines().next().unwrap_or(original));
    let coded = code_sentence(value["code"].as_str().unwrap_or(""));
    let diagnostic = value["data"]["diagnostic"]["original_message"]
        .as_str()
        .map(readable)
        .filter(|cause| !cause.is_empty() && *cause != message);
    let option = missing_option(&message);
    let next = value["next_action"]
        .as_str()
        .filter(|next| !next.is_empty())
        .map(str::to_owned)
        .or_else(|| usage_next_step(value["code"].as_str().unwrap_or(""), language))
        .or_else(|| exact_next_step(original));
    if let Some(option) =
        option.filter(|_| !next.as_deref().is_some_and(|n| n.starts_with("hive ")))
    {
        // A missing option has one exact fix; say it with a complete example and the help command.
        let subcommand = OPTIONS.with(|options| options.borrow().subcommand.clone());
        let example = crate::cli_help::example_for(
            family,
            Some(subcommand.as_str()).filter(|s| !s.is_empty()),
        )
        .map_or_else(String::new, |example| {
            choose(
                language,
                &format!("\n예시: {example}"),
                &format!("\nExample: {example}"),
            )
        });
        let help = if crate::cli_help::find(family).is_some() {
            crate::cli_help::help_command(family)
        } else {
            "--help".to_owned()
        };
        return choose(
            language,
            &format!("처리 실패: {}. 필요한 옵션 {option}을(를) 지정하지 않았습니다.{example}\n다음 단계: {option} 값을 넣어 같은 명령을 다시 실행하세요. 사용법은 {help}로 볼 수 있습니다.",
                ko.trim_end_matches(" 처리 완료").trim_end_matches(" 완료")),
            &format!("Failed. The required option {option} is missing.{example}\nNext: add {option} and run the same command again. See {help} for usage."),
        );
    }
    if language == InterfaceLanguage::En {
        let cause = coded
            .filter(|(_, en)| !en.is_empty())
            .map_or_else(|| sentence(&message), |(_, en)| en.to_owned());
        let mut output = format!("Failed. {cause}");
        if coded.is_some_and(|(_, en)| !en.is_empty()) && !message.is_empty() {
            // Keep the specific detail the code sentence cannot know, as Korean does.
            write!(output, "\nDetails: {}", sentence(&message)).expect("formatting a String");
        }
        if let Some(diagnostic) = diagnostic {
            write!(output, "\nCause: {}", sentence(&diagnostic)).expect("formatting a String");
        }
        let remedy = next.map_or_else(
            || {
                "Check the command options with --help, correct the named input, then retry."
                    .to_owned()
            },
            |next| readable_command(&next),
        );
        write!(output, "\nNext: {remedy}").expect("formatting a String");
        output.push_str(&terminal_resume(value, language));
        return output;
    }
    let topic = ko.trim_end_matches(" 처리 완료").trim_end_matches(" 완료");
    let mut output = format!("처리 실패: {topic}. ");
    if let Some((ko, _)) = coded {
        output.push_str(ko);
        if !has_hangul(&message) {
            // Keep the specific detail the code sentence cannot know.
            write!(output, "\n세부 내용(영문 원문): {}", sentence(&message))
                .expect("formatting a String");
        } else if own_language(value) && !message.is_empty() {
            write!(output, "\n세부 내용: {}", sentence(&message)).expect("formatting a String");
        }
    } else if has_hangul(&message) {
        output.push_str(&message);
    } else {
        // Do not guess a Korean cause from English words; show the real one.
        write!(output, "원인(영문 원문): {}", sentence(&message)).expect("formatting a String");
    }
    if let Some(diagnostic) = diagnostic {
        write!(output, "\n원래 원인: {diagnostic}").expect("formatting a String");
    }
    output.push_str("\n다음 단계: ");
    output.push_str(&next.map_or_else(
        || "--help로 사용 방법을 확인하고, 표시된 입력을 고친 뒤 다시 실행하세요.".to_owned(),
        |next| next_ko(&next),
    ));
    output.push_str(&terminal_resume(value, language));
    output
}

/// The commands whose refusals keep their detail beside the code sentence in Korean too (OV170-385).
fn own_language(value: &Value) -> bool {
    value["action"].as_str().is_some_and(|action| {
        action.starts_with("Slot")
            || action.starts_with("Overclock")
            || matches!(action, "AuthorizeAutomaticWork" | "ConsumeUsagePermit")
    })
}

/// Show roster load notices (OV170-038) right after the first line, success or failure.
///
/// Dispatch results carry them as `data.roster_notices`; `hive roster` keeps its `notices`.
fn with_roster_notices(
    output: String,
    value: &Value,
    language: InterfaceLanguage,
    family: &str,
) -> String {
    let key = if family == "roster" {
        "notices"
    } else {
        "roster_notices"
    };
    let data = if value.get("action").is_some() {
        &value["data"]
    } else {
        value
    };
    let notices: Vec<&str> = data[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if notices.is_empty() {
        return output;
    }
    let mut block = choose(language, "\n역할 설정 안내:", "\nRoster notices:");
    for notice in notices {
        let text = if language == InterfaceLanguage::Ko {
            roster_notice_ko(notice)
        } else {
            notice.to_owned()
        };
        write!(block, "\n- {text}").expect("formatting a String");
    }
    match output.split_once('\n') {
        Some((first, rest)) => format!("{first}{block}\n{rest}"),
        None => format!("{output}{block}"),
    }
}

/// Korean wording for the fixed notice forms of `hive_core::roster`; unknown ones stay English.
fn roster_notice_ko(notice: &str) -> String {
    use hive_core::automation_terms::{
        ANTIGRAVITY_AUTOMATION_REFUSAL, ANTIGRAVITY_AUTOMATION_REFUSAL_KO,
    };
    if let Some(name) = notice.strip_prefix("ignored [providers.").and_then(|rest| {
        rest.strip_suffix(&format!(
            "] in roster.toml: {ANTIGRAVITY_AUTOMATION_REFUSAL}"
        ))
    }) {
        return format!("roster.toml의 [providers.{name}] 설정은 무시했습니다. {ANTIGRAVITY_AUTOMATION_REFUSAL_KO}");
    }
    if let Some((provider, fallback)) = notice
        .strip_prefix("roster.toml workspace provider ")
        .and_then(|rest| rest.strip_suffix(" instead"))
        .and_then(|rest| rest.split_once(" is not used for automated work; using "))
    {
        return format!("roster.toml의 기본 제공자 {provider}는 자동 작업에 쓰지 않으므로 {fallback}(으)로 대신 실행합니다.");
    }
    if let Some((role, provider)) = notice
        .strip_prefix("roster.toml role ")
        .and_then(|rest| {
            rest.strip_suffix(
                ", which is not used for automated work; its provider, model and effort there are ignored",
            )
        })
        .and_then(|rest| rest.split_once(" selects "))
    {
        return format!("roster.toml의 {role} 역할이 지정한 {provider}는 자동 작업에 쓰지 않으므로 그 층의 제공자·모델·노력 수준 설정을 무시합니다.");
    }
    if notice == hive_core::roster::LEGACY_TABLE_NOTICE {
        return "roster.toml이 옛 [gods] 표를 씁니다. [sub_functions]로 읽습니다. 사용자 roster는 `hive update`, 프로젝트 roster는 `hive project sync --target <프로젝트 폴더>`가 이름을 바꿉니다.".to_owned();
    }
    format!("안내(영문 원문): {}", sentence(notice))
}

/// A person said no at the final confirmation: not a failure, and the agent path is not theirs.
fn declined(value: &Value, language: InterfaceLanguage) -> String {
    let mut text = choose(
        language,
        "적용하지 않았습니다. 바뀐 것은 없습니다.",
        "Not applied. Nothing changed.",
    );
    if let Some(terminal) = value["data"]["terminal_next_action"]
        .as_str()
        .filter(|next| !next.is_empty())
    {
        text.push_str(&choose(
            language,
            "
나중에 이어서 하려면: ",
            "
To continue later: ",
        ));
        text.push_str(&readable_command(terminal));
    }
    text
}

/// A pending setup lists the agent path first; a person still sees the terminal resume.
fn terminal_resume(value: &Value, language: InterfaceLanguage) -> String {
    value["data"]["terminal_next_action"]
        .as_str()
        .filter(|next| !next.is_empty())
        .map_or_else(String::new, |terminal| {
            choose(
                language,
                "\n터미널에서 이어가기: ",
                "\nContinue in a terminal: ",
            ) + &readable_command(terminal)
        })
}

fn code_sentence(code: &str) -> Option<(&'static str, &'static str)> {
    CODES
        .iter()
        .find(|(name, _, _)| *name == code)
        .map(|(_, ko, en)| (*ko, *en))
}

/// The option named by the fixed "missing required option", "missing value for", "requires" or
/// "missing --option" shapes.
fn missing_option(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    let after = [
        "missing required option ",
        "missing value for ",
        " requires ",
        "missing ",
        // The Korean words of `crate::bilingual`.
        "필수 옵션 누락: ",
        "값 누락: ",
    ]
    .iter()
    .find_map(|marker| lower.find(marker).map(|at| &message[at + marker.len()..]))?;
    let option = after
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':'))
        .next()?;
    // --output only chooses a machine format; never advise adding it.
    (option.starts_with("--") && option.len() > 2 && option != "--output")
        .then(|| option.to_owned())
}

pub(crate) fn has_hangul(text: &str) -> bool {
    text.chars().any(|c| ('가'..='힣').contains(&c))
}

/// Fixed messages with one exact fix get that command instead of a generic --help pointer.
fn exact_next_step(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    if setup_first(message) {
        Some("hive setup".to_owned())
    } else if lower.contains("installed .hive/config/harness.toml is required")
        || lower.contains("required installed setup answers is missing")
    {
        Some("hive setup --target <project folder>".to_owned())
    } else if lower.contains("installed project harness has applicable upgrades") {
        Some("hive project upgrade --target <project folder> --apply".to_owned())
    } else {
        None
    }
}

/// A first run without global setup should point at `hive setup`, not at --help.
fn setup_first(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("global hive setup is required") || lower.contains(".hive/config/user-setup.yml")
}

/// What a person sees: no JSON pointers, no machine flags, no Windows verbatim path prefix.
fn readable(text: &str) -> String {
    let text = text.replace(r"\\?\", "");
    // Only the two known "see the JSON diagnostic" pointer sentences go; every cause stays.
    let kept: String = text
        .split_inclusive(['.', '!', '?'])
        .filter(|part| {
            !part.contains("JSON diagnostic") && !part.contains("JSON 출력의 diagnostic")
        })
        .collect();
    let kept = kept.trim();
    if kept.is_empty() {
        text.trim().to_owned()
    } else {
        kept.to_owned()
    }
}

/// A next-step command a person can type: no machine-format flag.
fn readable_command(text: &str) -> String {
    readable(&text.replace(" --output json", ""))
}

fn next_ko(next: &str) -> String {
    let readable = readable_command(next);
    let next = readable.as_str();
    if next.starts_with("hive ") {
        return format!("다음 명령으로 이어가세요: {next}");
    }
    if has_hangul(next) {
        return next.into();
    }
    if let Some(korean) = crate::refusal_next::korean(next) {
        return korean;
    }
    let commands: Vec<_> = next
        .split('`')
        .enumerate()
        .filter_map(|(i, text)| (i % 2 == 1 && text.starts_with("hive ")).then_some(text))
        .collect();
    if !commands.is_empty() {
        return format!("다음 명령으로 이어가세요: {}", commands.join("; "));
    }
    format!("안내(영문 원문): {}", sentence(next))
}

fn label(key: &str, language: InterfaceLanguage) -> Option<String> {
    let (ko, en) = match key {
        "enabled" => ("사용 여부", "Enabled"),
        "active" => ("실제 동작 여부", "Active"),
        "threshold_enabled" => ("남은 사용량 기준 확인", "Threshold check"),
        // Distinct from the saved switch: whether the threshold is actually being applied now.
        "monitor_enabled" => ("사용량 모니터 적용 중", "Usage monitor applied now"),
        "mode" => ("동작", "Mode"),
        "candidates" => ("대상 후보", "Candidates"),
        "removed" => ("제거한 항목", "Removed items"),
        "skipped" => ("건너뛴 항목", "Skipped items"),
        "preserved" => ("보존한 항목", "Preserved items"),
        "fts" => ("단어 검색 결과", "Keyword search results"),
        "relations" | "related" | "nodes" | "edges" => ("연결된 자료", "Related material"),
        "state" | "status" => ("상태", "State"),
        "count" => ("항목 수", "Items"),
        "remaining_percent" => ("남은 사용량(%)", "Remaining usage (%)"),
        "threshold_remaining_percent" => ("남은 사용량 기준(%)", "Remaining usage threshold (%)"),
        "threshold_used_percent" => (
            "기준이 되는 사용한 양(%)",
            "Used percentage at the threshold (%)",
        ),
        "used_percent" => ("사용한 양(%)", "Used (%)"),
        "backup" | "recovery_backup" | "preinstall_backup" => ("백업 위치", "Backup location"),
        "restore_warning" => ("주의", "Caution"),
        "agent_prompt" => ("AI 에이전트 프롬프트", "AI agent prompt"),
        "current_version" => ("현재 버전", "Current version"),
        "latest_version" => ("최신 버전", "Latest version"),
        "update_available" => ("업데이트 가능", "Update available"),
        "host" | "provider" => ("사용하는 앱", "Host"),
        "role" => ("역할", "Role"),
        "model" => ("모델", "Model"),
        "model_windows" => ("모델별 한도", "Per-model limits"),
        "name" | "title" => ("이름", "Name"),
        "text" | "content" | "body" | "excerpt" | "snippet" => ("내용", "Content"),
        "path" | "relative_path" | "locator" => ("위치", "Location"),
        "reason" | "message" => ("안내", "Information"),
        "decision" => ("판정", "Decision"),
        "version" => ("버전", "Version"),
        "from_version" => ("이전 버전", "Previous version"),
        "to_version" => ("갱신 버전", "Updated version"),
        "previous" | "before" => ("변경 전", "Before"),
        "current" | "after" => ("변경 후", "After"),
        "controller_state" => ("백그라운드 측정 상태", "Background measurement state"),
        "controller_alive" => ("백그라운드 측정 실행 중", "Background measurement running"),
        "monitoring_verified" => ("실제 측정 확인", "Measurement verified"),
        "saved_enabled" | "verified_saved_selection" => {
            ("저장된 사용 선택", "Saved enabled selection")
        }
        "configuration" => ("설정 확인 상태", "Configuration state"),
        "role_id" => ("역할 이름", "Role name"),
        "effort" => ("작업 수준", "Work effort"),
        "category" => ("종류", "Category"),
        "description" => ("설명", "Description"),
        "label" => ("선택지", "Choice"),
        "prompt" => ("질문", "Question"),
        "question" | "questions" | "sections" | "options" | "choices" => {
            ("설정 내용", "Setup details")
        }
        "markdown" => ("본문", "Text"),
        "source_workspace" => ("Hive 소스 폴더", "Hive source workspace"),
        "model_api_client" => ("모델 API 호출", "Model API client"),
        "setup_renderer" => ("설정 도구", "Setup renderer"),
        "project_kind" => ("프로젝트 종류", "Project kind"),
        "total_bytes" | "bytes" => ("크기(바이트)", "Size (bytes)"),
        "reset_at" | "resets_at" => ("초기화 시각", "Reset time"),
        "hits" | "items" | "entries" | "results" | "issues" | "warnings" | "files" | "roles"
        | "roster" | "snapshots" | "windows" | "observation" | "summary" | "profile"
        | "snapshot" | "five_hour" | "weekly" | "page" | "pages" | "categories" | "report"
        | "matches" | "settings_changes" | "stored" => ("확인 내용", "Details"),
        _ => return None,
    };
    Some(choose(language, ko, en))
}

/// Show percentages the way the host's own screen does. Stored and JSON values stay remaining.
fn in_host_direction(value: &Value, inherited_used: bool) -> Value {
    match value {
        Value::Object(fields) => {
            let used = ["host", "host_scope", "provider"]
                .iter()
                .find_map(|key| fields.get(*key).and_then(Value::as_str))
                .map_or(inherited_used, |host| {
                    crate::usage_control::native_usage_direction(host) == "used"
                });
            fields
                .iter()
                .map(|(key, field)| match (used, key.as_str(), field.as_f64()) {
                    (true, "remaining_percent", Some(remaining)) => (
                        "used_percent".to_owned(),
                        Value::from(((100.0 - remaining) * 100.0).round() / 100.0),
                    ),
                    (true, "threshold_remaining_percent", Some(_)) => (
                        "threshold_used_percent".to_owned(),
                        Value::from(100_u64.saturating_sub(field.as_u64().unwrap_or_default())),
                    ),
                    _ => (key.clone(), in_host_direction(field, used)),
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        }
        Value::Array(items) => items
            .iter()
            .map(|item| in_host_direction(item, inherited_used))
            .collect(),
        _ => value.clone(),
    }
}

fn details(value: &Value, language: InterfaceLanguage, output: &mut String, depth: usize) {
    if depth > 8 {
        return;
    }
    match value {
        Value::Object(fields) => {
            let language_key = if language == InterfaceLanguage::Ko {
                "ko"
            } else {
                "en"
            };
            if let Some(text) = fields.get(language_key).and_then(Value::as_str) {
                write!(output, "\n{text}").expect("formatting a String");
                return;
            }
            for (key, value) in fields {
                if matches!(key.as_str(), "roles" | "providers" | "sub_functions") {
                    if let Some(entries) = value.as_object() {
                        for (name, entry) in entries {
                            write!(output, "\n- {name}:").expect("formatting a String");
                            if entry.is_object() {
                                details(entry, language, output, depth + 1);
                            } else {
                                output.push_str(&scalar(entry, language));
                            }
                        }
                        continue;
                    }
                }
                let Some(label) = label(key, language) else {
                    continue;
                };
                match value {
                    Value::Null => {}
                    Value::Array(_) | Value::Object(_) => {
                        // Print a heading only when something readable sits under it.
                        let mut nested = String::new();
                        details(value, language, &mut nested, depth + 1);
                        if !nested.is_empty() {
                            write!(output, "\n{label}:{nested}").expect("formatting a String");
                        }
                    }
                    _ => {
                        write!(output, "\n{label}: {}", field_value(key, value, language))
                            .expect("formatting a String");
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if item.is_object() || item.is_array() {
                    details(item, language, output, depth + 1);
                } else {
                    write!(
                        output,
                        "\n- {}",
                        item.as_str()
                            .map_or_else(|| scalar(item, language), str::to_owned)
                    )
                    .expect("formatting a String");
                }
            }
        }
        _ => {}
    }
}

fn field_value(key: &str, value: &Value, language: InterfaceLanguage) -> String {
    if let ("reset_at" | "resets_at", Some(at)) = (key, value.as_u64()) {
        return crate::usage_control::reset_time(Some(at), language == InterfaceLanguage::Ko);
    }
    if matches!(
        key,
        "text"
            | "content"
            | "body"
            | "excerpt"
            | "snippet"
            | "markdown"
            | "name"
            | "title"
            | "path"
            | "relative_path"
            | "locator"
            | "description"
            | "prompt"
            | "agent_prompt"
            | "label"
    ) {
        if let Some(text) = value.as_str() {
            return text.into();
        }
    }
    scalar(value, language)
}

fn scalar(value: &Value, language: InterfaceLanguage) -> String {
    match value {
        Value::String(text) => match text.as_str() {
            "success" | "complete" | "completed" => choose(language, "완료", text),
            "disabled" | "inactive" => choose(language, "꺼짐", text),
            "enabled" | "active" => choose(language, "켜짐", text),
            "allow" => choose(language, "허용", text),
            "block" | "deny" => choose(language, "차단", text),
            "running" => choose(language, "실행 중", text),
            "stopped" => choose(language, "종료 확인", text),
            "verified" => choose(language, "확인됨", text),
            "unverified" => choose(language, "확인하지 못함", text),
            "not-configured" | "absent" => choose(language, "설정 없음", text),
            "dry-run" => choose(language, "미리보기, 실제 적용 없음", "preview, not applied"),
            "confirm" => choose(language, "확인 후 적용", "confirmed application"),
            "prepared" => choose(language, "준비됨, 실행하지 않음", "prepared, not executed"),
            // Why a project sync waits (`hive.project-sync-skipped`).
            "uncommitted-hive-changes" => choose(
                language,
                "커밋하지 않은 Hive 파일 수정이 있음",
                "uncommitted changes to Hive files",
            ),
            "rebase-or-merge" => choose(
                language,
                "Git 리베이스나 병합이 진행 중",
                "a Git rebase or merge is in progress",
            ),
            "git-unavailable" => choose(language, "Git을 쓸 수 없음", "Git is not available"),
            _ => text.clone(),
        },
        Value::Bool(true) => choose(language, "예", "yes"),
        Value::Bool(false) => choose(language, "아니요", "no"),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn diagnostic(message: &str) {
    OPTIONS.with(|options| {
        if options.borrow().json {
            errln!("error: {message}");
        }
    });
}

pub(crate) fn error(message: &str) -> std::process::ExitCode {
    crate::emit_action_result(&crate::ActionResult {
        schema_version: 1,
        action: "UnknownAction",
        status: "error",
        exit_code: 2,
        code: "hive.invalid-input",
        message: message.into(),
        changed_paths: vec![],
        evidence: vec![],
        next_action: None,
        data: None,
    })
}

pub(crate) fn guidance(lines: &[String]) {
    OPTIONS.with(|options| {
        if !options.borrow().json {
            for line in lines {
                outln!("{line}");
            }
        }
    });
}

pub(crate) fn family() -> String {
    OPTIONS.with(|options| options.borrow().family.clone())
}

pub(crate) fn machine() -> bool {
    OPTIONS.with(|options| options.borrow().json)
}

pub(crate) fn language() -> InterfaceLanguage {
    OPTIONS.with(|options| options.borrow().language)
}

/// Go on in the language the user just chose. The one from the start is that of the settings
/// before this command, which a first setup does not have yet.
pub(crate) fn use_language(language: InterfaceLanguage) {
    OPTIONS.with(|options| options.borrow_mut().language = language);
}

pub(crate) fn emit_version(text: &str) {
    OPTIONS.with(|options| {
        let display = if options.borrow().language == InterfaceLanguage::Ko {
            text.replace("local developer build", "로컬 개발판")
                .replace("developer test build", "개발 시험판")
                .replace("released ", "출시 ")
                .replace("built ", "만든 날짜 ")
        } else {
            text.to_owned()
        };
        outln!("{display}");
    });
}

#[cfg(test)]
mod tests;
