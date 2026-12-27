use super::*;
use serde_json::json;

/// OV170-384: a reset time in the data is a local time for a person; the data keeps its number.
#[test]
fn a_reset_time_in_the_details_is_local() {
    let value = json!({"action":"Unlisted","status":"success","exit_code":0,
        "data":{"windows":[{"resets_at":1_798_351_200_u64}]}});
    for (language, shown) in [
        (
            InterfaceLanguage::Ko,
            "초기화 시각: 2026-12-27 15:00 (UTC+09:00)",
        ),
        (
            InterfaceLanguage::En,
            "Reset time: 2026-12-27 15:00 (UTC+09:00)",
        ),
    ] {
        let text = render(&value, language, "usage");
        assert!(text.contains(shown), "{text}");
    }
}

#[test]
fn bilingual_action_family_snapshots() {
    let mut snapshot = String::new();
    for (action, _, _) in ACTIONS {
        let value = json!({"action":action,"status":"success","exit_code":0});
        write!(
            snapshot,
            "{action}\nko: {}\nen: {}\n\n",
            render(&value, InterfaceLanguage::Ko, action),
            render(&value, InterfaceLanguage::En, action)
        )
        .unwrap();
    }
    snapshot.pop();
    assert_eq!(snapshot, include_str!("actions.snap"));
    for line in snapshot.lines().filter(|line| line.starts_with("ko: ")) {
        assert!(
            line.matches("완료").count() <= 1,
            "repeated outcome word: {line}"
        );
    }
    for (_, _, en) in ACTIONS {
        assert!(
            en.split(' ')
                .all(|word| word.len() < 16 || word.contains('-')),
            "joined identifier in English topic: {en}"
        );
    }
}

#[test]
fn internal_component_tags_stay_out_of_human_text_but_remain_in_the_receipt() {
    let value = json!({"action":"ReportStorage","status":"success","exit_code":0,
        "message":"[Hades] Hive storage measured without changes"});
    let english = render(&value, InterfaceLanguage::En, "storage");
    assert!(english.starts_with("Success. Hive storage measured without changes."));
    assert!(!english.contains("[Hades]"));
    let korean = render(&value, InterfaceLanguage::Ko, "storage");
    assert!(
        korean.starts_with(
            "저장 공간 사용량 확인 완료.
안내(영문 원문): Hive storage measured"
        ),
        "{korean}"
    );
    assert!(!korean.contains("[Hades]"));
    assert_eq!(
        value["message"],
        "[Hades] Hive storage measured without changes"
    );
}

/// OV170-393: the old program file is part of the storage a person asks about.
#[test]
fn storage_lists_the_old_program_that_still_runs() {
    let value = json!({"action":"ReportStorage","status":"success","exit_code":0,"message":"x",
        "data":{"total_bytes":1,"categories":[],"cleanup_candidates":[],"pending":[
            {"path":"C:/p/bin/old","kind":"retired program image","bytes":53_182_976,"running":true},
            {"path":"C:/p/other","kind":"staged program"}]}});
    let korean = render(&value, InterfaceLanguage::Ko, "storage");
    assert!(
        korean.contains("아직 실행 중, 실행이 끝나면 자동으로 삭제 (C:/p/bin/old)"),
        "{korean}"
    );
    let english = render(&value, InterfaceLanguage::En, "storage");
    assert!(
        english.contains("still running, removed automatically once it ends (C:/p/bin/old)"),
        "{english}"
    );
    assert!(!english.contains("C:/p/other"), "{english}");
}

/// OV170-421: an old program that waits for the end of a replacement is shown like any other.
#[test]
fn storage_lists_the_old_program_of_an_unfinished_replacement() {
    let value = json!({"action":"ReportStorage","status":"success","exit_code":0,"message":"x",
        "data":{"total_bytes":1,"categories":[],"cleanup_candidates":[
            {"path":"C:/p/bin/ready","kind":"retired program image","bytes":9}],"pending":[
            {"path":"C:/p/bin/old","kind":"retired program image","bytes":53_182_976,
             "running":false,"update_finishes":true},
            {"path":"C:/p/share/r.json","kind":"retired program image","bytes":400,
             "running":false,"update_finishes":true},
            {"path":"C:/p/bin/copy","kind":"replaced program copy","bytes":53_182_976}]}});
    for (language, waits, copy, record) in [
        (
            InterfaceLanguage::Ko,
            "다음 `hive update`가 마무리한 뒤 삭제 (C:/p/bin/old)",
            "필요 없어지면 자동으로 삭제 (C:/p/bin/copy)",
            "프로그램 교체 기록",
        ),
        (
            InterfaceLanguage::En,
            "the next `hive update` finishes it and removes this (C:/p/bin/old)",
            "removed automatically once none does (C:/p/bin/copy)",
            "Record of a program replacement",
        ),
    ] {
        let text = render(&value, language, "storage");
        for wanted in [waits, copy, record, "C:/p/bin/ready"] {
            assert!(text.contains(wanted), "{wanted}: {text}");
        }
    }
}

/// OV170-373: a setup preview says once where the slot dashboard would go.
#[test]
fn a_setup_preview_names_the_dashboard_channel_once() {
    let note = "자리 현황판은 기본 채널 100000000000000001에 표시";
    let value = json!({"action":"SetupHiveUser","status":"success","exit_code":0,
        "code":"hive.user-setup-dry-run-complete","message":"user setup dry run completed",
        "changed_paths":[],"data":{"discord_dashboard":{"channel_id":"100000000000000001",
            "source":"default","uses_default_channel":true,"note":note}}});
    let screen = render(&value, InterfaceLanguage::Ko, "setup");
    assert_eq!(screen.matches(note).count(), 1, "{screen}");
}

/// OV170-386: a takeover's title note shows once, as the next step or as "nothing to do".
#[test]
fn a_takeover_says_once_what_to_do_about_the_title() {
    let note = "세션 제목 안내";
    for (step, next) in [("set-now", json!(note)), ("none", serde_json::Value::Null)] {
        let value = json!({"action":"SlotTakeover","status":"success","exit_code":0,
            "code":"hive.slot-generation-taken","message":"this session owns generation 1",
            "changed_paths":[],"next_action":next,
            "data":{"session_title":{"step":step,"note":note}}});
        let screen = render(&value, InterfaceLanguage::Ko, "session");
        assert_eq!(screen.matches(note).count(), 1, "{screen}");
    }
}

#[test]
fn threshold_shows_before_after_direction_and_recheck_without_changing_receipt() {
    for (before, after, verb) in [(30, 10, "lowered"), (10, 40, "raised"), (10, 10, "already")] {
        let result = crate::ActionResult {
            schema_version: 1,
            action: "SetUsageThreshold",
            status: "success",
            exit_code: 0,
            code: "hive.usage-global-threshold-updated",
            message: "global usage threshold was updated atomically".into(),
            changed_paths: vec![".hive/config/user-setup.yml".into()],
            evidence: vec![],
            next_action: None,
            data: Some(
                json!({"scope":"global","previous_remaining_percent":before,"threshold_remaining_percent":after,
                "session_recheck_required":before!=after}),
            ),
        };
        let original = serde_json::to_string(&result).unwrap();
        let value = serde_json::to_value(&result).unwrap();
        let en = render(&value, InterfaceLanguage::En, "usage");
        let ko = render(&value, InterfaceLanguage::Ko, "usage");
        assert!(en.contains(verb));
        assert!(ko.contains(&format!("{after}%")));
        assert!(ko.contains("대상: 전역 설정"));
        assert!(en.contains("higher of the global and project thresholds"));
        if before == after {
            assert!(!en.contains("Next:"));
        } else {
            assert!(en.contains(&format!("from {before}% to {after}%")));
            assert!(ko.contains(&format!("{before}%에서 {after}%")));
            assert!(en.contains("Next:"));
        }
        assert_eq!(serde_json::to_string(&result).unwrap(), original);
        assert!(!ko.contains("schema_version"));
    }
}

#[test]
fn errors_explain_missing_input_and_how_to_recover_in_both_languages() {
    let value = json!({"action":"QueryKnowledge","status":"error","exit_code":2,
        "message":"knowledge query requires --target","code":"hive.invalid-input"});
    assert_eq!(render(&value, InterfaceLanguage::Ko, "knowledge"),
        "처리 실패: 지식 검색. 필요한 옵션 --target을(를) 지정하지 않았습니다.\n예시: hive knowledge lint --target .\n다음 단계: --target 값을 넣어 같은 명령을 다시 실행하세요. 사용법은 hive knowledge --help로 볼 수 있습니다.");
    let english = render(&value, InterfaceLanguage::En, "knowledge");
    assert!(english.starts_with("Failed. The required option --target is missing."));
    assert!(english.contains("Next:"));
    let unknown = json!({"action":"UnknownAction","status":"error","exit_code":2,
        "message":"unknown command: example\n\nAigent Hive\nUSAGE: many commands"});
    let output = render(&unknown, InterfaceLanguage::En, "example");
    assert!(!output.contains("USAGE:"));
    assert!(
        output.contains("unknown command: example") || output.contains("Unknown command: example")
    );
}

#[test]
fn human_search_and_preview_show_content_and_preserve_safety_state() {
    let value = json!({"action":"QueryKnowledge","status":"success","exit_code":0,"next_action":"hive knowledge read --target . --page-id example --output json",
        "data":{"count":1,"hits":[{"title":"A useful fact","path":"facts/a.md","snippet":"Keep the original file."}],
        "enabled":false,"state":"prepared","internal_digest":"sha256:private"}});
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let output = render(&value, language, "knowledge");
        assert!(output.contains("A useful fact"));
        assert!(output.contains("facts/a.md"));
        assert!(output.contains("Keep the original file."));
        assert!(!output.contains("private"));
        assert!(!output.contains(" --output json"));
        assert!(!output.contains('{'));
    }
}

#[test]
fn question_descriptions_show_the_selected_language_and_choices() {
    let value = json!({"action":"DescribeHiveSetupQuestion","status":"success","exit_code":0,
        "data":{"questions":[{"question":{"prompt":{"en":"Choose your language", "ko":"사용할 언어 선택"},
            "options":[{"label":{"en":"Korean", "ko":"한국어"}},{"label":{"en":"English", "ko":"영어"}}]}}]}});
    let korean = render(&value, InterfaceLanguage::Ko, "setup");
    let english = render(&value, InterfaceLanguage::En, "setup");
    assert!(korean.contains("사용할 언어 선택"));
    assert!(korean.contains("한국어"));
    assert!(!korean.contains("Choose your language"));
    assert!(english.contains("Choose your language"));
    assert!(english.contains("Korean"));
    assert!(!english.contains("사용할 언어 선택"));
}

#[test]
fn storage_preview_and_session_changes_report_outcomes_without_rewriting_user_text() {
    let preview = json!({"action":"PruneStorage","status":"success","exit_code":0,
        "data":{"mode":"dry-run","report":{"candidates":[{"path":"active","bytes":12}],"removed":[],"skipped":[]}}});
    let output = render(&preview, InterfaceLanguage::Ko, "prune");
    assert!(output.contains("삭제 예정 파일"));
    assert!(output.contains("위치: active"));
    assert!(output.contains("--confirm"));
    let session = json!({"action":"ControlUsageSession","status":"success","exit_code":0,
        "data":{"threshold_enabled":false,"session_recheck_required":true}});
    let output = render(&session, InterfaceLanguage::Ko, "usage");
    assert!(output.contains("남은 사용량 기준 확인: 아니요"));
    assert!(output.contains("다음 단계:"));
    let page = json!({"action":"ReadKnowledge","status":"success","exit_code":0,"data":{"body":"prepared"}});
    assert!(render(&page, InterfaceLanguage::Ko, "knowledge").contains("내용: prepared"));
}

#[test]
fn private_worker_wire_protocol_is_not_changed_by_the_user_display_default() {
    let previous = OPTIONS.with(|options| options.borrow().clone());
    let root = crate::test_tempdir();
    let path = root.path().to_str().unwrap();
    for command in [
        "__setup-apply-worker",
        "__complete-user-update",
        "__direct-install-scope",
    ] {
        configure(&[command, "--user-root", path].map(str::to_owned));
        assert!(machine());
    }
    configure(&["usage", "show", "--user-root", path].map(str::to_owned));
    assert!(!machine());
    configure(&["usage", "show", "--user-root", path, "--output", "json"].map(str::to_owned));
    assert!(machine());
    OPTIONS.with(|options| *options.borrow_mut() = previous);
}

#[test]
fn failures_show_the_real_cause_and_never_point_people_at_json() {
    for message in [
        "consumer target is a Hive source workspace",
        "Settings differ. JSON diagnostic contains the original cause.",
        "account digest mismatch for the selected account",
        "orchestration is disabled in this build",
    ] {
        let value = json!({"action":"UnknownAction","status":"error","exit_code":2,
            "message":message,"code":"hive.invalid-input"});
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let text = render(&value, language, "example");
            // Real causes stay; only "see the JSON" pointers go.
            assert!(!text.contains("JSON diagnostic"), "{text}");
            assert!(!text.contains("--output json에서"), "{text}");
        }
        let korean = render(&value, InterfaceLanguage::Ko, "example");
        // No Korean cause guessed from English words: the real sentence is shown and labelled.
        assert!(
            korean.contains("원인(영문 원문)") || korean.contains("필요한 옵션"),
            "{korean}"
        );
        assert_eq!(value["message"], message);
    }
}

#[test]
fn coded_results_state_the_real_outcome_in_both_languages() {
    let disabled = json!({"action":"CheckHiveUpdate","status":"success","exit_code":0,
        "code":"hive.update-check-disabled","message":"daily update checking is disabled"});
    let korean = render(&disabled, InterfaceLanguage::Ko, "update");
    assert!(
        korean.starts_with("매일 새 버전 확인이 꺼져 있어 확인하지 않았습니다."),
        "{korean}"
    );
    assert!(!korean.contains("새 버전 확인 완료"));
    assert!(render(&disabled, InterfaceLanguage::En, "update")
        .starts_with("Success. Daily update checking is turned off"));
    let blocked = json!({"action":"CheckSession","status":"blocked","exit_code":3,
        "code":"hive.session-coordination-blocked","message":"live session other-1 reserves AGENTS.md"});
    let korean = render(&blocked, InterfaceLanguage::Ko, "session");
    assert!(
        korean.contains("다른 세션이 같은 파일을 예약해 두어"),
        "{korean}"
    );
    assert!(korean.contains("other-1 reserves AGENTS.md"), "{korean}");
    let setup = json!({"action":"SetupHarness","status":"conflict","exit_code":3,
        "code":"hive.user-setup-conflict",
        "message":"Settings or progress differ from the expected state. JSON diagnostic contains the original cause.",
        "next_action":r"hive setup --target '\\?\C:\work\p' --resume",
        "data":{"diagnostic":{"original_message":"installed user setup is invalid"}}});
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let text = render(&setup, language, "setup");
        assert!(
            text.to_lowercase()
                .contains("installed user setup is invalid"),
            "{text}"
        );
        assert!(!text.contains("JSON"), "{text}");
        assert!(!text.contains(r"\\?\"), "{text}");
        assert!(text.contains(r"'C:\work\p'"), "{text}");
    }
}

#[test]
fn global_setup_errors_point_at_hive_setup() {
    let value = json!({"action":"QueryKnowledge","status":"error","exit_code":3,
        "message":"Global Hive setup is required before this command"});
    assert!(render(&value, InterfaceLanguage::En, "knowledge").ends_with("Next: hive setup"));
    assert!(render(&value, InterfaceLanguage::Ko, "knowledge").contains("hive setup"));
}

#[test]
fn graph_and_search_candidates_are_visible_without_implying_file_removal() {
    let value = json!({"action":"QueryKnowledge","status":"success","exit_code":0,
        "data":{"fts":{"hits":[{"title":"A graph hit","path":"facts/active.md"}]},
            "candidates":[{"title":"A semantic candidate"}]}});
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let text = render(&value, language, "knowledge");
        assert!(text.contains("A graph hit"));
        assert!(text.contains("A semantic candidate"));
        assert!(!text.contains("삭제"));
        assert!(!text.contains("removal"));
    }
}

#[test]
fn scans_and_validations_list_planned_not_changed_files() {
    for (action, code) in [
        ("ScanProjectUpgrade", "hive.project-upgrade-available"),
        ("ValidateProjectUpgrade", "hive.project-upgrade-planned"),
        ("UpdateProjectHarness", "hive.project-upgrade-planned"),
    ] {
        let value = json!({"action":action,"status":"success","exit_code":0,"code":code,
            "changed_paths":[".hive/config/project-overrides.json"]});
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let text = render(&value, language, "project");
            assert!(
                !text.contains("바뀐 파일") && !text.contains("Changed files"),
                "{text}"
            );
            assert!(text.contains("변경 예정 파일") || text.contains("Planned file changes"));
        }
    }
    let applied = json!({"action":"UpdateProjectHarness","status":"success","exit_code":0,
        "code":"hive.project-upgrade-complete","changed_paths":["AGENTS.md"]});
    assert!(render(&applied, InterfaceLanguage::En, "project").contains("Changed files"));
}

#[test]
fn host_protocol_commands_are_always_machine_output() {
    let previous = OPTIONS.with(|options| options.borrow().clone());
    for command in [
        &["hook", "--event", "Stop"][..],
        &["policy", "hook", "--event", "Stop"],
        &["usage", "capture", "--host", "claude"],
        &["discord", "inbound"],
    ] {
        configure(&command.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert!(machine(), "{command:?}");
    }
    OPTIONS.with(|options| *options.borrow_mut() = previous);
}

#[test]
fn code_sentences_only_cover_single_cause_codes() {
    // These codes come from generic error mappings with many different causes.
    for shared in [
        "hive.update-compatibility-blocked",
        "hive.update-conflict",
        "hive.update-release-verification-failed",
        "hive.usage-control-blocked",
        "hive.usage-control-conflict",
        "hive.invalid-input",
        "hive.internal-error",
    ] {
        assert!(code_sentence(shared).is_none(), "{shared}");
    }
    let value = json!({"action":"SetUsageThreshold","status":"blocked","exit_code":3,
        "code":"hive.usage-control-blocked","message":"installed .hive/config/harness.toml is required"});
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let text = render(&value, language, "usage");
        assert!(
            text.to_lowercase().contains("harness.toml is required"),
            "{text}"
        );
        assert!(
            text.contains("hive setup --target <project folder>"),
            "{text}"
        );
    }
}

#[test]
fn a_wrong_output_value_keeps_its_cause() {
    let value = json!({"action":"ReportStorage","status":"error","exit_code":2,
        "code":"hive.storage-input-invalid","message":"--output accepts only json"});
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        assert!(render(&value, language, "storage").contains("--output accepts only json"));
    }
}

#[test]
fn a_declined_setup_is_not_reported_as_a_failure() {
    let declined = json!({"action":"SetupHarness","status":"needs-input","exit_code":2,
        "code":"hive.project-setup-input-pending","message":"Project setup is pending.",
        "next_action":"hive setup --target '/p' --user-root '/u' --show --summary --output json",
        "data":{"declined":true,"terminal_next_action":"hive setup --target '/p' --user-root '/u' --resume"}});
    for (language, expected) in [
        (
            InterfaceLanguage::Ko,
            "적용하지 않았습니다. 바뀐 것은 없습니다.
나중에 이어서 하려면: hive setup --target '/p' --user-root '/u' --resume",
        ),
        (
            InterfaceLanguage::En,
            "Not applied. Nothing changed.
To continue later: hive setup --target '/p' --user-root '/u' --resume",
        ),
    ] {
        assert_eq!(render(&declined, language, "setup"), expected);
    }
    // An update that stopped at its confirmation keeps the update resume path and failure view.
    let mut update = declined.clone();
    update["action"] = json!("UpdateHiveUser");
    assert!(!render(&update, InterfaceLanguage::En, "update").starts_with("Not applied"));
}

#[test]
fn a_pending_setup_shows_the_agent_path_and_the_terminal_resume() {
    let pending = json!({"action":"SetupHarness","status":"needs-input","exit_code":2,
        "code":"hive.project-setup-input-pending","message":"Project setup is pending.",
        "next_action":"hive setup --target '/p' --user-root '/u' --show --summary --output json\nhive setup --target '/p' --user-root '/u' --answers <patch-file> --input-channel agent --dry-run --output json",
        "data":{"terminal_next_action":"hive setup --target '/p' --user-root '/u' --resume"}});
    for (language, label) in [
        (InterfaceLanguage::En, "Continue in a terminal: "),
        (InterfaceLanguage::Ko, "터미널에서 이어가기: "),
    ] {
        let text = render(&pending, language, "setup");
        assert!(text.contains("--show --summary"), "{text}");
        assert!(
            text.contains(&format!(
                "{label}hive setup --target '/p' --user-root '/u' --resume"
            )),
            "{text}"
        );
    }
}

#[test]
fn roster_notices_show_in_dispatch_results_in_both_languages() {
    let notices = json!([
        "roster.toml workspace provider gemini is not used for automated work; using codex instead",
        "roster.toml role hive-reviewer selects antigravity, which is not used for automated work; its provider, model and effort there are ignored",
        format!("ignored [providers.gemini] in roster.toml: {}", hive_core::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL),
    ]);
    let success = json!({"action":"Message","status":"success","exit_code":0,"code":"hive.msg-queued",
        "message":"queued","data":{"messages":[],"roster_notices":notices}});
    let en = render(&success, InterfaceLanguage::En, "msg");
    assert!(en.contains("\nRoster notices:\n- roster.toml workspace provider gemini is not used for automated work; using codex instead"), "{en}");
    let ko = render(&success, InterfaceLanguage::Ko, "msg");
    assert!(ko.contains("\n역할 설정 안내:\n- roster.toml의 기본 제공자 gemini는 자동 작업에 쓰지 않으므로 codex(으)로 대신 실행합니다."), "{ko}");
    assert!(ko.contains("roster.toml의 hive-reviewer 역할이 지정한 antigravity는 자동 작업에 쓰지 않으므로 그 층의 제공자·모델·노력 수준 설정을 무시합니다."), "{ko}");
    assert!(
        ko.contains(hive_core::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL_KO),
        "{ko}"
    );
    assert!(!ko.contains("영문 원문"), "{ko}");
    let failure = json!({"action":"Summon","status":"error","exit_code":2,"code":"hive.summon-refused",
        "message":"missing option --authority-id","data":{"enabled":false,"roster_notices":[notices[0].clone()]}});
    assert!(render(&failure, InterfaceLanguage::En, "summon").contains("Roster notices:"));
    assert!(render(&failure, InterfaceLanguage::Ko, "summon").contains("역할 설정 안내:"));
}

/// A blocked remember whose facts have no project store keeps the Apollon notice in human
/// output too, followed by the failure explanation (PR #235 review).
#[test]
fn blocked_project_facts_keep_the_apollon_notice_in_human_output() {
    for (code, group, ko_heading, en_heading) in [
        (
            "hive.knowledge-needs-directive",
            "directive",
            "지침에 넣어야 함 (기록 안 함)",
            "Needs a directive (not recorded)",
        ),
        (
            "hive.knowledge-no-project-store",
            "no-project-store",
            "프로젝트 저장소 없음 (기록 안 함)",
            "No project store (not recorded)",
        ),
        (
            "hive.knowledge-scope-required",
            "needs-scope",
            "저장 범위 선택 필요 (기록 안 함)",
            "Needs a scope choice (not recorded)",
        ),
        (
            "hive.knowledge-project-unknown",
            "project-not-found",
            "프로젝트를 찾지 못함 (기록 안 함)",
            "Project not found (not recorded)",
        ),
    ] {
        let mut value = json!({"schema_version":1,"action":"RememberKnowledge","status":"blocked",
            "exit_code":3,"code":code,"message":"nothing was recorded","changed_paths":[],
            "evidence":[],"next_action":null,"data":{"recorded":false,"facts":[
                {"kind":"convention","subject":"release/notes","normalized_fact":"first rule",
                 "disposition":"blocked","scope":group}]}});
        assert!(crate::notice::decorate(&mut value, "knowledge"));
        let ko = render(&value, InterfaceLanguage::Ko, "knowledge");
        assert!(ko.starts_with("Apollon 호출 · 지식 기록 1개\n"), "{ko}");
        assert!(
            ko.contains(&format!(
                "\n{ko_heading}\n- [관례] release/notes: first rule\n"
            )),
            "{ko}"
        );
        let en = render(&value, InterfaceLanguage::En, "knowledge");
        assert!(en.starts_with("Apollon called"), "{en}");
        assert!(en.contains(&format!("\n{en_heading}\n")), "{en}");
    }
}

/// A notice that only says "nothing to do" keeps the result's own sentence beside it, so a
/// direct `hive project sync` on an out-of-range project still shows why and the migration
/// guide pointer (OV170-052); a notice listing changed items does not repeat the message.
#[test]
fn nothing_notice_keeps_the_result_message_and_item_notices_do_not_repeat_it() {
    let message = "global Hive 0.17.0 is outside this project's range >=0.16, <0.17; raise [hive] \
                   range in .hive/project.toml to accept it; `hive migration guide` section 4.3 \
                   explains moving this project";
    let mut value = json!({"schema_version":1,"action":"SyncProjectHarness","status":"success",
        "exit_code":0,"code":"hive.project-sync-out-of-range","message":message,
        "changed_paths":[],"evidence":[],"next_action":null,
        "data":{"from_version":"0.16.1","to_version":"0.17.0","range":">=0.16, <0.17",
                "migration_guide":"`hive migration guide` section 4.3"}});
    assert!(crate::notice::decorate(&mut value, "project"));
    assert!(crate::notice::reports_nothing(&value));
    let ko = render(&value, InterfaceLanguage::Ko, "project");
    assert!(ko.contains("맞출 파일 없음"), "{ko}");
    assert!(ko.contains("\n안내(영문 원문): "), "{ko}");
    assert!(ko.contains("`hive migration guide` section 4.3"), "{ko}");
    assert_eq!(
        ko.matches("outside this project's range").count(),
        1,
        "{ko}"
    );
    let en = render(&value, InterfaceLanguage::En, "project");
    assert!(en.contains("project Hive already aligned"), "{en}");
    assert!(en.contains("\nGlobal Hive 0.17.0 is outside"), "{en}");
    assert!(en.contains("`hive migration guide` section 4.3"), "{en}");
    assert_eq!(
        en.matches("outside this project's range").count(),
        1,
        "{en}"
    );

    // A sync that waits says so in plain words, with its reason as words rather than a code.
    let mut value = json!({"schema_version":1,"action":"SyncProjectHarness","status":"success",
        "exit_code":0,"code":"hive.project-sync-skipped",
        "message":"project sync waits for a later session: uncommitted-hive-changes",
        "changed_paths":[],"evidence":[],"next_action":null,
        "data":{"reason":"uncommitted-hive-changes"}});
    assert!(crate::notice::decorate(&mut value, "project"));
    let ko = render(&value, InterfaceLanguage::Ko, "project");
    assert!(
        ko.contains("\n프로젝트 Hive 맞추기를 다음 세션으로 미뤘습니다."),
        "{ko}"
    );
    assert!(
        ko.contains("\n안내: 커밋하지 않은 Hive 파일 수정이 있음"),
        "{ko}"
    );
    assert!(!ko.contains("uncommitted-hive-changes"), "{ko}");
    let en = render(&value, InterfaceLanguage::En, "project");
    assert!(
        en.contains("\nProject sync waits for a later session."),
        "{en}"
    );
    assert!(!en.contains("uncommitted-hive-changes"), "{en}");

    let message = "project Hive matches global Hive 0.17.0";
    let mut value = json!({"schema_version":1,"action":"SyncProjectHarness","status":"success",
        "exit_code":0,"code":"hive.project-synced","message":message,
        "changed_paths":[".hive/project.lock","AGENTS.md"],"evidence":[],"next_action":null,
        "data":{"from_version":"0.16.1","to_version":"0.17.0"}});
    assert!(crate::notice::decorate(&mut value, "project"));
    assert!(!crate::notice::reports_nothing(&value));
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let text = render(&value, language, "project");
        assert!(text.contains("AGENTS.md"), "{text}");
        assert!(!text.contains("matches global Hive"), "{text}");
    }
}

/// OV170-188: `hive storage` shows each drive's free space against the 10% floor.
#[test]
fn storage_shows_free_space_and_the_disk_floor() {
    let value = json!({"action":"ReportStorage","status":"success","exit_code":0,
        "code":"hive.storage-reported","message":"[Hades] Hive storage measured without changes",
        "data":{"total_bytes":0,"categories":[],"disk":{"floor_percent":10,"drives":[
            {"path":"/home/u","available_bytes":5_u64 << 30,"total_bytes":100_u64 << 30,
             "floor_bytes":10_u64 << 30,"free_percent":5,"meets_floor":false},
            {"path":"/work","measured":false,"reason":"no drive"}]}}});
    let english = render(&value, InterfaceLanguage::En, "storage");
    assert!(
        english.contains("Disk (/home/u): 5.0 GB free of 100.0 GB (5%), floor 10.0 GB (10%), below the floor, no new automatic work"),
        "{english}"
    );
    assert!(
        english.contains("Disk (/work): free space could not be measured"),
        "{english}"
    );
    let korean = render(&value, InterfaceLanguage::Ko, "storage");
    assert!(
        korean.contains("디스크(/home/u): 여유 5.0 GB / 전체 100.0 GB (5%), 기준 10.0 GB(10%), 기준 미달, 새 자동 작업 중단"),
        "{korean}"
    );
    assert!(
        korean.contains("디스크(/work): 여유 공간을 측정하지 못해"),
        "{korean}"
    );
}

/// OV170-257: the check and the status show the advice a person can act on.
#[test]
fn usage_results_show_the_recommendation_once() {
    let advice = "5시간 한도가 30%만 남았으니 작은 작업부터 하시는 것이 좋습니다.";
    for (action, code) in [
        ("CheckUsage", "hive.usage-allowed"),
        ("ShowUsageStatus", "hive.usage-status"),
    ] {
        let value = json!({"action":action,"status":"success","exit_code":0,"code":code,
            "message":advice,"data":{"auto_notice":advice}});
        let text = render(&value, InterfaceLanguage::Ko, "usage");
        assert_eq!(text.matches(advice).count(), 1, "{text}");
    }
}
