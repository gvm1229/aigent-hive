#[derive(Clone, Copy)]
pub(crate) enum UserDirectiveLanguage {
    En,
    Ko,
}

pub(crate) fn work_completion_block(language: UserDirectiveLanguage) -> &'static str {
    work_completion_block_with_notice_alerts(language, false)
}

pub(crate) fn work_completion_block_with_notice_alerts(
    language: UserDirectiveLanguage,
    use_notice_alerts: bool,
) -> &'static str {
    match (language, use_notice_alerts) {
        (UserDirectiveLanguage::En, false) => {
            "- Continue `all todos`, `until completion`, `do not stop`, and equivalent requests while any scoped action is agent-owned; a progress report is not closure.\n\
- Before a whole Goal or task becomes `blocked`, require no independent agent-owned criterion and continue around partial host, fixture, test, stale-reference, or evidence failures.\n\
- Abort continued work only for an exact user-owned manual blocker, a required Codex restart, a usage halt, or completed criteria; user cancel or interrupt takes priority.\n\
- Observed quota exhaustion takes priority over closure and memory gates: no further tools for checkpoints, knowledge, lint, Git, cleanup, or handoff. Give only a short halt notice; defer these operations until a new request receives fresh allowed usage.\n\
- Classify remaining work as `agent-owned`, `awaiting-user-authority`, `awaiting-external-evidence`, or `blocked`, and finish every safe agent-owned action before handoff.\n\
- Every release request defaults to implementation, verification, or a numbered public test. Stable tag, protected-branch integration, publication, and installation require current version-specific user approval.\n\
- For every passed, failed, skipped, deferred, unverified, or unsupported result, state the scope, exact reason, actual host or platform execution, proven range, and unproven range.\n\
- After a Hive write command, put its sub-function notice in the final response unchanged as Markdown, never inside a code block: paste the JSON `notice_markdown` value as is. With only the human output or `notice`, keep every word and use the same shape, each part separated by a blank line: a `---` line; for a sub-function, the call as a level-one heading (`# Apollon called`), then its role line as a quote (`> Saves, searches and maintains Hive knowledge and moves it to another computer.`), then the rest of the first line as a level-two heading (`## record knowledge: 3`); for Hive itself, one line with the call in bold (`**Hive called** · …`); item lines as a list; the result line as its own paragraph; a `---` line. Never shorten it to a count such as \"recorded 3 facts\".\n\
- Ask every question that needs the user's decision as a choice question, never as a list the user must answer in writing: use the host's question tool when available (Claude Code `AskUserQuestion`, Codex `request_user_input`), otherwise numbered options. Give two to four options, the recommended one first and marked; the user may still type their own answer.\n"
        }
        (UserDirectiveLanguage::En, true) => {
            "- Continue `all todos`, `until completion`, `do not stop`, and equivalent requests while any scoped action is agent-owned; a progress report is not closure.\n\
- Before a whole Goal or task becomes `blocked`, require no independent agent-owned criterion and continue around partial host, fixture, test, stale-reference, or evidence failures.\n\
- Abort continued work only for an exact user-owned manual blocker, a required Codex restart, a usage halt, or completed criteria; user cancel or interrupt takes priority.\n\
- Observed quota exhaustion takes priority over closure and memory gates: no further tools for checkpoints, knowledge, lint, Git, cleanup, or handoff. Give only a short halt notice; defer these operations until a new request receives fresh allowed usage.\n\
- Classify remaining work as `agent-owned`, `awaiting-user-authority`, `awaiting-external-evidence`, or `blocked`, and finish every safe agent-owned action before handoff.\n\
- Every release request defaults to implementation, verification, or a numbered public test. Stable tag, protected-branch integration, publication, and installation require current version-specific user approval.\n\
- For every passed, failed, skipped, deferred, unverified, or unsupported result, state the scope, exact reason, actual host or platform execution, proven range, and unproven range.\n\
- After a Hive write command, put its sub-function notice in the final response unchanged as a GitHub-style Markdown alert box, never inside a code block: paste the JSON `notice_alert_markdown` value as is (if absent, wrap `notice_markdown` in a GitHub-style alert such as `> [!NOTE]`). With only the human output or `notice`, keep every word and use the same shape with `>` blank lines: start with `> [!NOTE]` (`[!CAUTION]` for cleanup or failures, `[!WARNING]` for setup/update or skipped warnings, `[!IMPORTANT]` for planning/implementation/design, `[!TIP]` for research/writing); for a sub-function, the call as a level-one heading (`> # Apollon called`), then its role line as a nested quote (`> > Saves, searches and maintains Hive knowledge and moves it to another computer.`), then the rest of the first line as a level-two heading (`> ## record knowledge: 3`); for Hive itself, one line with the call in bold (`> **Hive called** · …`); item lines as a list (`> - …`); the result line as its own paragraph (`> Result: …`). Never shorten it to a count such as \"recorded 3 facts\".\n\
- Ask every question that needs the user's decision as a choice question, never as a list the user must answer in writing: use the host's question tool when available (Claude Code `AskUserQuestion`, Codex `request_user_input`), otherwise numbered options. Give two to four options, the recommended one first and marked; the user may still type their own answer.\n"
        }
        (UserDirectiveLanguage::Ko, false) => {
            "- `all todos`, `until completion`, `do not stop` 또는 같은 요청: Agent 소유 작업 잔존 시 계속 진행. 진행 보고를 closure로 사용 금지.\n\
- 전체 Goal·task의 `blocked` 전 독립 Agent 소유 criterion `0건` 확인. 일부 host·fixture·시험·stale reference·증거 결손 우회 뒤 나머지 지속.\n\
- 중단 허용: 사용자 수동 해결 blocker, Codex restart, 사용량 보호 차단, 모든 criterion 완료. 사용자 cancel·interrupt 우선.\n\
- 할당량 소진 확인은 종료 정리·지식 기록보다 우선. 이후 체크포인트·지식 저장·검사·Git·정리·인계 도구 호출 금지, 짧은 중단 안내만 허용. 새 요청의 정상 사용량 확인 뒤 해당 작업 재개.\n\
- 남은 작업 분류: `agent-owned|awaiting-user-authority|awaiting-external-evidence|blocked`. 인계 전 안전한 Agent 소유 작업 완료.\n\
- 모든 출시 요청의 기본값: 구현·검증·번호 공개 시험판. Stable tag·protected branch 통합·게시·설치: 현재 version별 사용자 명시 승인 필수.\n\
- 통과·실패·건너뜀·연기·미검증·미지원 결과: 범위·정확한 이유·실행 host·운영체제·증명 범위·미증명 범위 명시.\n\
- Hive 쓰기 명령 뒤 최종 응답에 하위 기능 호출 안내를 고치지 않고 코드 블록 없이 Markdown으로 포함: JSON `notice_markdown` 값을 그대로 붙임. 사람용 출력이나 `notice`만 있으면 낱말은 그대로 두고 같은 모양을 빈 줄로 나눠 사용: `---` 줄, 하위 기능은 호출을 1단계 제목(`# Apollon 호출`)·역할 줄을 인용(`> Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전`)·첫 줄 나머지를 2단계 제목(`## 지식 기록 3개`)으로, Hive 자신은 굵은 호출 한 줄(`**Hive 호출** · …`), 항목 줄은 목록, 결과 줄은 따로 한 문단, `---` 줄. \"지식 3개를 기록함\"처럼 개수만 말하기 금지.\n\
- 사용자 결정이 필요한 질문은 글로 답해야 하는 목록이 아닌 선택형 질문으로 제시: 호스트 질문 도구(Claude Code `AskUserQuestion`, Codex `request_user_input`) 우선, 없으면 번호 선택지. 선택지 2–4개, 권장안을 첫째에 표시. 사용자의 직접 입력 답도 허용.\n"
        }
        (UserDirectiveLanguage::Ko, true) => {
            "- `all todos`, `until completion`, `do not stop` 또는 같은 요청: Agent 소유 작업 잔존 시 계속 진행. 진행 보고를 closure로 사용 금지.\n\
- 전체 Goal·task의 `blocked` 전 독립 Agent 소유 criterion `0건` 확인. 일부 host·fixture·시험·stale reference·증거 결손 우회 뒤 나머지 지속.\n\
- 중단 허용: 사용자 수동 해결 blocker, Codex restart, 사용량 보호 차단, 모든 criterion 완료. 사용자 cancel·interrupt 우선.\n\
- 할당량 소진 확인은 종료 정리·지식 기록보다 우선. 이후 체크포인트·지식 저장·검사·Git·정리·인계 도구 호출 금지, 짧은 중단 안내만 허용. 새 요청의 정상 사용량 확인 뒤 해당 작업 재개.\n\
- 남은 작업 분류: `agent-owned|awaiting-user-authority|awaiting-external-evidence|blocked`. 인계 전 안전한 Agent 소유 작업 완료.\n\
- 모든 출시 요청의 기본값: 구현·검증·번호 공개 시험판. Stable tag·protected branch 통합·게시·설치: 현재 version별 사용자 명시 승인 필수.\n\
- 통과·실패·건너뜀·연기·미검증·미지원 결과: 범위·정확한 이유·실행 host·운영체제·증명 범위·미증명 범위 명시.\n\
- Hive 쓰기 명령 뒤 최종 응답에 하위 기능 호출 안내를 고치지 않고 코드 블록 없이 GitHub 스타일 Markdown 알림 상자로 포함: JSON `notice_alert_markdown` 값을 그대로 붙임(없으면 `notice_markdown`을 `> [!NOTE]` 등 알림 상자로 감싸 사용). 사람용 출력이나 `notice`만 있으면 낱말은 그대로 두고 같은 모양을 `>` 빈 줄로 나눠 사용: 첫 줄 `> [!NOTE]`(정리·실패는 `[!CAUTION]`, 설정·갱신·건너뜀 경고는 `[!WARNING]`, 계획·구현·디자인은 `[!IMPORTANT]`, 조사·글쓰기는 `[!TIP]`), 하위 기능은 호출을 1단계 제목(`> # Apollon 호출`)·역할 줄을 중첩 인용(`> > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전`)·첫 줄 나머지를 2단계 제목(`> ## 지식 기록 3개`)으로, Hive 자신은 굵은 호출 한 줄(`> **Hive 호출** · …`), 항목 줄은 목록(`> - …`), 결과 줄은 따로 한 문단(`> 결과: …`). \"지식 3개를 기록함\"처럼 개수만 말하기 금지.\n\
- 사용자 결정이 필요한 질문은 글로 답해야 하는 목록이 아닌 선택형 질문으로 제시: 호스트 질문 도구(Claude Code `AskUserQuestion`, Codex `request_user_input`) 우선, 없으면 번호 선택지. 선택지 2–4개, 권장안을 첫째에 표시. 사용자의 직접 입력 답도 허용.\n"
        }
    }
}

/// After a Hive update, the agent reads and follows the shipped migration guide (OV170-052).
pub(crate) fn migration_block(language: UserDirectiveLanguage) -> &'static str {
    match language {
        UserDirectiveLanguage::En => {
            "- After Hive is updated, or when a Hive result names `hive migration guide`, run `hive migration guide --from <old-version>` and follow it before other Hive work. Never hand-edit `.hive/project.lock`, never delete `.hive/project.toml`, and stop and ask the user at every approval point; never supply `--approve-protected` or a `--confirm` digest yourself.\n"
        }
        UserDirectiveLanguage::Ko => {
            "- Hive 갱신 뒤나 Hive 결과가 `hive migration guide`를 가리킬 때 다른 Hive 작업 전에 `hive migration guide --from <이전-버전>`을 실행하고 안내 순서 준수. `.hive/project.lock` 직접 수정·`.hive/project.toml` 삭제 금지. 모든 승인 지점에서 멈추고 사용자에게 질문하며 `--approve-protected`·`--confirm` 지문을 직접 넣는 행동 금지.\n"
        }
    }
}

/// Session workspace folder rules (0.17.0, OV170-047), rendered into every host's user block.
/// `hooked` is true for Claude Code, whose Hive plugin hooks enforce rule 1; other hosts rely
/// on this text alone.
pub(crate) fn workspace_block(language: UserDirectiveLanguage, hooked: bool) -> String {
    let (rules, host) = match language {
        UserDirectiveLanguage::En => (
            "- Session workspace folder, rule 1: when a session starts in the user home folder itself (Windows `C:\\Users\\<name>`, macOS `/Users/<name>`), do not ask. Create `~/hive-workspace/<YYYY-MM-DD>-<short-name>/` for the task and keep every new file and folder there. Editing existing files, dot-prefixed tool settings (such as `~/.gitconfig` or `~/.claude/`) and `~/hive-backups/` stay allowed; only new items directly under the home folder are refused. A subfolder of the home folder, such as `Documents`, follows rule 2.\n\
- Session workspace folder, rule 2: in any other folder, before the first file is created in the first Hive session there, ask the user once whether to use a dedicated workspace folder `<folder>/hive-workspace/` or to work in the folder directly. Save the answer with `hive workspace set --target <folder> workspace|direct|project` and never ask again for that folder; check it with `hive workspace show --target <folder>`. During `autonomous-workflow` with no answer, continue as `direct` and add the question to the final list.\n\
- A folder with `.hive/` or the Hive source marker `hive-source.json` in it or above it (not counting the home folder's own `~/.hive/`), or a folder the user calls a project, is a project: never ask, never nest a workspace folder, and work in place. Save a folder the user calls a project as `project`. With `workspace`, put results, scratch files and reports in the workspace folder and edit the folder's existing files and sources where they are. In a Git repository Hive excludes the workspace folder in `.git/info/exclude`; never edit `.gitignore` for it.\n",
            if hooked {
                "- In Claude Code the Hive plugin hook refuses new items directly under the home folder in a rule 1 session, adds the rule 2 question at session start, and lists new items at the end of a turn so you can ask whether to move them. Never move or delete them without the user's answer.\n"
            } else {
                "- On this host Hive hooks for these rules are unverified: follow them from this instruction alone. Never move or delete items without the user's answer.\n"
            },
        ),
        UserDirectiveLanguage::Ko => (
            "- 세션 작업 폴더 규칙 1: 세션 시작 폴더가 사용자 폴더 그 자체(Windows `C:\\Users\\<name>`, macOS `/Users/<name>`)이면 질문 없이 `~/hive-workspace/<YYYY-MM-DD>-<짧은-이름>/` 작업 폴더를 만들고 새 파일·폴더는 모두 그 안에 생성. 기존 파일 수정, 점으로 시작하는 도구 설정 경로(`~/.gitconfig`, `~/.claude/` 등), `~/hive-backups/`는 허용. 사용자 폴더 바로 아래의 새 항목만 차단. `Documents` 같은 사용자 폴더의 하위 폴더는 규칙 2 대상.\n\
- 세션 작업 폴더 규칙 2: 그 밖의 모든 폴더에서는 그 폴더의 첫 Hive 세션에서 첫 파일 생성 전 전용 작업 폴더 `<폴더>/hive-workspace/` 사용 여부와 그 폴더에서 바로 작업할지를 한 번 질문. 답은 `hive workspace set --target <폴더> workspace|direct|project`로 저장하고 같은 폴더 재질문 금지. 확인은 `hive workspace show --target <폴더>`. `autonomous-workflow` 진행 중 답이 없으면 임시로 `direct`로 진행하고 질문은 마지막 목록에 포함.\n\
- 폴더나 그 상위 폴더(사용자 폴더 자체의 `~/.hive/` 제외)에 `.hive/` 또는 Hive 소스 표시 파일 `hive-source.json`이 있거나 사용자가 프로젝트라고 말한 폴더는 프로젝트: 질문·작업 폴더 중첩 생성 없이 그 폴더에서 바로 작업. 사용자가 프로젝트라고 말한 폴더는 `project`로 저장. `workspace`를 고른 폴더는 결과물·임시 파일·보고서를 작업 폴더에, 그 폴더의 기존 파일·소스는 원래 위치에서 수정. Git 저장소에서는 Hive가 `.git/info/exclude`로 작업 폴더를 제외하며 이를 위한 `.gitignore` 수정 금지.\n",
            if hooked {
                "- Claude Code에서는 Hive 플러그인 훅이 규칙 1 세션의 사용자 폴더 바로 아래 새 항목을 거부하고, 세션 시작 때 규칙 2 질문을 안내하며, 턴 끝에 새 항목을 알려 옮길지 질문하게 함. 사용자 답 없이 이동·삭제 금지.\n"
            } else {
                "- 이 호스트의 Hive 훅 지원은 미검증: 이 지침만으로 두 규칙 준수. 사용자 답 없이 항목 이동·삭제 금지.\n"
            },
        ),
    };
    format!("{rules}{host}")
}

#[cfg(test)]
mod tests {
    use super::{
        migration_block, work_completion_block, work_completion_block_with_notice_alerts,
        UserDirectiveLanguage,
    };

    #[test]
    fn bilingual_blocks_preserve_the_same_boundaries() {
        for block in [
            work_completion_block(UserDirectiveLanguage::En),
            work_completion_block(UserDirectiveLanguage::Ko),
            work_completion_block_with_notice_alerts(UserDirectiveLanguage::En, true),
            work_completion_block_with_notice_alerts(UserDirectiveLanguage::Ko, true),
        ] {
            assert!(block.contains("agent-owned") || block.contains("Agent 소유"));
            assert!(block.contains("blocked"));
            assert!(block.contains("Codex restart"));
            assert!(block.contains("cancel"));
            assert!(block.contains("Stable tag"));
            assert!(block.contains("failed") || block.contains("실패"));
            assert!(block.contains("`notice`"));
        }
        for block in [
            work_completion_block_with_notice_alerts(UserDirectiveLanguage::En, true),
            work_completion_block_with_notice_alerts(UserDirectiveLanguage::Ko, true),
        ] {
            assert!(block.contains("`notice_alert_markdown`"));
            assert!(block.contains("> [!NOTE]"));
        }
        for block in [
            migration_block(UserDirectiveLanguage::En),
            migration_block(UserDirectiveLanguage::Ko),
        ] {
            assert!(block.contains("hive migration guide --from"));
            assert!(block.contains("`.hive/project.lock`"));
            assert!(block.contains("--approve-protected"));
        }
    }
}
