//! The session-title step in the answer of `takeover` (OV170-386).
//!
//! Every commanding session runs `takeover` first, so its answer says at that moment whether the
//! session still has to mark its own title. Only the Claude desktop app needs the session's help:
//! it writes its own title back over the hook's (`title_hook`, OV170-263), and no hook input
//! carries the app's title, so a later hook could not tell whether the step was done.

use serde_json::{json, Value};

/// What the commanding session does about its title.
pub(super) struct TitleStep {
    /// The session must act now; otherwise there is nothing to do.
    pub(super) act: bool,
    pub(super) note: &'static str,
}

impl TitleStep {
    pub(super) fn json(&self) -> Value {
        json!({
            "step": if self.act { "set-now" } else { "none" },
            "note": self.note,
        })
    }

    /// The takeover's next step: the title first, then `rest`.
    pub(super) fn before(&self, rest: Option<String>) -> Option<String> {
        match (self.act, rest) {
            (false, rest) => rest,
            (true, None) => Some(self.note.to_owned()),
            (true, Some(rest)) => Some(format!("{}. {rest}", self.note)),
        }
    }
}

/// The step for a session of `host`; `desktop_app` is the Claude desktop app.
pub(super) fn step(host: &str, desktop_app: bool, korean: bool) -> TitleStep {
    let act = host == "claude" && desktop_app;
    let note = match (host, act, korean) {
        (_, true, true) => "지금 바로 이 세션의 제목을 `[orchestrator] `로 시작하게 바꾸기(이미 그렇게 시작하면 그대로 두기). Claude 데스크톱 앱에서는 Hive가 제목을 대신 바꾸지 못함. 앱 도구 `mcp__ccd_session_mgmt__set_session_title`을 `session_id: \"self\"`로 호출하고, 도구가 목록에 이름만 있으면 먼저 불러오기. 사용자가 거절하면 다시 시도하지 않기. 도구가 없거나 실패하면 사용자에게 알리기",
        (_, true, false) => "set this session's title now so it starts with `[orchestrator] ` (leave it if it already does). In the Claude desktop app Hive cannot set it for you: call the app's tool `mcp__ccd_session_mgmt__set_session_title` with `session_id: \"self\"`, loading the tool first if only its name is listed. If the user refuses, never retry. If the tool is missing or fails, tell the user",
        ("claude", _, true) => "세션 제목에 할 일 없음. 터미널에서는 요청이 `/aigent-hive:orchestrator`나 `/orchestrator`로 시작했으면 Hive 플러그인이 제목 앞에 `[orchestrator]`를 직접 붙임. 다른 말로 부탁받은 세션에는 붙지 않으며, 사용자만 `/rename`으로 바꿀 수 있음",
        ("claude", _, false) => "nothing to do for the session title. In a terminal the Hive plugin itself puts `[orchestrator]` before it when the request starts with `/aigent-hive:orchestrator` or `/orchestrator`. A session asked in other words is not marked, and only the user can change that with `/rename`",
        (_, _, true) => "세션 제목에 할 일 없음. 이 앱에는 Hive나 세션이 제목을 바꿀 방법이 없어 `[orchestrator]` 표시가 붙지 않음",
        (_, _, false) => "nothing to do for the session title. This app gives neither Hive nor the session a way to set it, so it shows no `[orchestrator]` mark",
    };
    TitleStep { act, note }
}

#[cfg(test)]
#[path = "slot_title_tests.rs"]
mod tests;
