//! OV170-386: the answer of `takeover` tells the commanding session what to do about its title.

use super::super::tests::{code, pid, repo, run_at, Repo, START};
use crate::usage_control::{from_shell, ClaudeShell, TEST_SESSION};
use serde_json::Value;

const TOOL: &str = "mcp__ccd_session_mgmt__set_session_title";

fn takeover(repo: &Repo, host: &str, seen: &str, desktop: bool) -> Value {
    let (pid, home) = (pid(), repo.home.to_str().unwrap().to_owned());
    let shell = ClaudeShell {
        session: Some(TEST_SESSION.to_owned()),
        desktop,
    };
    let taken = from_shell(Some(shell), || {
        run_at(
            "takeover",
            &repo.main,
            &[
                "--host",
                host,
                "--session-id",
                TEST_SESSION,
                "--process-id",
                &pid,
                "--generation",
                seen,
                "--user-root",
                &home,
            ],
            *START,
        )
    });
    assert_eq!(code(&taken), "hive.slot-generation-taken", "{taken}");
    taken
}

fn speak_korean(repo: &Repo) {
    let setup = repo.home.join(".hive/config/user-setup.yml");
    let text = std::fs::read_to_string(&setup).unwrap();
    std::fs::write(
        &setup,
        text.replace("interface_language: en", "interface_language: ko"),
    )
    .unwrap();
}

#[test]
fn the_desktop_app_session_is_told_to_set_its_title_now() {
    for (korean, words) in [
        (false, "set this session's title now"),
        (true, "지금 바로 이 세션의 제목을"),
    ] {
        let repo = repo();
        if korean {
            speak_korean(&repo);
        }
        let taken = takeover(&repo, "claude", "0", true);
        let next = taken["next_action"].as_str().unwrap();
        assert!(next.starts_with(words), "{next}");
        for part in ["`[orchestrator] `", TOOL, "session_id: \"self\""] {
            assert!(next.contains(part), "{next}");
        }
        assert_eq!(taken["data"]["session_title"]["step"], "set-now");
        assert_eq!(taken["data"]["session_title"]["note"], next);
    }
}

#[test]
fn the_title_step_comes_before_the_carried_over_reservations() {
    for (korean, carried) in [
        (false, "record the carried-over worktrees"),
        (true, "이어받은 작업 폴더를 지우기 전에"),
    ] {
        let repo = repo();
        if korean {
            speak_korean(&repo);
        }
        takeover(&repo, "claude", "0", true);
        let claimed = repo.claim(1, "t-1");
        assert_eq!(code(&claimed), "hive.slot-claimed", "{claimed}");
        let taken = takeover(&repo, "claude", "1", true);
        let next = taken["next_action"].as_str().unwrap();
        assert!(
            next.find(TOOL).unwrap() < next.find(carried).unwrap(),
            "{next}"
        );
        assert_eq!(next.contains("carried-over"), !korean, "{next}");
    }
}

/// Only the desktop app gets a step; the others get a plain "nothing to do", with no tool name.
#[test]
fn a_terminal_codex_and_antigravity_have_nothing_to_do() {
    for korean in [false, true] {
        for (host, desktop, words) in [
            (
                "claude",
                false,
                ["In a terminal the Hive plugin", "Hive 플러그인이"],
            ),
            // A shell inherited from the desktop app does not make another host one.
            (
                "codex",
                true,
                ["shows no `[orchestrator]` mark", "표시가 붙지 않음"],
            ),
            (
                "antigravity",
                true,
                ["shows no `[orchestrator]` mark", "표시가 붙지 않음"],
            ),
        ] {
            let repo = repo();
            if korean {
                speak_korean(&repo);
            }
            let taken = takeover(&repo, host, "0", desktop);
            assert!(taken["next_action"].is_null(), "{taken}");
            let title = &taken["data"]["session_title"];
            assert_eq!(title["step"], "none");
            let note = title["note"].as_str().unwrap();
            assert!(note.contains(words[usize::from(korean)]), "{note}");
            assert!(!note.contains(TOOL), "{note}");
        }
    }
}
