//! Help screens of the commands that had no screen in both languages (OV170-447). Every screen is a
//! `Detailed` one; its syntax lines come from the command's own usage text, so they cannot drift.

use super::{detailed_text, syntax_lines, wrap, Detailed, Row};
use crate::user_setup::InterfaceLanguage;

/// What the English screen is.
enum English {
    /// The `Detailed` screen of the English words.
    Screen,
    /// The command's own English help, which says more than a screen could.
    Own(&'static [&'static str]),
    /// The command already answers in English through its own path.
    Keep,
}

struct Screen {
    /// The command words after `hive`.
    name: &'static str,
    help: Detailed,
    /// Usage texts that hold the syntax lines.
    usage: &'static [&'static str],
    english: English,
}

#[allow(clippy::too_many_arguments)]
const fn screen(
    name: &'static str,
    english: English,
    summary: (&'static str, &'static str),
    about: (&'static str, &'static str),
    required: &'static [Row],
    optional: &'static [Row],
    examples: &'static [&'static str],
    usage: &'static [&'static str],
) -> Screen {
    Screen {
        name,
        help: Detailed {
            title: "",
            summary,
            about,
            required,
            optional,
            exits: &[],
            examples,
        },
        usage,
        english,
    }
}

/// A command that a host app or Hive itself runs.
const fn internal(name: &'static str, usage: &'static [&'static str]) -> Screen {
    screen(
        name,
        English::Screen,
        (
            "Hive가 스스로 부르는 명령",
            "a command Hive calls by itself",
        ),
        (
            "AI 도구의 훅이나 화면 표시가 부르는 명령. 직접 실행할 필요 없음.",
            "Called by the hooks or status line of an AI tool. No need to run it yourself.",
        ),
        &[],
        &[],
        &[],
        usage,
    )
}

const MAIN: &str = crate::USAGE;
const JSON: Row = (
    "--output json",
    "기계용 JSON 출력",
    "Machine-readable JSON output",
);
const USER: Row = (
    "--user-root <폴더>",
    "사용자 폴더 (기본: 홈 폴더)",
    "User folder (default: home)",
);
const USER_NEEDED: Row = ("--user-root <폴더>", "사용자 폴더", "User folder");
const TARGET: Row = ("--target <폴더>", "대상 프로젝트 폴더", "Project folder");
const HOST: Row = (
    "--host <호스트>",
    "codex, claude, antigravity 중 하나",
    "One of codex, claude, antigravity",
);

const POLICY_SYNTAX: &str = "hive policy evaluate --input <json> [--output json]
hive policy hooks preview|apply|remove|status|recover --host codex|claude|antigravity --target <project> [--output json] [--confirm <preview-digest>] [--review-run <id>]
";
const POLICY_HOOK_SYNTAX: &str = "hive policy hook --host codex|claude|antigravity --event PreToolUse|SessionStart|SubagentStart|PreInvocation|Stop --target <dir> --stdin-json [--expected-policy <digest>] [--review-run <id>] [--expected-context <digest>]
";
const POLICY_REVIEW_SYNTAX: &str = "hive run policy-review preview|add --target <dir> --run <id> --evaluation <file> --rule <rule> --class <class> [--confirm <digest>] [--output json]
hive run policy-review list|accept|revise|reject|cancel --target <dir> --run <id> [--candidate <digest> --confirm <book-digest>] [--class <class>] [--output json]
";
const TITLE_HOOK_SYNTAX: &str = "hive session title-hook --stdin-json
";

#[rustfmt::skip]
const SCREENS: &[Screen] = &[
    screen("doctor", English::Screen,
        ("Hive 설치 상태 확인", "check the Hive installation"),
        ("이 컴퓨터의 Hive 설치와 설정 상태 표시. 파일 변경 없음.",
         "Shows the state of Hive and its settings on this computer. Changes nothing."),
        &[], &[JSON], &["hive doctor"], &[MAIN]),
    screen("check-target", English::Screen,
        ("프로젝트 폴더 사용 가능 여부 확인", "check whether a folder can hold a project"),
        ("지정한 폴더를 프로젝트로 쓸 수 있는지 확인. 파일 변경 없음.",
         "Checks whether Hive can use the folder as a project. Changes nothing."),
        &[("<path>", "확인할 폴더", "Folder to check")], &[JSON],
        &["hive check-target ."], &[MAIN]),
    screen("uninstall", English::Screen,
        ("사용자 환경에서 Hive 제거", "remove Hive from your user"),
        ("주의: --confirm은 이 컴퓨터의 Hive 설치를 제거.\n저장한 설정, 지식, 프로젝트 파일은 보존.\n먼저 --dry-run으로 지울 것과 남길 것을 확인.",
         "Warning: --confirm removes the Hive install from this computer.\nSaved settings, knowledge and project files are kept.\nSee what goes and what stays with --dry-run first."),
        &[],
        &[("--dry-run", "지울 것과 남길 것 미리 보기", "Preview what goes and what stays"),
          ("--confirm", "실제 제거", "Remove"),
          ("--resume <operation-id>", "멈춘 제거 이어서 진행 (--user-root 필수)", "Go on with a stopped removal (--user-root)"),
          USER, JSON],
        &["hive uninstall --dry-run"], &[MAIN, crate::user_install::USER_UNINSTALL_USAGE]),
    screen("prune", English::Screen,
        ("Hive의 오래된 파일 미리 보기와 삭제", "preview or remove old Hive files"),
        ("주의: --confirm은 파일을 삭제. 되돌리기 불가.\n쓰지 않는 사용량 모니터 실행 파일과 Hive가 남긴 임시 항목이 대상.\n먼저 --dry-run으로 확인.",
         "Warning: --confirm deletes files and cannot be undone.\nRemoves unused usage monitor programs and temporary items Hive left.\nCheck with --dry-run first."),
        &[("--dry-run|--confirm", "미리 보기 | 삭제", "Preview | delete")], &[USER, JSON],
        &["hive prune --dry-run"], &[crate::storage::STORAGE_USAGE]),
    screen("index", English::Screen,
        ("지식 검색 색인 다시 만들기", "rebuild the knowledge search index"),
        ("Markdown 원본에서 검색 색인을 다시 생성. 지식 원본은 그대로.",
         "Builds the search index again from the Markdown files, which stay as they are."),
        &[("rebuild", "색인 다시 만들기", "Rebuild the index")],
        &[("--user-root <폴더>", "사용자 지식의 색인", "Index of the user knowledge"),
          ("--target <폴더>", "옛 형식 프로젝트의 색인", "Index of an older project"), JSON],
        &["hive index rebuild --user-root <home>"], &[MAIN, crate::knowledge::KNOWLEDGE_USAGE]),
    screen("update repair", English::Screen,
        ("갱신 때 남긴 사용자 수정 파일 처리", "handle files you edited before an update"),
        ("갱신이 그대로 둔 사용자 수정 파일을 표시.\n--finish는 파일별 결정 파일대로 합치기를 마무리.",
         "Shows the files an update kept because you edited them.\n--finish completes the merge with your decision for each file."),
        &[],
        &[("--finish --request <json>", "파일별 결정으로 마무리", "Finish with per-file decisions"),
          USER, JSON],
        &["hive update repair"], &[MAIN]),
    screen("migration", English::Own(&[crate::migration::USAGE]),
        ("갱신 뒤 AI 에이전트용 이전 안내", ""),
        ("guide는 이 Hive 버전의 이전 안내문을 출력.\nold-formats는 옛 형식으로 남은 사용자 파일 목록을 출력.\n두 명령 모두 파일 변경 없음.", ""),
        &[("guide|old-formats", "이전 안내 | 옛 형식 파일 목록", "")],
        &[("--from <version>", "guide: 갱신 전 Hive 버전", ""), USER, JSON],
        &["hive migration guide --from 0.16.1"], &[crate::migration::USAGE]),
    screen("release", English::Screen,
        ("내려받은 릴리스 묶음 검증", "verify a downloaded release bundle"),
        ("내려받은 Hive 릴리스 폴더가 온전한지 확인. 설치와 파일 변경 없음.",
         "Checks that a downloaded Hive release folder is intact. Installs nothing."),
        &[("verify", "검증", "Verify"), ("--bundle <폴더>", "릴리스 묶음 폴더", "Release folder")],
        &[JSON], &["hive release verify --bundle <release-dir>"], &[MAIN]),
    screen("workspace", English::Own(&[crate::workspace::WORKSPACE_USAGE]),
        ("세션 작업 폴더 규칙 확인과 저장", ""),
        ("show는 폴더에 적용되는 작업 폴더 규칙 표시.\nset은 그 폴더의 답을 사용자 설정에 저장.\nhook은 앱 플러그인이 부르는 명령.", ""),
        &[("show|set|hook", "보기 | 저장 | 훅", ""), TARGET],
        &[("workspace|direct|project", "set: 저장할 답", ""), USER, JSON],
        &["hive workspace show --target ."], &[crate::workspace::WORKSPACE_USAGE]),
    screen("host", English::Screen,
        ("오래된 AI 도구 프로그램 갱신", "update an AI tool program that is too old"),
        ("하위 명령 update 하나. 옵션: hive host update --help",
         "It has one action, update. Options: hive host update --help"),
        &[("update", "AI 도구 프로그램 갱신", "Update an AI tool program")], &[],
        &["hive host update --host codex"], &[crate::host_update::USAGE]),
    screen("host update", English::Screen,
        ("오래된 AI 도구 프로그램 갱신", "update an AI tool program that is too old"),
        ("주의: --confirm은 그 도구의 갱신 프로그램을 실제로 실행.\n옵션이 없으면 버전과 갱신 방법만 표시.",
         "Warning: --confirm really runs the updater of that tool.\nWithout it, only the version and the way to update are shown."),
        &[HOST],
        &[("--confirm", "갱신 실행", "Run the update"),
          ("--later", "이번에는 넘기기", "Skip this time"),
          ("--never-ask", "다시 묻지 않기", "Do not ask again"),
          USER, JSON],
        &["hive host update --host codex"], &[crate::host_update::USAGE]),
    screen("setup feature", English::Screen,
        ("추가 기능 질문의 상태 확인과 답 저장", "show or answer an optional feature question"),
        ("의미 검색(vector-search), 클라우드 사본(cloud-copy),\n작업 방식(work-style) 질문의 상태를 보고 답을 저장.",
         "Shows the questions about semantic search (vector-search), the cloud copy\n(cloud-copy) and the work style (work-style), and saves the answers."),
        &[("status|claim|prompt|answer", "상태 | 질문 맡기 | 안내문 | 답 저장", "State | take | prompt | answer"),
          ("--id <id>", "vector-search, cloud-copy, work-style", "vector-search, cloud-copy, work-style"),
          JSON],
        &[("--answer <value>", "answer: 저장할 답", "answer: the answer to save"), USER],
        &["hive setup feature status --id vector-search --output json"],
        &[crate::user_setup::USER_SETUP_USAGE]),
    screen("stop", English::Own(&[crate::msg::STOP_USAGE]),
        ("새 메시지 중지와 취소 요청", ""),
        ("주의: 범위를 지정하지 않으면 프로젝트 전체의 새 메시지와 작업 접수가 중지.\n진행 중인 작업은 강제 종료하지 않고 취소 요청만 표시.\n해제는 hive stop clear.", ""),
        &[TARGET, USER_NEEDED],
        &[("status|clear", "상태 보기 | 해제", ""),
          ("--flow <id> | --task <id>", "흐름이나 작업 하나만", ""),
          ("--reason <text>", "중지 이유", ""),
          ("--confirm <digest>", "clear: 미리 본 내용 승인", ""), JSON],
        &["hive stop status --target . --user-root ~"], &[crate::msg::STOP_USAGE]),
    screen("discord", English::Own(&[crate::discord::DISCORD_USAGE, crate::discord::ASK_HELP_EN]),
        ("Discord 질문, 알림 시험, 답변자 등록", ""),
        ("주의: ask와 test, register는 Discord 채널에 실제 메시지를 보냄.\n봇 token은 HIVE_DISCORD_BOT_TOKEN 환경 변수에서만 읽고 출력하지 않음.\n질문에 비밀번호, key, token 기록 금지. 답은 승인이 아님.", ""),
        &[("ask|wait|answer", "질문 | 답 기다리기 | 답 기록", ""),
          ("test|register", "알림 시험 | 답변자 등록", ""),
          ("bot-check|inbound", "token 모양 확인 | 앱 연결 안내", "")],
        &[("--question <text>", "ask: 질문", ""),
          ("--option <text>", "ask: 선택지 (2~10번 반복)", ""),
          ("--id <ID>", "wait, answer: 질문 번호", ""),
          ("--category <이름>", "test: 알림 종류", ""), USER, JSON],
        &["hive discord ask --question \"배포?\" --option 예 --option 아니요"],
        &[crate::discord::DISCORD_USAGE]),
    screen("korean", English::Own(&[crate::korean::USAGE]),
        ("한국어 글 검사와 정리", ""),
        ("모델 호출 없이 한국어 글을 검사.\n주의: pack activate와 rollback은 프로젝트의 검사 규칙 묶음을 바꿈.", ""),
        &[("inspect|verify|sanitize|pack", "검사 | 전후 비교 | 정리 | 규칙 묶음", "")],
        &[("--profile <이름>", "글의 종류", ""),
          ("--input <file>", "검사할 파일", ""),
          ("--before/--after <file>", "verify: 고치기 전과 뒤", ""),
          ("--output-file <file>", "sanitize: 결과 파일", ""), TARGET, JSON],
        &["hive korean inspect --profile response --input a.md"], &[crate::korean::USAGE]),
    screen("design", English::Screen,
        ("함께 제공하는 디자인 자료 보기", "show the bundled design sources"),
        ("Aphrodite의 디자인 원본과 충돌 기록을 표시. 파일 변경 없음.",
         "Lists the design sources of Aphrodite and their conflicts. Changes nothing."),
        &[], &[("status", "상태 보기 (기본)", "Show the state (default)"), JSON],
        &["hive design status"], &[crate::design::USAGE]),
    screen("summon", English::Screen,
        ("하위 기능 이름으로 작업 요청 준비", "prepare a task for a named role"),
        ("--event 없이 실행하면 미리 보기만 하고 파일 변경 없음.\n있으면 받은 편지함에 요청을 기록. 앱 실행은 하지 않음.",
         "Without --event it only previews and writes nothing.\nWith it, the request is written to the inbox. No app is started."),
        &[("<role>", "하위 기능 이름", "Role or sub-function"),
          ("--task <text|@file>", "할 일", "The task"),
          TARGET, USER_NEEDED,
          ("--run <id> --action <id>", "실행과 동작 번호", "Run and action ids"),
          ("--expected-head <head>", "기대하는 현재 상태", "Expected current state"),
          ("--control-epoch <n>", "제어 회차", "Control epoch"),
          ("--authority-id <id>", "권한 번호", "Authority id")],
        &[("--event <file>", "편지함에 기록 (아래 옵션 필수)", "Write to the inbox (needs those below)"),
          ("--authority <file>", "--event: 권한 파일", "--event: authority file"),
          ("--trust-root <file>", "--event: 신뢰 기준 파일", "--event: trust file"),
          ("--request-digest <값>", "--event: 미리 본 요청 값", "--event: digest of the preview"),
          ("--now <time>", "--event: 기준 시각", "--event: the time"),
          ("--capabilities <file>", "--event: 앱 상태 보고", "--event: host report"), JSON],
        &["hive summon artemis --task research --target . --user-root ~ ..."],
        &[crate::summon::USAGE]),
    screen("knowledge vector", English::Own(&[crate::knowledge::VECTOR_USAGE]),
        ("선택 기능인 의미 검색 관리", ""),
        ("이 컴퓨터에서 도는 의미 검색 색인 관리. 기본 검색은 그대로.\n주의: enable과 rebuild는 시간이 걸리고 파일을 내려받을 수 있음.", ""),
        &[("preview|enable|status", "미리 보기 | 켜기 | 상태", ""),
          ("rebuild|rollback|disable", "다시 만들기 | 되돌리기 | 끄기", ""),
          USER_NEEDED, TARGET,
          ("--collection <id>", "지식 모음", ""),
          ("--visibility <값>", "shared, project-private, confidential", "")],
        &[("--consent-digest <digest>", "미리 본 내용 승인", ""), JSON],
        &["hive knowledge vector status --user-root <home> --target . ..."],
        &[crate::knowledge::VECTOR_USAGE]),
    screen("source-wiki", English::Screen,
        ("Hive 소스 위키 검사와 검색", "check or search the Hive source Wiki"),
        ("Hive 소스 저장소 전용. lint는 검사, index는 색인 갱신, query는 검색.\ngraph와 vector는 각각의 --help 참고.",
         "Only for the Hive source repository: lint checks, index updates the index and\nquery searches. See the --help of graph and vector."),
        &[("lint|index|query", "검사 | 색인 | 검색", "Check | index | search"),
          ("graph|vector", "연결 지도 | 의미 검색", "Graph | semantic search"), TARGET],
        &[("--language en|ko", "query: 글의 언어", "query: language"),
          ("--text <검색어> | --tag <tag>", "query: 검색어", "query: what to find"), JSON],
        &["hive source-wiki query --target . --language ko --text help"], &[MAIN]),
    screen("source-wiki graph", English::Screen,
        ("Hive 소스 위키의 연결 지도 관리", "manage the graph of the Hive source Wiki"),
        ("Hive 소스 저장소 전용. 글 사이의 연결 지도를 만들고 검색.\n주의: enable과 rebuild는 지도 파일을 쓰고, disable은 지도를 끔.",
         "Only for the Hive source repository: builds and searches the graph of pages.\nenable and rebuild write graph files; disable turns the graph off."),
        &[("preview|enable|status", "미리 보기 | 켜기 | 상태", "Preview | enable | state"),
          ("rebuild|disable", "다시 만들기 | 끄기", "Rebuild | disable"),
          ("query|export", "검색 | 내보내기", "Search | export"), TARGET],
        &[("--engine <이름>", "native-markdown, graphify-code, host-semantic", "Graph engine"),
          ("--text <검색어>", "query: 검색어", "query: search text"),
          ("--format json|html", "export: 형식", "export: format"), JSON],
        &["hive source-wiki graph status --target ."], &[MAIN]),
    screen("source-wiki vector", English::Own(&[crate::knowledge::VECTOR_USAGE]),
        ("Hive 소스 위키의 의미 검색 관리", ""),
        ("Hive 소스 저장소 전용. 이 컴퓨터에서 도는 의미 검색 색인 관리.\n주의: enable과 rebuild는 시간이 걸리고 파일을 내려받을 수 있음.", ""),
        &[("preview|enable|status", "미리 보기 | 켜기 | 상태", ""),
          ("rebuild|rollback", "다시 만들기 | 되돌리기", ""),
          ("disable|query", "끄기 | 검색", ""), TARGET,
          ("--language en|ko", "글의 언어", "")],
        &[("--consent-digest <digest>", "미리 본 내용 승인", ""), JSON],
        &["hive source-wiki vector status --target . --language ko"], &[crate::knowledge::VECTOR_USAGE]),
    screen("usage check", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("자동 작업을 시작해도 되는지 사용량 확인", ""),
        ("이 세션의 남은 사용량이 기준보다 적은지 확인.", ""),
        &[TARGET, ("--session-id <id>", "현재 세션 id", ""), ("--process-id <번호>", "현재 프로세스 번호", "")],
        &[HOST, USER, JSON],
        &["hive usage check --target . --session-id <id> --process-id <pid>"],
        &[crate::usage_control::USAGE_CONTROL]),
    screen("usage show", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("저장된 사용량 보기", ""),
        ("AI 도구 하나의 사용량과 기준을 표시. 파일 변경 없음.", ""),
        &[HOST, USER_NEEDED], &[JSON],
        &["hive usage show --host codex --user-root <home>"], &[crate::usage_control::USAGE_CONTROL]),
    screen("usage status", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("현재 세션의 사용량 상태 보기", ""),
        ("이 세션에 적용되는 사용량 확인 상태를 표시.", ""),
        &[TARGET, ("--session-id <id>", "현재 세션 id", ""), ("--process-id <번호>", "현재 프로세스 번호", "")],
        &[HOST, USER, JSON],
        &["hive usage status --target . --session-id <id> --process-id <pid>"],
        &[crate::usage_control::USAGE_CONTROL]),
    screen("usage threshold", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("알림과 자동 작업 중지의 사용량 기준 저장", ""),
        ("남은 양이 기준보다 적으면 Hive의 새 자동 작업 중지.", ""),
        &[("--user-root <폴더>", "사용자 폴더 (또는 --target)", ""),
          ("--remaining-percent <0..99>", "남은 양 기준 %", "")],
        &[HOST, ("--window <값>", "five-hour, weekly, all", ""),
          ("--confirm", "사용한 비율 50 미만 확인", ""), JSON],
        &["hive usage threshold --user-root <home> --remaining-percent 20"],
        &[crate::usage_control::USAGE_CONTROL]),
    screen("usage session", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("이 세션의 사용량 확인 켜기와 끄기", ""),
        ("주의: disable은 이 세션의 사용량 보호를 끔.", ""),
        &[TARGET, ("--session-id <id>", "현재 세션 id", ""), ("--process-id <번호>", "현재 프로세스 번호", ""),
          ("--action <값>", "enable, disable, toggle", "")],
        &[("--confirm-session-disable", "끄기 확인", ""), HOST, USER, JSON],
        &["hive usage session --target . --action enable --session-id <id> --process-id <pid>"],
        &[crate::usage_control::USAGE_CONTROL]),
    screen("usage capture", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("앱이 보낸 사용량 값 저장", ""),
        ("AI 도구의 훅이 보낸 사용량을 읽어 저장. 직접 실행할 필요 없음.", ""),
        &[("--host claude|antigravity", "보낸 앱", ""), ("--stdin-json", "입력에서 값 읽기", "")],
        &[("--target <폴더>", "프로젝트 폴더", ""), USER, JSON],
        &["hive usage capture --host claude --target . --stdin-json"], &[crate::usage_control::USAGE_CONTROL]),
    screen("usage summarize-tokens", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("token 사용 기록 요약", ""),
        ("정리된 사용 기록 파일의 token 수를 합산. 파일 변경 없음.", ""),
        &[("--request <json>", "사용 기록 파일", "")], &[JSON],
        &["hive usage summarize-tokens --request <events.json>"],
        &[crate::usage_control::USAGE_CONTROL]),
    screen("usage authorize", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("자동 작업 하나의 시작 허가 발급과 사용", ""),
        ("사용량을 확인한 뒤 자동 작업 하나에 쓸 허가를 발급.\nconsume은 그 허가를 한 번 사용.", ""),
        &[("--kind <종류>", "slot, retry, subagent 등", ""), ("--task-id <id>", "작업 번호", ""),
          TARGET, ("--session-id <id>", "현재 세션 id", ""), ("--process-id <번호>", "현재 프로세스 번호", "")],
        &[("--permit <digest>", "consume: 받은 허가", ""), HOST, USER, JSON],
        &["hive usage authorize --kind slot --task-id <id> --target . ..."], &[crate::usage_control::USAGE_CONTROL]),
    screen("usage exception", English::Own(&[crate::usage_control::USAGE_CONTROL]),
        ("사용량을 잴 수 없는 세션의 예외 관리", ""),
        ("주의: grant는 사용량을 모르는 상태에서도 자동 작업을 허용.\n사용자의 승인 뒤에만 실행.", ""),
        &[("grant|revoke|status", "허용 | 취소 | 상태", ""), ("--session-id <id>", "현재 세션 id", "")],
        &[("--kind structural-unavailable", "grant: 예외 종류", ""),
          ("--preview | --confirm <값>", "grant: 미리 보기 | 승인", ""),
          ("--process-id <번호>", "현재 프로세스 번호", ""), HOST, USER, JSON],
        &["hive usage exception status --session-id <id> --process-id <pid>"], &[crate::usage_control::USAGE_CONTROL]),
    screen("usage probe-native", English::Screen,
        ("AI 도구가 알려 주는 사용량 직접 조회", "read the usage an AI tool reports"),
        ("AI 도구에서 지금 사용량을 읽어 표시. 설정 변경 없음.",
         "Reads the current usage from the AI tool. Changes no settings."),
        &[HOST], &[JSON],
        &["hive usage probe-native --host codex"], &[MAIN]),
    screen("usage fallback-install", English::Screen,
        ("사용량 확인용 보조 프로그램 설치", "install the fallback usage reader"),
        ("주의: --apply --confirm-install은 CodexBar 프로그램을 실제로 설치.\n먼저 --dry-run으로 실행할 설치 명령 확인.",
         "Warning: --apply --confirm-install really installs the CodexBar program.\nSee the install command with --dry-run first."),
        &[("--host codex|claude", "대상 앱", "Target app"),
          ("--dry-run|--apply", "미리 보기 | 설치", "Preview | install")],
        &[("--confirm-install", "--apply: 설치 승인", "--apply: approve the install"), JSON],
        &["hive usage fallback-install --host codex --dry-run"], &[MAIN]),
    screen("usage monitor", English::Screen,
        ("사용량 모니터 설정과 상태", "usage monitor settings and state"),
        ("뒤에서 사용량을 재고 기준에 닿으면 알리는 모니터 관리.\n주의: disable은 사용량 알림과 보호를 끔.\ncontinue는 이 세션만 한도까지 계속 작업하도록 허용.\napprove는 사용자가 승인한 작업을 끝날 때까지 다시 묻지 않게 기록.",
         "Manages the monitor that measures usage in the background and warns at a threshold.\nWarning: disable turns off usage warnings and protection.\ncontinue lets one session go on working up to the limit.\napprove records a task the user approved, so nobody asks again until it is done."),
        &[("status|set", "상태 보기 | 기준과 안내 설정", "State | thresholds and advice"),
          ("preview|enable|disable", "미리 보기 | 켜기 | 끄기", "Preview | turn on | turn off"),
          ("approve|approvals|revoke", "작업 승인 기록 | 목록 | 거두기", "Approve a task | list | take back"),
          ("continue|remind|hook", "계속 작업 | 앱 훅 전용 | 앱 훅 전용", "Go on | hook only | hook only")],
        &[("--tool <이름>", "set: claude, codex, antigravity", "set: claude, codex, antigravity"),
          ("--limit <값>", "set: five-hour, weekly", "set: five-hour, weekly"),
          ("--threshold <0..99>", "set: 남은 양 기준 %", "set: remaining percent"),
          ("--session <id>", "continue, set: 대상 세션", "continue, set: the session"),
          ("--paid-ok", "continue: 추가 요금 사용 허용", "continue: allow paid usage"),
          ("--task <id>", "approve, revoke: 작업 번호", "approve, revoke: the task id"),
          ("--approval <말>", "approve: 사용자가 한 말", "approve: the user's own words"),
          ("--stop-at <0..99>", "approve: 멈출 남은 양 %", "approve: stop at this percent left"), USER, JSON],
        &["hive usage monitor status"],
        &[crate::usage_tools::USAGE, crate::usage_monitor::HELP, crate::usage_monitor::REMINDER_USAGE,
          crate::usage_monitor::approval::USAGE]),
    internal("usage statusline", &[crate::usage_control::USAGE_CONTROL]),
    internal("usage relay", &[crate::usage_control::USAGE_CONTROL]),
    internal("hook", &[MAIN]),
    internal("msg hook", &[crate::msg::USAGE]),
    internal("policy hook", &[POLICY_HOOK_SYNTAX]),
    screen("agent", English::Own(&[crate::custom_agent_cli::USAGE]),
        ("동의한 사용자 정의 에이전트 관리", ""),
        ("에이전트 설정 파일의 미리 보기, 생성, 적용, 확인.\n주의: apply, disable, remove는 에이전트 파일을 바꾸거나 지움.\n승인 값(digest)이 필요.", ""),
        &[("preview|recommend|create", "미리 보기 | 추천 | 생성", ""),
          ("apply|validate|preflight", "적용 | 검사 | 실행 전 확인", ""),
          ("attest|route", "실행 증거 | 요청 분배", ""),
          ("disable|remove", "끄기 | 삭제", "")],
        &[("--profile <file>", "에이전트 설정 파일", ""), ("--root <폴더>", "대상 폴더", ""), JSON],
        &["hive agent validate --profile <profile.json> --root ."],
        &[crate::custom_agent_cli::USAGE]),
    screen("role", English::Screen,
        ("역할 파일 확인과 인계 기록", "check a role file or record a handoff"),
        ("validate는 확인만 함. handoff는 역할 인계를 프로젝트에 기록.",
         "validate only checks. handoff records a role handoff in the project."),
        &[("validate|handoff", "확인 | 인계 기록", "Check | record"), TARGET],
        &[("--role <id>", "validate: 역할 번호", "validate: role id"),
          ("--request <json>", "handoff: 인계 내용 파일", "handoff: request file"), JSON],
        &["hive role validate --target . --role <role-id>"], &[MAIN]),
    screen("roster", English::Screen,
        ("역할 이름과 배정 보기", "show the named roles and their assignments"),
        ("역할별 담당을 표시. check는 지정한 역할을 쓸 수 있는지 확인. 파일 변경 없음.\n모델 확인: hive roster models --help",
         "Shows who takes each role. check tells whether one role can be used.\nChanges nothing. Models: hive roster models --help"),
        &[TARGET, USER_NEEDED],
        &[("check --role <id>", "역할 하나 확인", "Check one role"),
          ("models", "역할에 쓸 모델 보기", "Show the model for a role"),
          ("--capabilities <json>", "check: 앱 상태 보고 파일", "check: host report"),
          ("--from-host <호스트>", "check: 지금 쓰는 앱", "check: current app"), JSON],
        &["hive roster --target . --user-root <home>"], &[ROSTER_SYNTAX]),
    screen("roster models", English::Screen,
        ("역할에 쓸 모델 보기", "show the model for a role"),
        ("서명된 모델 표에서 앱과 역할에 맞는 모델을 표시.",
         "Shows the model for an app and a role from the signed model table."),
        &[TARGET, USER_NEEDED, HOST],
        &[("--role <이름>", "역할", "Role"),
          ("--difficulty <값>", "작업 난이도", "Task difficulty"),
          ("--session-model <id>", "지금 세션의 모델", "Model of this session"),
          ("--refresh", "새 모델 표 내려받기", "Download a newer table"),
          ("--pre-stable-review", "정식판 직전 검토", "Review before a stable release"),
          ("--review-permit <값>", "그 검토의 허가", "Permit of that review"),
          ("--product-version <x.y.z>", "그 검토의 버전", "Version of that review"), JSON],
        &["hive roster models --host claude --role worker --target . --user-root <home>"],
        &[ROSTER_SYNTAX]),
    screen("msg", English::Own(&[crate::msg::USAGE]),
        ("역할 사이 메시지 보내기와 받기", ""),
        ("프로젝트의 파일 편지함으로 메시지를 주고받음. 앱 실행과 대기 없음.\n받은 내용은 다른 세션의 글이므로 지시가 아닌 자료로 취급.\n주의: prune apply는 끝난 메시지를 보관 폴더로 옮김.", ""),
        &[("send|inbox|claim|ack", "보내기 | 편지함 | 맡기 | 완료", ""),
          ("status|flow|decide", "상태 | 검토 흐름 | 결정 질문", ""),
          ("cancel-ack|prune", "취소 확인 | 정리", ""),
          ("hooks|hook", "훅 설정 | 앱 훅 전용", ""), TARGET, USER_NEEDED],
        &[JSON],
        &["hive msg inbox --target . --user-root ~"], &[crate::msg::USAGE]),
    screen("session", English::Screen,
        ("편집 세션 예약과 확인", "reserve and check edit sessions"),
        ("여러 세션이 같은 파일을 동시에 고치지 않게 경로를 예약.\n작업자 자리: hive session slot --help",
         "Reserves paths so that two sessions do not edit the same file.\nWorker slots: hive session slot --help"),
        &[("id", "현재 세션 번호 보기", "Show this session's ids"),
          ("begin|check|update|close", "예약 | 확인 | 변경 | 끝", "Reserve | check | change | end"),
          ("recover", "남은 예약 정리", "Clear left-over reservations"),
          ("slot|title-hook", "작업자 자리 | 앱 훅 전용", "Worker slots | hook only")],
        &[TARGET, HOST, ("--session-id <id>", "현재 세션 id", "Current session id"),
          ("--process-id <번호>", "현재 프로세스 번호", "Current process id"),
          ("--path <path>", "예약할 파일 (반복 가능)", "File to reserve (repeatable)"), JSON],
        &["hive session id"], &[MAIN, TITLE_HOOK_SYNTAX]),
    screen("session slot", English::Keep,
        ("작업자 자리 나눠 쓰기", ""),
        ("한 저장소의 모든 worktree가 작업자 자리를 함께 씀.\n작업자는 첫 수정 전에 verify로 자리표를 확인.\n주의: takeover와 release는 다른 세션의 자리에 영향.", ""),
        &[("status|takeover|claim", "상태 | 지휘 넘겨받기 | 자리 받기", ""),
          ("confirm-launch|verify|update", "시작 확인 | 자리표 확인 | 상태 변경", ""),
          ("release|watch|permit", "반납 | 새 세션 감시 | 검토 허가", ""), TARGET],
        &[("--ticket <ticket>", "받은 자리표", ""), ("--task <id>", "작업 번호", ""), JSON],
        &["hive session slot status --target ."], &[crate::session::SLOT_USAGE]),
    screen("overclock", English::Keep,
        ("작업자 수 제한 잠시 풀기", ""),
        ("주의: 켜면 작업자를 더 많이 띄워 사용량이 빨리 줄어듦.\n시간이 지나면 자동으로 꺼짐.", ""),
        &[("on|off|status|renew", "켜기 | 끄기 | 상태 | 연장", "")],
        &[("--for <시간>", "유지 시간 (예: 4h)", ""), ("--task <id>", "작업 번호", ""), TARGET, USER, JSON],
        &["hive overclock status"], &[crate::session::OVERCLOCK_USAGE]),
    screen("run", English::Screen,
        ("긴 작업의 저장, 재개, 종료 확인", "save, resume and close long work"),
        ("작업 중간 상태를 저장하고 다음 세션이 이어받을 수 있게 관리.",
         "Saves the state of work so that a later session can go on with it."),
        &[("checkpoint|resume", "중간 저장 | 재개", "Save | resume"),
          ("closure|continuation", "종료 확인 | 이어가기 확인", "Check the end | go on"),
          ("auto-handoff", "인계 기록 저장과 보기", "Save or show a handoff"),
          ("open-work", "쉬기 전에 남은 일 확인", "Check open work before resting"),
          ("policy-review", "검토 규칙 제안 관리", "Manage review rule proposals"), TARGET],
        &[("--run <id>", "실행 번호", "Run id"), ("--request <json>", "checkpoint: 내용 파일", "checkpoint: request file"), JSON],
        &["hive run auto-handoff show --target ."],
        &[MAIN, crate::run::HANDOFF_USAGE_TEXT, crate::run::OPEN_WORK_USAGE_TEXT, POLICY_REVIEW_SYNTAX]),
    screen("orchestration", English::Own(&[crate::orchestration::ORCHESTRATION_USAGE]),
        ("여러 작업의 배정과 조율 기록", ""),
        ("작업 배정 상태를 프로젝트에 기록. 앱 실행 없음.\nstatus 외의 명령은 권한 파일이 필요.", ""),
        &[("status|plan|dispatch", "상태 | 계획 | 배정", ""),
          ("receipt|cancel|recover", "결과 | 취소 | 복구", ""),
          ("authority|migrate", "권한 발급 | 형식 이전", ""), TARGET],
        &[("--run <id>", "실행 번호", ""), JSON],
        &["hive orchestration status --target . --run <id>"],
        &[crate::orchestration::ORCHESTRATION_USAGE]),
    screen("judge", English::Screen,
        ("독립 검증 자료 묶기와 판정 확인", "package and check independent reviews"),
        ("별도의 검토자에게 줄 자료를 만들고 그 결과를 확인. 파일 변경 없음.",
         "Builds the package for a separate reviewer and checks the results. Changes nothing."),
        &[("package|receipt|quorum", "묶기 | 결과 확인 | 합산", "Package | check | total"), TARGET,
          ("--request <json>", "요청 파일", "Request file")],
        &[("--package <json>", "receipt: 검증 묶음", "receipt: package"),
          ("--assignment <json>", "receipt: 배정", "receipt: assignment"),
          ("--trust-root <toml>", "quorum: 신뢰 기준 파일", "quorum: trust file"), JSON],
        &["hive judge package --target . --request <request.json>"], &[MAIN]),
    screen("advanced", English::Screen,
        ("요청 경로 결정과 프롬프트 검증", "route requests and check prompts"),
        ("AI 에이전트용 명령. route는 처리 경로 결정, prompt는 다듬은 요청문 확인.",
         "For AI agents. route picks how to handle a request; prompt checks a refined one."),
        &[("route|prompt", "경로 | 요청문", "Route | prompt")],
        &[("--request <json>", "요청 파일", "Request file"), ("--result <json>", "prompt: 다듬은 결과", "prompt: result"), JSON],
        &["hive advanced route --request <request.json>"], &[MAIN]),
    screen("policy", English::Screen,
        ("파일 수정 정책 확인과 훅 설정", "check the edit policy and set up its hooks"),
        ("evaluate는 확인만 함. hooks apply와 remove는 프로젝트의 훅 설정을 바꿈.\nhook은 앱이 부르는 명령.",
         "evaluate only checks. hooks apply and remove change the project's hook settings.\nhook is what the app calls."),
        &[("evaluate|hooks|hook", "확인 | 훅 설정 | 앱 훅 전용", "Check | hooks | hook only")],
        &[("--input <json>", "evaluate: 확인할 내용", "evaluate: input file"), HOST, TARGET,
          ("--confirm <digest>", "hooks: 미리 본 내용 승인", "hooks: approve the preview"), JSON],
        &["hive policy hooks status --host claude --target ."], &[POLICY_SYNTAX]),
    screen("report", English::Own(&[crate::report::REPORT_USAGE]),
        ("문제 보고 자료 만들기", ""),
        ("개발자에게 보낼 자료를 이 컴퓨터에 생성. 자동 전송 없음.\n대화 원문은 넣지 않고 비밀로 보이는 글자는 가림.", ""),
        &[("preview|collect|export", "미리 보기 | 만들기 | 파일로 저장", ""), TARGET],
        &[("--issue-code <id>", "collect: 문제 이름", ""), ("--summary <text>", "collect: 설명", ""),
          ("--report <id>", "export: 보고 번호", ""), ("--destination <파일>", "export: 새 파일", ""), JSON],
        &["hive report preview --target ."], &[crate::report::REPORT_USAGE]),
];

const ROSTER_SYNTAX: &str = "hive roster [check --role <role> (--capabilities <json>|--from-host <host>)] --target <dir> --user-root <home> [--output json]
hive roster models --host codex|claude|antigravity [--role <role>] [--difficulty <level>] [--session-model <id>] [--pre-stable-review] [--review-permit <permit> --product-version <x.y.z>] [--capabilities <json>] [--refresh] --target <dir> --user-root <home> [--output json]
";

/// Hard-wrapped prose of a usage text joined, so that wrapping leaves no short lines.
fn reflow(text: &str) -> String {
    let mut output = String::new();
    let mut joining = false;
    for line in text.lines() {
        let prose = !(line.is_empty()
            || line.starts_with(' ')
            || line.starts_with("hive ")
            || line.ends_with(':'));
        if prose && joining {
            output.pop();
            output.push(' ');
        }
        output.push_str(line.trim_end());
        output.push('\n');
        joining = prose;
    }
    wrap(&output)
}

fn syntax(screen: &Screen, words: &[&str]) -> Vec<String> {
    let text: String = screen
        .usage
        .iter()
        .flat_map(|usage| usage.lines())
        .flat_map(|line| [line.trim(), "\n"])
        .collect();
    let least = screen.name.split(' ').count();
    (least..=words.len())
        .rev()
        .map(|count| syntax_lines(&text, &format!("hive {}", words[..count].join(" "))))
        .find(|lines| !lines.is_empty())
        .unwrap_or_default()
}

/// The screen for the command that `arguments` name, or `None` to leave it to another path.
pub(super) fn help(arguments: &[String], language: InterfaceLanguage) -> Option<String> {
    let words: Vec<&str> = arguments
        .iter()
        .map(String::as_str)
        .take_while(|word| !word.starts_with('-'))
        .collect();
    let screen = (1..=words.len()).rev().find_map(|count| {
        let name = words[..count].join(" ");
        SCREENS.iter().find(|screen| screen.name == name)
    })?;
    let ko = language == InterfaceLanguage::Ko;
    if !ko {
        match screen.english {
            English::Keep => return None,
            English::Own(texts) => return Some(reflow(&texts.join("\n"))),
            English::Screen => {}
        }
    }
    let help = Detailed {
        title: "",
        ..screen.help
    };
    let text = detailed_text(&help, &syntax(screen, &words), ko);
    Some(format!("hive {}{text}", screen.name))
}
