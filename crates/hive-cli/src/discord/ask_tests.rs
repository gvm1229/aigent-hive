//! OV170-417 against a fake Discord: a real HTTP server on this computer, the real REST client,
//! real record files and a clock that only the waits move. Nothing here calls Discord.
use super::*;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const CHANNEL: &str = "333333333333333333";
const PERSON: &str = "111111111111111111";
const STRANGER: &str = "222222222222222222";
const BOT: &str = "999999999999999999";
/// A fault that is none: this request is served as usual.
const OK: u16 = 1;
const START: u64 = 1_800_000_000;

fn fake_token() -> String {
    use base64::Engine;
    let first = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(BOT);
    format!("{first}.abcdef.{}", "x".repeat(38))
}

#[derive(Default)]
struct Message {
    content: String,
    /// Emoji and the people who pressed it, the bot first.
    reactions: BTreeMap<String, Vec<String>>,
}

#[derive(Default)]
struct Server {
    messages: BTreeMap<String, Message>,
    nonces: BTreeMap<String, String>,
    /// `METHOD path` of every request.
    requests: Vec<String>,
    /// Answers for the next requests before normal service: a status, or 0 to hang up. A second
    /// value of true does the work first and then fails.
    faults: Vec<(u16, bool)>,
}

#[derive(Clone)]
struct Discord {
    server: Arc<Mutex<Server>>,
    api: String,
}

impl Discord {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        let server = Arc::new(Mutex::new(Server::default()));
        let shared = Arc::clone(&server);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let _ = serve(&stream, &shared);
                });
            }
        });
        Self { server, api }
    }

    fn press(&self, message: &str, number: usize, user: &str) {
        let emoji = reaction_options(&vec!["x".to_owned(); 10])[number - 1]
            .emoji
            .clone();
        self.server
            .lock()
            .unwrap()
            .messages
            .get_mut(message)
            .unwrap()
            .reactions
            .entry(emoji)
            .or_default()
            .push(user.to_owned());
    }

    /// The person takes every reaction back.
    fn clear(&self, message: &str) {
        let mut server = self.server.lock().unwrap();
        for users in server
            .messages
            .get_mut(message)
            .unwrap()
            .reactions
            .values_mut()
        {
            users.retain(|user| user == BOT);
        }
    }

    fn fail(&self, faults: &[(u16, bool)]) {
        self.server.lock().unwrap().faults = faults.to_vec();
    }

    fn content(&self, message: &str) -> String {
        self.server.lock().unwrap().messages[message]
            .content
            .clone()
    }

    fn requests(&self) -> Vec<String> {
        self.server.lock().unwrap().requests.clone()
    }

    fn message_count(&self) -> usize {
        self.server.lock().unwrap().messages.len()
    }
}

fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let (mut out, mut index) = (Vec::new(), 0);
    while index < bytes.len() {
        if bytes[index] == b'%' {
            out.push(u8::from_str_radix(&path[index + 1..index + 3], 16).unwrap());
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn serve(stream: &TcpStream, shared: &Mutex<Server>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let (method, path) = (
            words.next().unwrap_or_default().to_owned(),
            words.next().unwrap_or_default().to_owned(),
        );
        let mut length = 0;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header)?;
            if header.trim().is_empty() {
                break;
            }
            let lower = header.to_ascii_lowercase();
            if let Some(value) = lower.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let mut server = shared.lock().unwrap();
        server.requests.push(format!("{method} {path}"));
        let fault = (!server.faults.is_empty()).then(|| server.faults.remove(0));
        let mut reply = (200, String::from("[]"));
        if fault.is_none_or(|(_, works)| works) {
            reply = act(&mut server, &method, &path, &body);
        }
        drop(server);
        match fault {
            Some((OK, _)) => {}
            Some((0, _)) => return stream.shutdown(std::net::Shutdown::Both),
            Some((status, _)) => reply = (status, "{}".to_owned()),
            None => {}
        }
        let mut out = stream;
        write!(
            out,
            "HTTP/1.1 {} X\r\nretry-after: 7\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
            reply.0,
            if reply.0 == 204 { 0 } else { reply.1.len() },
            if reply.0 == 204 { "" } else { &reply.1 }
        )?;
        out.flush()?;
    }
}

fn act(server: &mut Server, method: &str, path: &str, body: &[u8]) -> (u16, String) {
    let path = path.split('?').next().unwrap();
    let parts: Vec<String> = path.trim_matches('/').split('/').map(decode).collect();
    assert_eq!(
        (parts[0].as_str(), parts[1].as_str()),
        ("channels", CHANNEL)
    );
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    if method == "POST" && parts.len() == 3 {
        assert_eq!(body["allowed_mentions"]["parse"], json!([]));
        assert_eq!(body["enforce_nonce"], true);
        let nonce = body["nonce"].as_str().unwrap().to_owned();
        assert!(nonce.len() <= 25, "{nonce}");
        let id = server
            .nonces
            .get(&nonce)
            .cloned()
            .unwrap_or_else(|| format!("{}", 500_000_000_000_000_001 + server.messages.len()));
        server.nonces.insert(nonce, id.clone());
        server.messages.entry(id.clone()).or_default().content =
            body["content"].as_str().unwrap().to_owned();
        return (200, json!({"id": id}).to_string());
    }
    let Some(message) = server.messages.get_mut(&parts[3]) else {
        return (404, "{}".to_owned());
    };
    match (method, parts.len()) {
        ("PATCH", 4) => {
            body["content"]
                .as_str()
                .unwrap()
                .clone_into(&mut message.content);
            (200, json!({"id": parts[3]}).to_string())
        }
        ("PUT", 7) => {
            message
                .reactions
                .insert(parts[5].clone(), vec![BOT.to_owned()]);
            (204, String::new())
        }
        ("GET", 6) => {
            let users: Vec<Value> = message
                .reactions
                .get(&parts[5])
                .into_iter()
                .flatten()
                .map(|id| json!({"id": id}))
                .collect();
            (200, Value::from(users).to_string())
        }
        other => panic!("unexpected call {other:?}"),
    }
}

/// One computer: its own user folder and clock, and the shared fake Discord.
struct Computer {
    root: tempfile::TempDir,
    name: &'static str,
    discord: Discord,
    clock: Cell<u64>,
    sleeps: Cell<u32>,
}

const ON: &str = "    enabled: true\n    default_channel_id: '333333333333333333'\n    allowed_user_ids: ['111111111111111111']\n";

impl Computer {
    fn new(name: &'static str, discord: &Discord) -> Self {
        let computer = Self {
            root: crate::test_tempdir(),
            name,
            discord: discord.clone(),
            clock: Cell::new(START),
            sleeps: Cell::new(0),
        };
        computer.setup("", ON);
        computer
    }

    fn setup(&self, extra: &str, discord: &str) {
        let config = self.root.path().join(".hive/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("user-setup.yml"),
            format!("schema_version: 1\ninterface_language: en\n{extra}wiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n{discord}    request_privacy: summary\n    message_fields:\n      - project\n"),
        )
        .unwrap();
        assert!(crate::usage_tools::load_config(self.root.path()).is_some());
    }

    /// Run with a hook that is called after every wait, with the number of waits so far.
    fn with<T>(&self, during: &dyn Fn(u32), act: impl FnOnce(&World<'_>) -> T) -> T {
        self.with_token(Some(&fake_token()), during, act)
    }

    fn with_token<T>(
        &self,
        value: Option<&str>,
        during: &dyn Fn(u32),
        act: impl FnOnce(&World<'_>) -> T,
    ) -> T {
        act(&World {
            root: self.root.path(),
            korean: false,
            computer: self.name.to_owned(),
            project: "demo".to_owned(),
            now: &|| self.clock.get(),
            sleep: &|time| {
                self.clock.set(self.clock.get() + time.as_secs());
                self.sleeps.set(self.sleeps.get() + 1);
                during(self.sleeps.get());
            },
            token: &|| {
                value
                    .map(|value| token::Found {
                        value: value.to_owned(),
                        source: token::Source::Environment,
                    })
                    .ok_or(token::Missing::NotSet)
            },
            connect: &|token| Ok(Box::new(RestBot::fake(token, &self.discord.api))),
        })
    }

    fn ask(&self) -> (String, String) {
        let result = self.with(&|_| {}, |world| {
            ask(world, "Which color?", &["blue".into(), "green".into()])
        });
        assert_eq!(result.exit_code, 0, "{}", shown(&result));
        let id = result.data.unwrap()["question_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let message = self.record(&id).message_id;
        (id, message)
    }

    fn wait(&self, id: &str) -> ActionResult {
        self.with(&|_| {}, |world| wait(world, id))
    }

    fn answer(&self, id: &str, choice: Option<&str>) -> ActionResult {
        self.with(&|_| {}, |world| answer(world, id, choice))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.root.path().join(record_path(id))
    }

    fn record(&self, id: &str) -> QuestionRecord {
        serde_json::from_slice(&std::fs::read(self.file(id)).unwrap()).unwrap()
    }
}

/// All of a result, as `--output json` shows it.
fn shown(result: &ActionResult) -> String {
    serde_json::to_string(result).unwrap()
}

fn choice(result: &ActionResult) -> &str {
    result.data.as_ref().unwrap()["choice"]
        .as_str()
        .unwrap_or("none")
}

/// Two computers, one bot, channel, person and question text; the answers arrive in reverse
/// order and one `wait` starts again in the middle.
#[test]
fn two_computers_never_take_each_others_answer() {
    let discord = Discord::start();
    let (pc, mac) = (
        Computer::new("STUDY-PC", &discord),
        Computer::new("macbook", &discord),
    );
    // Each thread owns its computer while it asks, so both messages are posted at once.
    let asks = |computer: Computer| {
        move || {
            let asked = computer.ask();
            (computer, asked)
        }
    };
    let ((pc, (first, on_pc)), (mac, (second, on_mac))) = std::thread::scope(|scope| {
        let (a, b) = (scope.spawn(asks(pc)), scope.spawn(asks(mac)));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_ne!(first, second);
    assert_ne!(on_pc, on_mac);
    assert!(discord.content(&on_pc).contains("STUDY-PC"));
    assert!(discord.content(&on_mac).contains("macbook"));

    // The question asked last is answered first. The PC keeps waiting to its deadline.
    discord.press(&on_mac, 2, PERSON);
    let stopped = pc.with(
        &|waits| {
            if waits == 20 {
                // Stands for a killed `wait`: nothing but the files is left.
                std::panic::resume_unwind(Box::new("killed"));
            }
        },
        |world| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wait(world, &first))).is_err()
        },
    );
    assert!(stopped, "the PC must not end with the answer to the Mac");
    assert!(pc.record(&first).waiting());
    let answered = mac.wait(&second);
    assert_eq!((answered.exit_code, choice(&answered)), (0, "green"));

    discord.press(&on_pc, 1, PERSON);
    let answered = pc.wait(&first);
    assert_eq!((answered.exit_code, choice(&answered)), (0, "blue"));
    assert_eq!(choice(&mac.wait(&second)), "green");

    // Not even the other computer's own record file helps: its mark is not this computer's.
    std::fs::copy(pc.file(&first), mac.file(&first)).unwrap();
    let before = discord.requests().len();
    for result in [
        mac.wait(&first),
        mac.answer(&first, Some("green")),
        mac.answer(&first, None),
    ] {
        assert_eq!(result.exit_code, 3);
        assert_eq!(result.code, "hive.discord-question-other-computer");
        assert_eq!(choice(&result), "none");
    }
    assert_eq!(discord.requests().len(), before, "Discord was not called");
    assert_eq!(mac.wait("q-0000000000000000").exit_code, 2);
    // No call ever lists a channel's messages.
    assert!(!discord
        .requests()
        .iter()
        .any(|call| call.starts_with("GET") && !call.contains("/reactions/")));
}

#[test]
fn the_message_starts_with_one_separator_and_closes_with_the_answer() {
    let discord = Discord::start();
    let pc = Computer::new("STUDY-PC", &discord);
    let (id, message) = pc.ask();
    let open = discord.content(&message);
    assert!(
        open.starts_with(&format!("{MESSAGE_SEPARATOR}\n")),
        "{open}"
    );
    assert_eq!(open.matches(MESSAGE_SEPARATOR).count(), 1);
    // Sixteen characters fit one line of a phone.
    assert_eq!(open.lines().next().unwrap().chars().count(), 16);
    for part in ["Which color?", "blue", "demo", &id, "not an approval"] {
        assert!(open.contains(part), "{part}: {open}");
    }
    // The bot's own reactions are there and never answer.
    let result = pc.with(
        &|waits| {
            if waits == 12 {
                discord.press(&message, 1, PERSON);
            }
        },
        |world| wait(world, &id),
    );
    assert_eq!((result.exit_code, choice(&result)), (0, "blue"));
    let data = result.data.unwrap();
    assert_eq!(data["answered_by"], "discord");
    assert_eq!(data["choice_number"], 1);
    assert_eq!(data["is_approval"], false);
    assert_eq!(data["message_closed"], true);
    let closed = discord.content(&message);
    assert!(
        closed.contains("Answered") && closed.contains("🔒"),
        "{closed}"
    );
}

#[test]
fn an_unregistered_person_never_answers_and_the_time_runs_out() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    discord.press(&message, 1, STRANGER);
    let result = pc.wait(&id);
    assert_eq!((result.exit_code, result.status), (6, "timed-out"));
    assert_eq!(result.data.unwrap()["outcome"], "timed-out");
    let waited = pc.clock.get() - START;
    assert!((1800..1830).contains(&waited), "{waited}");
    assert!(discord.content(&message).contains("No answer in time"));
    // Too late on Discord, still in time in the session.
    discord.press(&message, 1, PERSON);
    assert_eq!(pc.wait(&id).exit_code, 6);
    let session = pc.answer(&id, Some("2"));
    assert_eq!((session.exit_code, choice(&session)), (0, "green"));
    assert!(discord
        .content(&message)
        .contains("Answered in the session"));
}

#[test]
fn a_person_removed_from_the_settings_can_no_longer_answer() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    pc.setup("", &ON.replace(PERSON, STRANGER));
    discord.press(&message, 1, PERSON);
    assert_eq!(pc.wait(&id).exit_code, 6);
}

#[test]
fn the_first_answer_stays_whatever_is_pressed_later() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    discord.press(&message, 2, PERSON);
    assert_eq!(choice(&pc.wait(&id)), "green");
    let saved = std::fs::read(pc.file(&id)).unwrap();
    discord.clear(&message);
    discord.press(&message, 1, PERSON);
    assert_eq!(choice(&pc.wait(&id)), "green");
    for late in [pc.answer(&id, Some("blue")), pc.answer(&id, None)] {
        assert_eq!((late.exit_code, choice(&late)), (3, "green"));
        assert_eq!(late.code, "hive.discord-question-ended");
    }
    assert_eq!(std::fs::read(pc.file(&id)).unwrap(), saved);
}

#[test]
fn a_session_answer_ends_the_wait_and_closes_the_message() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    let result = pc.with(
        &|waits| {
            if waits == 7 {
                pc.with(&|_| {}, |world| {
                    assert_eq!(answer(world, &id, Some("blue")).exit_code, 0);
                });
            }
        },
        |world| wait(world, &id),
    );
    assert_eq!((result.exit_code, choice(&result)), (0, "blue"));
    assert_eq!(result.data.unwrap()["answered_by"], "session");
    assert_eq!(pc.sleeps.get(), 7, "the wait ends at its next local look");
    assert!(discord
        .content(&message)
        .contains("Answered in the session"));
    let wrong = pc.answer(&id, Some("red"));
    assert_eq!(wrong.exit_code, 2);
}

#[test]
fn a_withdrawn_question_ends_the_wait_with_its_own_exit_code() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    assert_eq!(pc.answer(&id, None).exit_code, 0);
    discord.press(&message, 1, PERSON);
    let result = pc.wait(&id);
    assert_eq!((result.exit_code, result.status), (7, "cancelled"));
    assert!(discord.content(&message).contains("withdrawn"));
}

/// Many times at once: exactly one of the two answers is saved, and everybody reports that one.
#[test]
fn of_two_answers_at_the_same_moment_one_wins() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    for _ in 0..8 {
        let (id, message) = pc.ask();
        discord.press(&message, 1, PERSON);
        let root = pc.root.path().to_owned();
        let settle = |label: &'static str, by| {
            let (root, id) = (root.clone(), id.clone());
            move || {
                let store = Store::open(&root, false).unwrap();
                store
                    .change(&id, |record| {
                        record.settle(QuestionState::Answered {
                            label: label.to_owned(),
                            emoji: "x".to_owned(),
                            by,
                            at: 1,
                        })
                    })
                    .ok()
                    .unwrap()
            }
        };
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(settle("blue", AnsweredBy::Discord));
            let b = scope.spawn(settle("green", AnsweredBy::Session));
            (a.join().unwrap(), b.join().unwrap())
        });
        assert!(a.1 != b.1, "exactly one wins");
        assert_eq!(a.0.state, b.0.state);
        assert_eq!(pc.record(&id).state, a.0.state);
    }
}

#[test]
fn rate_limits_and_lost_connections_do_not_end_the_wait() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    // Posting: a limit, a connection lost after Discord already took the message, then success.
    // The two numbers: a limit and a server error before each is there.
    discord.fail(&[
        (429, false),
        (0, true),
        (OK, true),
        (429, false),
        (OK, true),
        (503, false),
    ]);
    let (id, message) = pc.ask();
    assert_eq!(discord.message_count(), 1, "the person sees one question");
    assert_eq!(
        discord.server.lock().unwrap().messages[&message]
            .reactions
            .len(),
        2
    );
    discord.fail(&[
        (429, false),
        (0, false),
        (500, false),
        (0, false),
        (429, false),
    ]);
    let before = pc.clock.get();
    discord.press(&message, 2, PERSON);
    let result = pc.wait(&id);
    assert_eq!((result.exit_code, choice(&result)), (0, "green"));
    assert!(pc.clock.get() - before > 100, "the pauses grow");
}

#[test]
fn an_answer_hidden_by_an_outage_at_the_deadline_still_counts() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    discord.press(&message, 1, PERSON);
    pc.clock.set(START + 1801);
    discord.fail(&[(0, false)]);
    assert_eq!(choice(&pc.wait(&id)), "blue");
    // An outage that lasts ends as "no answer", not as an endless wait.
    let (id, _) = pc.ask();
    discord.fail(&[(503, false); 1000]);
    assert_eq!(pc.wait(&id).exit_code, 6);
}

#[test]
fn a_failure_that_waiting_cannot_fix_is_an_error_and_the_question_stays_open() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let (id, message) = pc.ask();
    discord.fail(&[(403, false)]);
    let result = pc.wait(&id);
    assert_eq!(
        (result.exit_code, result.code),
        (5, "hive.discord-question-failed")
    );
    assert!(result.message.contains("still open"), "{}", result.message);
    assert!(result.next_action.unwrap().contains("AskUserQuestion"));
    pc.setup("", &ON.replace(CHANNEL, "444444444444444444"));
    assert_eq!(pc.wait(&id).code, "hive.discord-question-channel-changed");
    pc.setup("", ON);
    discord.press(&message, 1, PERSON);
    assert_eq!(pc.wait(&id).exit_code, 0);
    // A refused message leaves no record behind.
    discord.fail(&[(403, false)]);
    let refused = pc.with(&|_| {}, |world| {
        ask(world, "Again?", &["a".into(), "b".into()])
    });
    assert_eq!(refused.exit_code, 5);
    let records = std::fs::read_dir(pc.root.path().join(FOLDER))
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("q-")
        })
        .count();
    assert_eq!(records, 1);
}

#[test]
fn an_empty_value_names_itself_and_the_way_to_ask_in_the_session() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let options = ["a".to_owned(), "b".to_owned()];
    let bad_token = format!("no-token-{}", "z".repeat(60));
    let without = |line: &str| {
        ON.lines()
            .filter(|kept| !kept.contains(line))
            .fold(String::new(), |text, kept| text + kept + "\n")
    };
    let good = Some(fake_token());
    for (discord_setup, token, missing) in [
        ("    enabled: false\n".to_owned(), good.clone(), "enabled"),
        (ON.to_owned(), None, "bot-token"),
        (without("default_channel_id"), good.clone(), "channel"),
        (
            without("allowed_user_ids"),
            good.clone(),
            "allowed-user-ids",
        ),
        (ON.replace(PERSON, BOT), good.clone(), "allowed-user-ids"),
    ] {
        pc.setup("", &discord_setup);
        let result = pc.with_token(token.as_deref(), &|_| {}, |world| {
            ask(world, "Which?", &options)
        });
        assert_eq!(result.exit_code, 4, "{missing}: {}", shown(&result));
        assert_eq!(result.code, "hive.discord-question-not-configured");
        assert_eq!(result.data.as_ref().unwrap()["missing"], json!([missing]));
        assert!(result
            .next_action
            .as_ref()
            .unwrap()
            .contains("AskUserQuestion"));
        assert!(!shown(&result).contains(CHANNEL));
    }
    std::fs::remove_file(pc.root.path().join(".hive/config/user-setup.yml")).unwrap();
    let none = pc.with(&|_| {}, |world| ask(world, "Which?", &options));
    assert_eq!(none.exit_code, 4);
    assert_eq!(discord.requests(), Vec::<String>::new());
    let shape = Trouble::bot(RestBot::from_token(&bad_token).unwrap_err(), true);
    assert_eq!(shape.kind.1, 4);
    assert!(!shape.message.contains("zzz"));
}

#[test]
fn secrets_are_refused_and_no_value_reaches_a_result_or_a_record() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let token = fake_token();
    let webhook = "https://discord.com/api/webhooks/123/abc";
    for (question, option) in [
        (format!("Use {token}?"), "yes".to_owned()),
        (format!("token={token}"), "yes".to_owned()),
        ("Which address?".to_owned(), webhook.to_owned()),
        ("password: hunter2-Long-Secret".to_owned(), "yes".to_owned()),
    ] {
        let result = pc.with(&|_| {}, |world| {
            ask(world, &question, &["no".into(), option])
        });
        assert_eq!(result.code, "hive.discord-question-secret");
        assert_eq!(result.exit_code, 2);
        let shown = shown(&result);
        for value in [token.as_str(), webhook, "hunter2"] {
            assert!(!shown.contains(value), "{shown}");
        }
    }
    assert_eq!(discord.requests(), Vec::<String>::new());

    let (id, message) = pc.ask();
    discord.press(&message, 1, PERSON);
    let shown = shown(&pc.wait(&id)) + &shown(&pc.answer(&id, Some("1")));
    let record = std::fs::read_to_string(pc.file(&id)).unwrap();
    for value in [token.as_str(), CHANNEL, PERSON] {
        assert!(!shown.contains(value), "{shown}");
        assert!(!record.contains(value), "{record}");
    }
}

#[test]
fn limits_are_named_and_a_long_question_is_never_cut() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let two = ["a".to_owned(), "b".to_owned()];
    let long_options: Vec<String> = (0..10).map(|n| format!("{n}{}", "*".repeat(79))).collect();
    for (question, options) in [
        ("", &two[..]),
        (&"x".repeat(701), &two[..]),
        ("Which?", &two[..1]),
        (&"*".repeat(700), &long_options[..]),
    ] {
        let result = pc.with(&|_| {}, |world| ask(world, question, options));
        assert_eq!((result.exit_code, result.code), (2, "hive.invalid-input"));
    }
    assert_eq!(discord.requests(), Vec::<String>::new());
}

/// The saved no-reply mode wins; without one only "together" holds the work.
#[test]
fn the_no_reply_mode_and_waiting_time_follow_the_setup() {
    let discord = Discord::start();
    let pc = Computer::new("pc", &discord);
    let saved = |mode: &str| format!("{ON}    no_reply_mode: {mode}\n");
    for (style, setup, mode, work) in [
        ("", ON.to_owned(), "auto", "continue-unless-all-blocked"),
        (
            "entrust",
            ON.to_owned(),
            "auto",
            "continue-unless-all-blocked",
        ),
        (
            "short",
            ON.to_owned(),
            "auto",
            "continue-unless-all-blocked",
        ),
        ("together", ON.to_owned(), "manual", "stop"),
        (
            "together",
            saved("auto"),
            "auto",
            "continue-unless-all-blocked",
        ),
        ("entrust", saved("manual"), "manual", "stop"),
        ("together", saved("independent"), "independent", "continue"),
    ] {
        let style = if style.is_empty() {
            String::new()
        } else {
            format!("work_style: {style}\n")
        };
        pc.setup(
            &style,
            &format!("{setup}    decision_wait_seconds: 86400\n"),
        );
        let asked = pc.with(&|_| {}, |world| {
            ask(world, "Which?", &["a".into(), "b".into()])
        });
        let data = asked.data.unwrap();
        assert_eq!(data["no_reply_mode"], mode, "{style}");
        assert_eq!(data["hold_work"], mode == "manual");
        assert_eq!(data["wait_seconds"], 86_400);
        let id = data["question_id"].as_str().unwrap();
        pc.clock.set(pc.clock.get() + 86_401);
        assert_eq!(pc.wait(id).data.unwrap()["work"], work, "{style}");
    }
}

#[test]
fn arguments_are_checked_without_repeating_them() {
    let parse = |line: &[&str]| {
        parse(
            &line
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        parse(&[
            "ask",
            "--question",
            "Q",
            "--option",
            "a",
            "--option",
            "b",
            "--output",
            "json"
        ])
        .unwrap(),
        (
            Request::Ask {
                question: "Q".into(),
                options: vec!["a".into(), "b".into()]
            },
            None
        )
    );
    assert_eq!(
        parse(&["answer", "--id", "q-1", "--cancel", "--user-root", "r"]).unwrap(),
        (
            Request::Answer {
                id: "q-1".into(),
                choice: None
            },
            Some("r".into())
        )
    );
    for wrong in [
        &["ask", "--option", "a"][..],
        &["ask", "--question", "Q", "--question", "R"],
        &["ask", "--question", "Q", "secret-word"],
        &["wait"],
        &["wait", "--id", "q-1", "--choice", "secret-word"],
        &["answer", "--id", "q-1"],
        &["answer", "--id", "q-1", "--cancel", "--choice", "a"],
        &["answer", "--id", "q-1", "--cancel", "--cancel"],
        &["ask", "--question", "Q", "--output", "secret-word"],
    ] {
        assert!(
            !parse(wrong).unwrap_err().contains("secret-word"),
            "{wrong:?}"
        );
    }
    for id in [
        "q-1",
        "../q-0000000000000000",
        "q-000000000000000G",
        "q-0000000000000000x",
    ] {
        assert!(!valid_id(id), "{id}");
    }
}

#[test]
fn both_help_texts_name_every_exit_code_and_only_seven_day_old_questions_are_removed() {
    use hive_core::state_registry::{Cleanup, CLEANUP_TARGETS};
    for help in [HELP_EN, HELP_KO] {
        for code in 0..=7 {
            assert!(help.contains(&format!("\n    {code}   ")), "{code}: {help}");
        }
    }
    let target = CLEANUP_TARGETS
        .iter()
        .find(|target| target.folder == FOLDER)
        .unwrap();
    assert_eq!(
        (target.prefix, target.cleanup),
        ("q-", Cleanup::RetainDays(7))
    );
    const { assert!(MAX_DECISION_TIMEOUT_SECONDS < 7 * 86_400) };
}
