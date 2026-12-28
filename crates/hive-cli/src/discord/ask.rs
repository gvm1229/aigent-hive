//! `hive discord ask|wait|answer`: one question on Discord, answered by one reaction (OV170-417).
//!
//! `ask` posts one message with one reaction per option and records it. `wait` reads only the
//! reactions of the message in that record until the question ends; it calls no model and prints
//! nothing before its result. `answer` records what the person said in the session instead.
//!
//! Several computers may use the same bot, channel and person at the same time. A question id is
//! random, its record stays in the runtime folder of the user folder that asked, with this
//! computer's random mark, and nothing ever lists the messages of a channel. So one computer has
//! no way to reach another's question, whatever its text or the order of the answers.
//!
//! The record file is the referee: every change replaces exactly the record that was read, so of
//! two answers at the same moment one is saved and the other finds a finished question.
//!
//! An answer is a choice, never an approval. The token, webhook addresses and the channel id are
//! never written to a record, a result or an error.

use super::bot::{BotError, DiscordBot, RestBot};
use super::{missing, token, MAX_MESSAGE_CHARS, MESSAGE_SEPARATOR};
use crate::run::{AdapterError, FileSnapshot, PinnedTarget};
use crate::user_setup::{DiscordCategory, DiscordNoticePreferences, UserSetupConfig, WorkStyle};
use crate::ActionResult;
use hive_core::discord_decision::{
    channel_mark, reaction_options, validate_labels, AnsweredBy, NoReplyMode, QuestionRecord,
    QuestionState, ReactionOption, DEFAULT_DECISION_TIMEOUT_SECONDS, MAX_DECISION_TIMEOUT_SECONDS,
    MAX_QUESTION_CHARS, QUESTION_RECORD_SCHEMA_VERSION,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FOLDER: &str = ".hive/runtime/discord-questions";
const COMPUTER_FILE: &str = ".hive/runtime/discord-questions/computer.json";
const MAX_RECORD_BYTES: usize = 64 * 1024;
/// Seconds between two looks at Discord, and the longest pause while it cannot be reached.
const POLL_SECONDS: u64 = 10;
const MAX_BACKOFF_SECONDS: u64 = 60;
/// How long a lost connection at the deadline may still hide an answer given in time.
const GRACE_SECONDS: u64 = 60;
/// Seconds between two looks at the local record, where a session answer arrives.
const LOCAL_SECONDS: u64 = 2;
/// Tries of one posting, reaction or edit before it counts as failed.
const CALL_TRIES: u32 = 5;

const SETUP: &str = "hive setup --scope user --section notifications";
const ASK: &str = "AskDiscordQuestion";
const WAIT: &str = "WaitDiscordQuestion";
const ANSWER: &str = "AnswerDiscordQuestion";

pub(crate) const HELP_EN: &str = "\
Ask one question on Discord and get its answer from an emoji, without a loop.

USAGE:
    hive discord ask --question <text> --option <text> --option <text>... [--output json]
    hive discord wait --id <ID> [--output json]
    hive discord answer --id <ID> --choice <option> [--output json]
    hive discord answer --id <ID> --cancel [--output json]

ask posts one message with 2 to 10 options and returns its question ID. wait stays silent and
calls no model until the question ends; it survives rate limits and lost connections, and may be
started again with the same ID. answer records an answer given in the session (the option's text
or number) or withdraws the question, and closes the message on Discord.

Only people registered with `hive discord register` can answer. The first answer counts. The
question waits as long as setup says: 30 minutes by default, 24 hours at most. Each computer reads
only its own questions. Records are removed after 7 days.

An answer is not an approval. Whatever needs the user's approval, such as a stable release, still
needs it in the session. Never put a password, key or token in a question.

Exit codes:
    0   ask: posted. wait: answered. answer: recorded
    2   wrong input, an unknown ID, or a question that seems to hold a secret
    3   already ended, or asked by another computer
    4   Discord is off or a value it needs is empty: ask in this session instead
    5   Discord refused or the message is gone: ask in this session instead
    6   wait: no answer in time
    7   wait: withdrawn
    1   Hive could not read or write its own record
";

const HELP_KO: &str = "\
Discord로 질문 하나를 보내고 이모지로 답 받기. 반복 실행 기능은 필요 없음.

사용법:
    hive discord ask --question <글> --option <글> --option <글>... [--output json]
    hive discord wait --id <ID> [--output json]
    hive discord answer --id <ID> --choice <선택지> [--output json]
    hive discord answer --id <ID> --cancel [--output json]

ask는 선택지 2–10개가 든 메시지 하나를 올리고 질문 번호를 돌려줌. wait는 질문이 끝날 때까지
모델 호출 없이 조용히 기다림. 요청 횟수 제한과 연결 끊김을 견디고, 같은 번호로 다시 시작 가능.
answer는 세션에서 받은 답(선택지의 글이나 번호)을 기록하거나 질문을 취소하고, Discord의 메시지도
닫힌 모습으로 바꿈.

`hive discord register`로 등록한 사람만 답할 수 있음. 첫 답만 인정. 기다리는 시간은 설정을 따름
(기본 30분, 최대 24시간). 컴퓨터마다 자기 질문만 읽음. 기록은 7일 뒤 삭제.

답은 승인이 아님. 정식판 출시처럼 사용자 승인이 필요한 일은 세션에서 따로 승인받기. 질문에
비밀번호, 키, 토큰을 넣지 않기.

종료 번호:
    0   ask: 올림. wait: 답 받음. answer: 기록함
    2   잘못된 입력, 모르는 번호, 비밀이 든 것으로 보이는 질문
    3   이미 끝난 질문이거나 다른 컴퓨터의 질문
    4   Discord가 꺼져 있거나 필요한 값이 비어 있음. 이 세션에서 묻기
    5   Discord가 거부했거나 메시지가 없어짐. 이 세션에서 묻기
    6   wait: 시간 안에 답 없음
    7   wait: 취소됨
    1   Hive가 자기 기록을 읽거나 쓰지 못함
";

/// Whether `hive discord <action>` is one of this file's commands.
pub(super) fn owns(action: &str) -> bool {
    matches!(action, "ask" | "wait" | "answer")
}

fn speaks_korean() -> bool {
    crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko
}

pub(super) fn help() -> &'static str {
    if speaks_korean() {
        HELP_KO
    } else {
        HELP_EN
    }
}

/// `(korean, english)` in the language of `world`.
macro_rules! say {
    ($korean:expr, $ko:literal, $en:literal $(,)?) => {
        if $korean {
            format!($ko)
        } else {
            format!($en)
        }
    };
}

#[derive(Debug, Eq, PartialEq)]
enum Request {
    Ask {
        question: String,
        options: Vec<String>,
    },
    Wait {
        id: String,
    },
    /// `None` withdraws the question.
    Answer {
        id: String,
        choice: Option<String>,
    },
}

/// The refusal never repeats an argument: a misplaced one could hold a secret.
fn parse(arguments: &[String]) -> Result<(Request, Option<PathBuf>), &'static str> {
    const ASK_USAGE: &str = "hive discord ask needs --question <text> and 2 to 10 times --option <text>, then [--user-root <dir>] [--output json]";
    const WAIT_USAGE: &str =
        "hive discord wait needs --id <ID>, then [--user-root <dir>] [--output json]";
    const ANSWER_USAGE: &str = "hive discord answer needs --id <ID> and either --choice <option> or --cancel, then [--user-root <dir>] [--output json]";
    let action = arguments[0].as_str();
    let usage = match action {
        "ask" => ASK_USAGE,
        "wait" => WAIT_USAGE,
        _ => ANSWER_USAGE,
    };
    let (mut question, mut id, mut choice, mut user_root) = (None, None, None, None);
    let mut options = Vec::new();
    let mut cancel = false;
    let mut rest = arguments[1..].iter();
    while let Some(option) = rest.next() {
        if option == "--cancel" && action == "answer" && !cancel {
            cancel = true;
            continue;
        }
        let value = rest.next().ok_or(usage)?.clone();
        let slot = match (action, option.as_str()) {
            ("ask", "--option") => {
                options.push(value);
                continue;
            }
            (_, "--output") if value == "json" => continue,
            ("ask", "--question") => &mut question,
            ("wait" | "answer", "--id") => &mut id,
            ("answer", "--choice") => &mut choice,
            (_, "--user-root") => &mut user_root,
            _ => return Err(usage),
        };
        if slot.replace(value).is_some() {
            return Err(usage);
        }
    }
    let request = match (action, question, id) {
        ("ask", Some(question), _) => Request::Ask { question, options },
        ("wait", _, Some(id)) => Request::Wait { id },
        ("answer", _, Some(id)) if choice.is_some() != cancel => Request::Answer { id, choice },
        _ => return Err(usage),
    };
    Ok((request, user_root.map(PathBuf::from)))
}

type Connect<'a> = dyn Fn(&str) -> Result<Box<dyn DiscordBot>, BotError> + 'a;

/// Everything outside this file, so tests bring their own clock, token and Discord.
struct World<'a> {
    root: &'a Path,
    korean: bool,
    computer: String,
    project: String,
    now: &'a dyn Fn() -> u64,
    sleep: &'a dyn Fn(Duration),
    token: &'a dyn Fn() -> Result<token::Found, token::Missing>,
    connect: &'a Connect<'a>,
}

pub(super) fn run(arguments: &[String]) -> ActionResult {
    let action = match arguments[0].as_str() {
        "ask" => ASK,
        "wait" => WAIT,
        _ => ANSWER,
    };
    let korean = speaks_korean();
    let (request, user_root) = match parse(arguments) {
        Ok(parsed) => parsed,
        Err(usage) => {
            let mut result = input(action, usage.to_owned());
            result.next_action = Some(format!("hive discord {} --help", arguments[0]));
            return result;
        }
    };
    let root = match super::resolve_user_root(user_root.as_deref()) {
        Ok(root) => root,
        Err(message) => return input(action, message),
    };
    let world = World {
        root: &root,
        korean,
        computer: computer_name(),
        project: project_name(),
        now: &|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        },
        sleep: &std::thread::sleep,
        token: &token::find,
        connect: &|token| Ok(Box::new(RestBot::from_token(token)?)),
    };
    match request {
        Request::Ask { question, options } => ask(&world, &question, &options),
        Request::Wait { id } => wait(&world, &id),
        Request::Answer { id, choice } => answer(&world, &id, choice.as_deref()),
    }
}

/// This computer's name as the system knows it, for the person who answers.
fn computer_name() -> String {
    sysinfo::System::host_name()
        .map(|name| name.trim_end_matches(".local").trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// The repository's main folder name, also from one of its worktrees; else this folder's name.
fn project_name() -> String {
    let main = crate::user_install::git_command()
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|path| PathBuf::from(path.trim()))
        .filter(|path| path.ends_with(".git"))
        .and_then(|path| path.parent().map(Path::to_path_buf));
    main.or_else(|| std::env::current_dir().ok())
        .and_then(|folder| Some(folder.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "unknown".to_owned())
}

// ---------------------------------------------------------------------------------------------
// Results.

fn result(
    action: &'static str,
    (status, exit_code, code): (&'static str, u8, &'static str),
    message: String,
    data: Value,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action,
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

fn input(action: &'static str, message: String) -> ActionResult {
    result(
        action,
        ("error", 2, "hive.invalid-input"),
        message,
        json!({"outcome": "error"}),
    )
}

/// Hive's own record could not be read or written.
fn broken(action: &'static str, message: String) -> ActionResult {
    result(
        action,
        ("error", 1, "hive.discord-question-record-failed"),
        message,
        json!({"outcome": "error"}),
    )
}

/// What a person reads: the message and, when there is one, the next step.
pub(crate) fn human(value: &Value, korean: bool) -> Option<String> {
    if !matches!(value["action"].as_str()?, ASK | WAIT | ANSWER) {
        return None;
    }
    let mut text = value["message"].as_str()?.to_owned();
    if let Some(next) = value["next_action"].as_str() {
        text.push_str(if korean {
            "\n다음 단계: "
        } else {
            "\nNext: "
        });
        text.push_str(next);
    }
    Some(text)
}

/// How to ask without Discord.
fn session_step(korean: bool) -> String {
    say!(
        korean,
        "이 세션에서 앱의 질문 도구로 묻기(Claude Code `AskUserQuestion`, Codex `request_user_input`, Antigravity `ask_question`). 질문 도구가 없으면 번호를 붙인 선택지로 묻기",
        "ask in this session with the app's question tool (Claude Code `AskUserQuestion`, Codex `request_user_input`, Antigravity `ask_question`), or with numbered options when there is none",
    )
}

/// The result of a question that has ended, or of one that has not (`None`).
fn ended(world: &World<'_>, record: &QuestionRecord) -> Option<ActionResult> {
    let korean = world.korean;
    let id = &record.question_id;
    let mut data = json!({"question_id": id, "message_closed": record.message_closed});
    let (kind, message) = match &record.state {
        QuestionState::Waiting => return None,
        QuestionState::Answered {
            label, emoji, by, ..
        } => {
            data["outcome"] = json!("answered");
            data["choice"] = json!(label);
            data["choice_number"] = json!(record
                .options
                .iter()
                .position(|option| option.emoji == *emoji)
                .map(|index| index + 1));
            data["answered_by"] = json!(by);
            data["is_approval"] = json!(false);
            (
                ("success", 0, "hive.discord-question-answered"),
                say!(
                    korean,
                    "답을 받음: {label}. 이 답은 승인이 아니므로 승인이 필요한 일은 세션에서 따로 승인받기",
                    "Answered: {label}. This is not an approval: a step that needs one still needs it in the session",
                ),
            )
        }
        QuestionState::TimedOut { .. } => {
            let (work, rule) = no_reply(record.no_reply_mode, korean);
            data["outcome"] = json!("timed-out");
            data["no_reply_mode"] = json!(record.no_reply_mode.as_str());
            data["work"] = json!(work);
            (
                ("timed-out", 6, "hive.discord-question-timed-out"),
                say!(
                    korean,
                    "시간 안에 답이 없음. {rule}. 이제 답은 Discord가 아니라 세션에서만 받음",
                    "No answer in time. {rule}. From now on only the session takes the answer, not Discord",
                ),
            )
        }
        QuestionState::Cancelled { .. } => {
            data["outcome"] = json!("cancelled");
            (
                ("cancelled", 7, "hive.discord-question-cancelled"),
                say!(korean, "취소한 질문", "The question was withdrawn"),
            )
        }
    };
    let mut result = result(WAIT, kind, message, data);
    if matches!(record.state, QuestionState::TimedOut { .. }) {
        result.next_action = Some(format!("hive discord answer --id {id} --choice <option>"));
    }
    Some(result)
}

/// What the agent does without an answer: a stable word and a sentence.
const fn no_reply(mode: NoReplyMode, korean: bool) -> (&'static str, &'static str) {
    match (mode, korean) {
        (NoReplyMode::Auto, true) => (
            "continue-unless-all-blocked",
            "다른 일이 있으면 계속하고, 남은 일이 모두 이 답을 기다리면 멈추기",
        ),
        (NoReplyMode::Auto, false) => (
            "continue-unless-all-blocked",
            "Go on with other work; stop when everything left waits for this answer",
        ),
        (NoReplyMode::Manual, true) => ("stop", "세션에서 답을 받을 때까지 모든 작업 멈추기"),
        (NoReplyMode::Manual, false) => (
            "stop",
            "Stop all work until the user answers in the session",
        ),
        (NoReplyMode::Independent, true) => ("continue", "이 답이 필요 없는 일은 계속하기"),
        (NoReplyMode::Independent, false) => (
            "continue",
            "Go on with the work that does not need this answer",
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// Settings and the connection.

/// Why Discord cannot be used, as a result without its action.
struct Trouble {
    kind: (&'static str, u8, &'static str),
    message: String,
    data: Value,
    /// May pass on a later call; the seconds Discord asks to wait, when it does.
    retry: Option<u64>,
}

impl Trouble {
    fn result(self, world: &World<'_>, action: &'static str) -> ActionResult {
        let mut result = result(action, self.kind, self.message, self.data);
        result.next_action = Some(session_step(world.korean));
        result
    }

    fn not_configured(message: String, values: &Value) -> Self {
        Self {
            kind: ("not-configured", 4, "hive.discord-question-not-configured"),
            message,
            data: json!({"outcome": "not-configured", "missing": values}),
            retry: None,
        }
    }

    fn bot(error: BotError, korean: bool) -> Self {
        let name = super::BOT_TOKEN_ENV;
        if matches!(error, BotError::MissingToken | BotError::InvalidToken) {
            return Self::not_configured(
                say!(
                    korean,
                    "Discord로 묻지 못함: {name}의 값이 봇 토큰 형식이 아님",
                    "Cannot ask on Discord: the value in {name} does not look like a bot token",
                ),
                &json!(["bot-token"]),
            );
        }
        let cause = match (error, korean) {
            (BotError::Rejected(401), true) => "봇 토큰이 맞지 않음(HTTP 401)".to_owned(),
            (BotError::Rejected(401), false) => "the bot token is not valid (HTTP 401)".to_owned(),
            (BotError::Rejected(403), true) => {
                "봇에게 이 채널의 권한이 없음(HTTP 403). 메시지 보내기, 반응 추가, 메시지 기록 보기가 필요"
                    .to_owned()
            }
            (BotError::Rejected(403), false) => {
                "the bot lacks a permission in this channel (HTTP 403): Send Messages, Add Reactions and Read Message History"
                    .to_owned()
            }
            (BotError::Rejected(404), true) => "채널이나 질문 메시지가 없음(HTTP 404)".to_owned(),
            (BotError::Rejected(404), false) => {
                "the channel or the question's message is gone (HTTP 404)".to_owned()
            }
            (BotError::Rejected(status), true) => format!("요청 거부(HTTP {status})"),
            (BotError::Rejected(status), false) => format!("the request was refused (HTTP {status})"),
            (BotError::RateLimited(_), true) => "요청 횟수 제한이 풀리지 않음".to_owned(),
            (BotError::RateLimited(_), false) => "the rate limit did not end".to_owned(),
            (_, true) => "연결할 수 없음".to_owned(),
            (_, false) => "it could not be reached".to_owned(),
        };
        Self {
            kind: ("verification-failed", 5, "hive.discord-question-failed"),
            message: say!(korean, "Discord 오류: {cause}", "Discord error: {cause}"),
            data: json!({"outcome": "error", "reason": error.as_str(), "http_status": error.status()}),
            retry: may_pass(error).then_some(match error {
                BotError::RateLimited(seconds) => u64::from(seconds),
                _ => 0,
            }),
        }
    }
}

fn load_config(world: &World<'_>) -> Result<UserSetupConfig, Trouble> {
    let korean = world.korean;
    let config = crate::usage_tools::load_config(world.root).ok_or_else(|| {
        Trouble::not_configured(
            say!(
                korean,
                "Discord로 묻지 못함: 저장한 전역 Hive 설정이 없음. `{SETUP}`에서 설정",
                "Cannot ask on Discord: no global Hive setup is saved. Set it up with `{SETUP}`",
            ),
            &json!(["setup"]),
        )
    })?;
    if config.usage_monitor.discord.enabled {
        return Ok(config);
    }
    Err(Trouble::not_configured(
        say!(
            korean,
            "Discord로 묻지 못함: 설정에서 Discord가 꺼져 있음. 켜려면 `{SETUP}`",
            "Cannot ask on Discord: it is turned off in setup. To turn it on: `{SETUP}`",
        ),
        &json!(["enabled"]),
    ))
}

/// A bot with this computer's token, after the token, a channel and an answerer were found.
fn connect(
    world: &World<'_>,
    discord: &DiscordNoticePreferences,
) -> Result<Box<dyn DiscordBot>, Trouble> {
    let found = (world.token)();
    let missing = |answerers: bool| {
        missing::for_question(
            discord.channel_for(DiscordCategory::Decision).is_some(),
            answerers,
            &found,
        )
    };
    let refuse = |missing: missing::Missing| {
        Trouble::not_configured(missing.line(world.korean), &missing.values())
    };
    if let Some(missing) = missing(!discord.allowed_user_ids.is_empty()) {
        return Err(refuse(missing));
    }
    let token = found.as_ref().map_or("", |found| found.value.as_str());
    let bot = (world.connect)(token).map_err(|error| Trouble::bot(error, world.korean))?;
    if answerers(discord, bot.as_ref()).is_empty() {
        // Only the bot itself is saved, and its own reactions never answer.
        if let Some(missing) = missing(false) {
            return Err(refuse(missing));
        }
    }
    Ok(bot)
}

/// The people whose reactions count, by the settings of this moment. Never the bot.
fn answerers(discord: &DiscordNoticePreferences, bot: &dyn DiscordBot) -> Vec<String> {
    let own = bot.bot_user_id();
    discord
        .allowed_user_ids
        .iter()
        .filter(|id| Some(*id) != own.as_ref())
        .cloned()
        .collect()
}

/// Worth another try. An answer that is not Discord's, as behind a hotel login, counts as well.
fn may_pass(error: BotError) -> bool {
    error.transient() || error == BotError::InvalidResponse
}

/// Repeat one call through rate limits and lost connections, a few times.
fn patiently<T>(
    world: &World<'_>,
    mut call: impl FnMut() -> Result<T, BotError>,
) -> Result<T, BotError> {
    let mut pause = 1;
    for _ in 1..CALL_TRIES {
        match call() {
            Err(error) if may_pass(error) => {
                let asked = match error {
                    BotError::RateLimited(seconds) => u64::from(seconds),
                    _ => 0,
                };
                (world.sleep)(Duration::from_secs(
                    pause.max(asked).min(MAX_BACKOFF_SECONDS),
                ));
                pause *= 2;
            }
            other => return other,
        }
    }
    call()
}

// ---------------------------------------------------------------------------------------------
// Records.

struct Store {
    target: PinnedTarget,
    computer: String,
}

/// Why a question of this ID cannot be used here.
enum Refused {
    Unknown,
    OtherComputer,
    Broken(String),
}

impl Refused {
    fn result(self, world: &World<'_>, action: &'static str) -> ActionResult {
        let korean = world.korean;
        match self {
            Self::Unknown => result(
                action,
                ("error", 2, "hive.discord-question-unknown"),
                say!(
                    korean,
                    "이 컴퓨터에 그 번호의 질문 없음",
                    "This computer has no question with that ID",
                ),
                json!({"outcome": "error"}),
            ),
            Self::OtherComputer => result(
                action,
                ("blocked", 3, "hive.discord-question-other-computer"),
                say!(
                    korean,
                    "다른 컴퓨터가 물은 질문이라 답을 읽지 않음. 물은 컴퓨터에서 기다리기",
                    "Another computer asked this question, so its answer is not read here. Wait on the computer that asked",
                ),
                json!({"outcome": "error"}),
            ),
            Self::Broken(message) => broken(action, message),
        }
    }
}

fn random_hex(bytes: usize) -> Result<String, String> {
    use std::fmt::Write as _;
    let mut random = vec![0_u8; bytes];
    getrandom::fill(&mut random).map_err(|error| format!("cannot obtain randomness: {error}"))?;
    Ok(random.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    }))
}

/// `q-` and 16 lowercase hexadecimal digits; it also names the record file.
fn valid_id(id: &str) -> bool {
    id.strip_prefix("q-").is_some_and(|rest| {
        rest.len() == 16
            && rest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn record_path(id: &str) -> PathBuf {
    Path::new(FOLDER).join(format!("{id}.json"))
}

impl Store {
    /// `create` makes this computer's mark when there is none yet; only `ask` does.
    fn open(root: &Path, create: bool) -> Result<Self, String> {
        let text = |error: AdapterError| error.message().to_owned();
        let target = PinnedTarget::open_usage(root).map_err(text)?;
        let path = Path::new(COMPUTER_FILE);
        for _ in 0..3 {
            let saved = target
                .snapshot_bounded(path, MAX_RECORD_BYTES)
                .map_err(text)?;
            let mark = saved
                .bytes()
                .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
                .and_then(|value| value["computer_id"].as_str().map(str::to_owned))
                .filter(|mark| mark.starts_with("c-"));
            if mark.is_some() || !create {
                return Ok(Self {
                    target,
                    computer: mark.unwrap_or_default(),
                });
            }
            let fresh =
                json!({"schema_version": 1, "computer_id": format!("c-{}", random_hex(16)?)});
            // Another question may make it at the same moment: then read that one.
            match target.publish_runtime(path, &saved, fresh.to_string().as_bytes()) {
                Ok(_) | Err(AdapterError::Conflict(_)) => {}
                Err(error) => return Err(text(error)),
            }
        }
        Err("cannot save this computer's mark for Discord questions".to_owned())
    }

    fn load(&self, id: &str) -> Result<(QuestionRecord, FileSnapshot), Refused> {
        if !valid_id(id) {
            return Err(Refused::Unknown);
        }
        let snapshot = self
            .target
            .snapshot_bounded(&record_path(id), MAX_RECORD_BYTES)
            .map_err(|error| Refused::Broken(error.message().to_owned()))?;
        let bytes = snapshot.bytes().ok_or(Refused::Unknown)?;
        let record: QuestionRecord = serde_json::from_slice(bytes)
            .ok()
            .filter(|record: &QuestionRecord| {
                record.schema_version == QUESTION_RECORD_SCHEMA_VERSION && record.question_id == id
            })
            .ok_or_else(|| {
                Refused::Broken("the record of this Discord question is damaged".to_owned())
            })?;
        if self.computer.is_empty() || record.computer_id != self.computer {
            return Err(Refused::OtherComputer);
        }
        Ok((record, snapshot))
    }

    fn publish(
        &self,
        record: &QuestionRecord,
        expected: &FileSnapshot,
    ) -> Result<(), AdapterError> {
        let bytes = serde_json::to_vec(record)
            .map_err(|error| AdapterError::Internal(error.to_string()))?;
        self.target
            .publish_runtime(&record_path(&record.question_id), expected, &bytes)
            .map(|_| ())
    }

    /// Apply `change` to the record as it is on disk now. `change` returns false to leave it.
    /// Returns the record on disk afterwards and whether this call changed it.
    fn change(
        &self,
        id: &str,
        change: impl Fn(&mut QuestionRecord) -> bool,
    ) -> Result<(QuestionRecord, bool), Refused> {
        let mut last = String::new();
        for _ in 0..10 {
            let (mut record, snapshot) = self.load(id)?;
            if !change(&mut record) {
                return Ok((record, false));
            }
            match self.publish(&record, &snapshot) {
                Ok(()) => return Ok((record, true)),
                // Someone else was first: look at what they saved.
                Err(AdapterError::Conflict(message)) => last = message,
                Err(error) => return Err(Refused::Broken(error.message().to_owned())),
            }
        }
        Err(Refused::Broken(last))
    }
}

/// Make the message show how its question ended. Returns the record afterwards; its
/// `message_closed` says whether that worked. A state that changed meanwhile is shown again, so
/// the last edit always matches the record.
fn close(
    world: &World<'_>,
    store: &Store,
    bot: &mut dyn DiscordBot,
    channel: &str,
    id: &str,
) -> Result<QuestionRecord, Refused> {
    let mut record = store.load(id)?.0;
    for _ in 0..3 {
        let Some(content) = record.closed_content(world.korean) else {
            break;
        };
        if record.message_closed
            || patiently(world, || {
                bot.edit_message(channel, &record.message_id, &content)
            })
            .is_err()
        {
            break;
        }
        let shown = record.state.clone();
        let (now, _) = store.change(id, |record| {
            let same = record.state == shown && !record.message_closed;
            record.message_closed |= same;
            same
        })?;
        record = now;
    }
    Ok(record)
}

/// The channel of a question: the one saved channel that has the question's mark.
fn channel_of(discord: &DiscordNoticePreferences, record: &QuestionRecord) -> Option<String> {
    discord
        .channel_for(DiscordCategory::Decision)
        .into_iter()
        .chain(discord.default_channel_id.as_deref())
        .chain(discord.category_channels.values().map(String::as_str))
        .find(|channel| channel_mark(&record.question_id, channel) == record.channel_mark)
        .map(str::to_owned)
}

// ---------------------------------------------------------------------------------------------
// The three commands.

/// Refuse text that cannot or must not be shown on Discord. No refusal repeats the text.
fn check_text(world: &World<'_>, question: &str, options: &[String]) -> Option<ActionResult> {
    let korean = world.korean;
    let secret = std::iter::once(question)
        .chain(options.iter().map(String::as_str))
        .any(|text| {
            let lower = text.to_ascii_lowercase();
            crate::run::holds_likely_secret(text)
                || lower.contains("/api/webhooks/")
                || text
                    .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
                    .any(hive_core::discord_decision::plausible_bot_token)
        });
    if secret {
        return Some(result(
            ASK,
            ("error", 2, "hive.discord-question-secret"),
            say!(
                korean,
                "질문이나 선택지에 비밀번호, 키, 토큰, 웹훅 주소로 보이는 글이 있어 보내지 않음. 그 글을 빼고 다시 묻기",
                "Nothing was sent: the question or an option seems to hold a password, key, token or webhook address. Remove it and ask again",
            ),
            json!({"outcome": "error"}),
        ));
    }
    let count = question
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .count();
    if !(1..=MAX_QUESTION_CHARS).contains(&count) {
        return Some(input(
            ASK,
            say!(
                korean,
                "--question은 1–{MAX_QUESTION_CHARS}자여야 함(지금 {count}자)",
                "--question must be 1 to {MAX_QUESTION_CHARS} characters (now {count})",
            ),
        ));
    }
    validate_labels(options)
        .err()
        .map(|message| input(ASK, format!("--option: {message}")))
}

/// The record of a new question, by the settings of this moment. It has no message yet.
fn new_record(
    world: &World<'_>,
    config: &UserSetupConfig,
    (id, computer_id, channel): (&str, &str, &str),
    question: &str,
    options: &[String],
) -> QuestionRecord {
    let discord = &config.usage_monitor.discord;
    let asked_at = (world.now)();
    let wait = discord
        .decision_wait_seconds
        .unwrap_or(DEFAULT_DECISION_TIMEOUT_SECONDS)
        .min(MAX_DECISION_TIMEOUT_SECONDS);
    let mode = discord.no_reply_mode.unwrap_or(match config.work_style {
        Some(WorkStyle::Together) => NoReplyMode::Manual,
        _ => NoReplyMode::Auto,
    });
    QuestionRecord {
        schema_version: QUESTION_RECORD_SCHEMA_VERSION,
        question_id: id.to_owned(),
        computer_id: computer_id.to_owned(),
        computer: world.computer.clone(),
        project: world.project.clone(),
        question: question.to_owned(),
        options: reaction_options(options),
        message_id: String::new(),
        channel_mark: channel_mark(id, channel),
        asked_at,
        deadline: asked_at + wait,
        no_reply_mode: mode,
        state: QuestionState::Waiting,
        message_closed: false,
    }
}

fn ask(world: &World<'_>, question: &str, options: &[String]) -> ActionResult {
    let korean = world.korean;
    if let Some(refusal) = check_text(world, question, options) {
        return refusal;
    }
    let ready = load_config(world).and_then(|config| {
        let bot = connect(world, &config.usage_monitor.discord)?;
        Ok((config, bot))
    });
    let (config, mut bot) = match ready {
        Ok(ready) => ready,
        Err(trouble) => return trouble.result(world, ASK),
    };
    let discord = &config.usage_monitor.discord;
    let channel = discord
        .channel_for(DiscordCategory::Decision)
        .unwrap_or_default()
        .to_owned();
    let store = match Store::open(world.root, true) {
        Ok(store) => store,
        Err(message) => return broken(ASK, message),
    };
    let id = match random_hex(8) {
        Ok(random) => format!("q-{random}"),
        Err(message) => return broken(ASK, message),
    };
    let record = new_record(
        world,
        &config,
        (&id, &store.computer, &channel),
        question,
        options,
    );
    let content = record.request_content(korean);
    if MESSAGE_SEPARATOR.chars().count() + 1 + content.chars().count() > MAX_MESSAGE_CHARS {
        return input(
            ASK,
            say!(
                korean,
                "질문과 선택지를 합친 글이 Discord 메시지 하나({MAX_MESSAGE_CHARS}자)보다 김. 줄여서 다시 묻기",
                "The question and its options are longer than one Discord message ({MAX_MESSAGE_CHARS} characters). Shorten them and ask again",
            ),
        );
    }
    // Saved before the message exists, so a folder that cannot be written posts nothing.
    if let Err(error) = store.publish(&record, &FileSnapshot::Missing) {
        return broken(ASK, error.message().to_owned());
    }
    let posted = patiently(world, || bot.create_once(&channel, &content, &id));
    let message_id = match posted {
        Ok(message_id) => message_id,
        Err(error) => {
            if let Ok((_, snapshot)) = store.load(&id) {
                let _ = store.target.remove_runtime(&record_path(&id), &snapshot);
            }
            return Trouble::bot(error, korean).result(world, ASK);
        }
    };
    if let Err(refused) = store.change(&id, |record| {
        record.message_id.clone_from(&message_id);
        true
    }) {
        // Nobody could read an answer to this message, so it must not look open.
        let mut lost = record;
        lost.settle(QuestionState::Cancelled { at: (world.now)() });
        if let Some(content) = lost.closed_content(korean) {
            let _ = patiently(world, || bot.edit_message(&channel, &message_id, &content));
        }
        return refused.result(world, ASK);
    }
    let missing = record
        .options
        .iter()
        .filter(|option| {
            patiently(world, || {
                bot.add_reaction(&channel, &message_id, &option.emoji)
            })
            .is_err()
        })
        .count();
    asked(world, &record, missing)
}

/// The result of a posted question; `missing` of its numbers are not on the message.
fn asked(world: &World<'_>, record: &QuestionRecord, missing: usize) -> ActionResult {
    let korean = world.korean;
    let (id, mode) = (&record.question_id, record.no_reply_mode);
    let wait = record.deadline - record.asked_at;
    let minutes = wait.div_ceil(60);
    let mut message = say!(
        korean,
        "Discord에 질문을 올림. 질문 번호 {id}, 기다리는 시간 {minutes}분. 답은 승인이 아님",
        "Question posted on Discord. Question ID {id}, waiting time {minutes} min. Its answer is not an approval",
    );
    if missing > 0 {
        message.push_str(&say!(
            korean,
            ". 번호 {missing}개를 메시지에 붙이지 못함. 봇의 반응 추가 권한을 확인하고, 답하는 사람은 그 번호 이모지를 직접 추가",
            ". {missing} of its numbers could not be added: check the bot's Add Reactions permission; the person can add that number emoji by hand",
        ));
    }
    let hold = mode == NoReplyMode::Manual;
    if hold {
        message.push_str(&say!(
            korean,
            ". 질문마다 멈추는 설정이라 답이 올 때까지 다른 작업도 멈추기",
            ". Your setup stops at every question: hold all other work until the answer arrives",
        ));
    }
    let mut result = result(
        ASK,
        ("success", 0, "hive.discord-question-asked"),
        message,
        json!({"outcome": "asked", "question_id": id, "deadline": record.deadline,
            "wait_seconds": wait, "no_reply_mode": mode.as_str(), "hold_work": hold,
            "reactions_missing": missing, "is_approval": false}),
    );
    result.next_action = Some(format!("hive discord wait --id {id}"));
    result
}

/// Look once at the reactions of this question's own message.
fn look(
    world: &World<'_>,
    record: &QuestionRecord,
    bot: &mut Option<Box<dyn DiscordBot>>,
) -> Result<Option<ReactionOption>, Trouble> {
    let korean = world.korean;
    // Read every time: a person removed from the settings can no longer answer.
    let discord = load_config(world)?.usage_monitor.discord;
    let bot = match bot {
        Some(bot) => bot,
        None => bot.insert(connect(world, &discord)?),
    };
    let channel = channel_of(&discord, record).ok_or_else(|| Trouble {
        kind: ("verification-failed", 5, "hive.discord-question-channel-changed"),
        message: say!(
            korean,
            "질문을 올린 채널이 이제 설정에 없어 답을 읽지 못함",
            "The channel this question was posted in is no longer in the settings, so its answer cannot be read",
        ),
        data: json!({"outcome": "error", "reason": "channel-changed"}),
        retry: None,
    })?;
    let allowed = answerers(&discord, bot.as_ref());
    for option in &record.options {
        let users = bot
            .reaction_users(&channel, &record.message_id, &option.emoji)
            .map_err(|error| Trouble::bot(error, korean))?;
        if let Some(answer) = record.answer_from(&option.emoji, &users, &allowed) {
            return Ok(Some(answer.clone()));
        }
    }
    Ok(None)
}

/// Sleep, but end early once the record is no longer waiting.
fn rest(world: &World<'_>, store: &Store, id: &str, seconds: u64) {
    let mut left = seconds.max(1);
    while left > 0 {
        let step = left.min(LOCAL_SECONDS);
        (world.sleep)(Duration::from_secs(step));
        left -= step;
        if !store.load(id).is_ok_and(|(record, _)| record.waiting()) {
            return;
        }
    }
}

/// Wait until the question ends. Everything it needs is on disk, so a stopped wait is started
/// again with the same ID and goes on.
fn wait(world: &World<'_>, id: &str) -> ActionResult {
    let store = match Store::open(world.root, false) {
        Ok(store) => store,
        Err(message) => return broken(WAIT, message),
    };
    let mut bot = None;
    let mut failures = 0_u32;
    loop {
        let record = match store.load(id) {
            Ok((record, _)) => record,
            Err(refused) => return refused.result(world, WAIT),
        };
        if !record.waiting() {
            return finish(world, &store, &mut bot, record);
        }
        if record.message_id.is_empty() {
            return broken(
                WAIT,
                say!(
                    world.korean,
                    "이 질문은 올리는 도중에 끊겨 답을 받을 수 없음. 다시 묻기",
                    "This question was cut off while it was posted, so it cannot be answered. Ask again",
                ),
            );
        }
        // Before the look: an answer given during it is found by the next one.
        let now = (world.now)();
        let answer = look(world, &record, &mut bot);
        let late = |by: u64| now >= record.deadline.saturating_add(by);
        let next = match answer {
            Ok(Some(option)) => QuestionState::Answered {
                label: option.label,
                emoji: option.emoji,
                by: AnsweredBy::Discord,
                at: now,
            },
            Ok(None) if late(0) => QuestionState::TimedOut { at: now },
            Ok(None) => {
                failures = 0;
                let left = record.deadline - now;
                rest(world, &store, id, POLL_SECONDS.min(left));
                continue;
            }
            Err(trouble) => match trouble.retry {
                Some(asked) if !late(GRACE_SECONDS) => {
                    let pause = (POLL_SECONDS << failures.min(3)).min(MAX_BACKOFF_SECONDS);
                    failures += 1;
                    let left = (record.deadline + GRACE_SECONDS) - now;
                    rest(world, &store, id, pause.max(asked).min(left));
                    continue;
                }
                None if !late(0) => return still_open(world, id, trouble),
                _ => QuestionState::TimedOut { at: now },
            },
        };
        // Whoever was first is on disk now; the next pass reports it.
        if let Err(refused) = store.change(id, |record| record.settle(next.clone())) {
            return refused.result(world, WAIT);
        }
    }
}

/// A failure that waiting cannot fix. The question itself stays open.
fn still_open(world: &World<'_>, id: &str, trouble: Trouble) -> ActionResult {
    let mut result = trouble.result(world, WAIT);
    result.message.push_str(&say!(
        world.korean,
        ". 질문은 아직 열려 있음. 고친 뒤 `hive discord wait --id {id}`로 다시 기다리거나, 세션에서 받은 답을 `hive discord answer`로 기록",
        ". The question is still open: fix the cause and wait again with `hive discord wait --id {id}`, or record the session's answer with `hive discord answer`",
    ));
    if let Some(data) = &mut result.data {
        data["question_id"] = json!(id);
    }
    result
}

/// Close the message of an ended question when that is still to do, then report the end.
fn finish(
    world: &World<'_>,
    store: &Store,
    bot: &mut Option<Box<dyn DiscordBot>>,
    record: QuestionRecord,
) -> ActionResult {
    let record = close_ended(world, store, bot, record);
    ended(world, &record).unwrap_or_else(|| {
        broken(
            WAIT,
            "the record of this Discord question is damaged".to_owned(),
        )
    })
}

/// Best effort: a message that cannot be edited never hides the answer.
fn close_ended(
    world: &World<'_>,
    store: &Store,
    bot: &mut Option<Box<dyn DiscordBot>>,
    record: QuestionRecord,
) -> QuestionRecord {
    if record.message_closed || record.message_id.is_empty() {
        return record;
    }
    let Ok(config) = load_config(world) else {
        return record;
    };
    let discord = &config.usage_monitor.discord;
    if bot.is_none() {
        *bot = connect(world, discord).ok();
    }
    let (Some(bot), Some(channel)) = (bot, channel_of(discord, &record)) else {
        return record;
    };
    close(world, store, bot.as_mut(), &channel, &record.question_id).unwrap_or(record)
}

fn answer(world: &World<'_>, id: &str, choice: Option<&str>) -> ActionResult {
    let korean = world.korean;
    let store = match Store::open(world.root, false) {
        Ok(store) => store,
        Err(message) => return broken(ANSWER, message),
    };
    let record = match store.load(id) {
        Ok((record, _)) => record,
        Err(refused) => return refused.result(world, ANSWER),
    };
    let at = (world.now)();
    let next = match choice.map(|choice| record.option_for(choice)) {
        Some(Some(option)) => QuestionState::Answered {
            label: option.label.clone(),
            emoji: option.emoji.clone(),
            by: AnsweredBy::Session,
            at,
        },
        Some(None) => {
            let count = record.options.len();
            let mut result = input(
                ANSWER,
                say!(
                    korean,
                    "--choice가 이 질문의 선택지가 아님. 선택지의 글 그대로나 1–{count} 번호로 적기",
                    "--choice is not one of this question's options. Give the option's exact text or a number from 1 to {count}",
                ),
            );
            result.data = Some(json!({"outcome": "error", "question_id": id,
                "options": record.options.iter().map(|option| &option.label).collect::<Vec<_>>()}));
            return result;
        }
        None => QuestionState::Cancelled { at },
    };
    let (record, changed) = match store.change(id, |record| record.settle(next.clone())) {
        Ok(changed) => changed,
        Err(refused) => return refused.result(world, ANSWER),
    };
    let mut bot = None;
    let record = close_ended(world, &store, &mut bot, record);
    let Some(mut result) = ended(world, &record) else {
        return broken(
            ANSWER,
            "the record of this Discord question is damaged".to_owned(),
        );
    };
    result.action = ANSWER;
    if !changed {
        let standing = result.message;
        result.message = say!(
            korean,
            "이미 끝난 질문이라 바꾸지 않음. {standing}",
            "This question already ended, so nothing changed. {standing}",
        );
        (result.status, result.exit_code, result.code) =
            ("blocked", 3, "hive.discord-question-ended");
        result.next_action = None;
        return result;
    }
    if choice.is_none() {
        (result.status, result.exit_code) = ("success", 0);
    }
    if !record.message_closed {
        result.message.push_str(&say!(
            korean,
            ". Discord의 메시지는 바꾸지 못해 아직 열린 것처럼 보임. 거기서 누른 번호는 무시",
            ". The Discord message could not be changed and still looks open; taps there are ignored",
        ));
    }
    result
}

#[cfg(test)]
#[path = "ask_tests.rs"]
mod tests;
