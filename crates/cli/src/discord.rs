//! Questions and notices in the user's own Discord channel.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use hive_core::{Outcome, Question, Settings, State, Store};
use hive_discord::{Account, BUSY, Request, Waiting};
use hive_knowledge::{matching, sensitive};

use crate::{args, hive_home, knowledge, say};

/// Seconds between two looks for an answer.
const PAUSE: u64 = 15;

pub fn run(command: args::Discord) -> Result<(), String> {
    let hive = hive_home()?;
    match command {
        args::Discord::Connect => connect(&hive),
        args::Discord::Disconnect => {
            Account::forget(&hive)?;
            say!(
                "Disconnected. Delete the webhook and the bot in Discord too if you need neither."
            );
            Ok(())
        }
        args::Discord::Status => {
            match Account::read(&hive)? {
                None => say!("Discord is not connected."),
                Some(account) if account.bot.is_some() => {
                    say!("Discord gets notices and questions, and you can answer there.");
                }
                Some(_) => say!("Discord gets notices and questions. Answers need a bot."),
            }
            Ok(())
        }
        args::Discord::Send { text } => {
            let account = Account::read(&hive)?.ok_or("Discord is not connected")?;
            if private(&text)? {
                return Err(
                    "this may hold something personal or confidential, so it was not sent; \
                            say it without that"
                        .to_owned(),
                );
            }
            account.send(&http, &text, &[])?;
            println!("Sent.");
            Ok(())
        }
    }
}

/// Asks the user for the keys. Only a person may do this, so that no agent ever sees them.
fn connect(hive: &Path) -> Result<(), String> {
    if !io::stdin().is_terminal() {
        return Err("the user runs this in their own terminal, because it asks for keys that no \
                    agent should see"
            .to_owned());
    }
    say!(
        "1. In Discord open the settings of a channel that only you can see, then Integrations, \
         Webhooks, New Webhook, Copy Webhook URL."
    );
    let mut account = Account::new(&line("Webhook URL")?)?;
    say!(
        "2. To answer from Discord you need a bot. On https://discord.com/developers/applications \
         create an application, open Bot and copy its token. Under OAuth2 choose `bot` with View \
         Channels, Read Message History and Add Reactions, and open the address to invite it. \
         Press Enter to go without."
    );
    let token = line("Bot token")?;
    if token.trim().is_empty() {
        account.send(&http, &text("Hive is connected."), &[])?;
    } else {
        say!("3. Click the check mark under the new message in Discord. Only your clicks count.");
        let mut left = 40;
        account.connect_bot(
            &http,
            &token,
            &text("Click the check mark to connect Hive."),
            &mut || {
                thread::sleep(Duration::from_secs(3));
                left -= 1;
                left > 0
            },
        )?;
    }
    account.write(hive)?;
    say!("Connected. The keys stay on this computer.");
    Ok(())
}

fn line(name: &str) -> Result<String, String> {
    print!("{name}: ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut text = String::new();
    io::stdin().lock().read_line(&mut text).map_err(|e| e.to_string())?;
    Ok(text)
}

/// A text for the channel in the user's language.
fn text(english: &str) -> String {
    let language = hive_home().and_then(|hive| Settings::read(&hive)).ok();
    let language = language.and_then(|settings| settings.language);
    hive_core::say(language.unwrap_or_else(crate::system_language), english)
}

/// Puts a new question into the channel. Without a connection nothing happens.
pub fn ask(store: &Store, project: &Path, question: &Question) -> Result<(), String> {
    let Some(account) = Account::read(&hive_home()?)? else { return Ok(()) };
    let name = project.file_name().unwrap_or_default().to_string_lossy();
    let whole = format!("{}\n{}", question.text, question.options.join("\n"));
    if private(&whole)? {
        let hint = text(
            "A question waits for you. It may hold something personal, so it is only in the app.",
        );
        account.send(&http, &format!("**{name}** · q{}\n{hint}", question.id), &[])?;
        return Ok(());
    }
    let mut message = format!("**{name}** · q{}\n{}", question.id, question.text);
    if let Some(option) = &question.recommended {
        message.push_str(&format!("\n{}: {option}", text("Suggested")));
    }
    let posted = account.send(&http, &message, &question.options)?;
    if !posted.options.is_empty() {
        let mut waiting = Waiting::read(store.local())?;
        waiting.posted.insert(question.id, posted);
        waiting.write(store.local())?;
    }
    Ok(())
}

/// Waits until the user answered one of the questions, then says which. An agent runs this in the
/// background, and its end wakes the agent where the host does that.
pub fn wait(store: &Store, minutes: u32) -> Result<(), String> {
    let account = Account::read(&hive_home()?)?.ok_or("Discord is not connected")?;
    if account.bot.is_none() {
        return Err(
            "answers from Discord need a bot; the user adds one with `hive discord connect`"
                .to_owned(),
        );
    }
    for _ in 0..u64::from(minutes) * 60 / PAUSE {
        let found = collect(store, &account);
        match found {
            Ok(found) if !found.is_empty() => {
                found.iter().for_each(|line| println!("{line}"));
                return Ok(());
            }
            Ok(_) if Waiting::read(store.local())?.posted.is_empty() => {
                println!("No question waits in Discord any more. See `hive question list`.");
                return Ok(());
            }
            // The network may be gone for a while on a computer that sleeps.
            Ok(_) | Err(_) => {}
        }
        thread::sleep(Duration::from_secs(PAUSE));
    }
    println!("No answer yet. Run this again if you still need one.");
    Ok(())
}

/// Takes the answers that came while no session was open.
pub fn look(store: &Store) -> Result<(), String> {
    match Account::read(&hive_home()?)? {
        Some(account) if account.bot.is_some() => collect(store, &account).map(|_| ()),
        _ => Ok(()),
    }
}

/// Whether a session should look for answers.
pub fn waits(store: &Store) -> bool {
    Waiting::read(store.local()).is_ok_and(|waiting| !waiting.posted.is_empty())
}

fn collect(store: &Store, account: &Account) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let state = store.read()?;
    for (id, posted) in Waiting::read(store.local())?.posted {
        let open = state.unanswered().iter().any(|question| question.id == id);
        let answer = match account.answer(&http, &posted) {
            Err(error) if error == BUSY => return Ok(found),
            _ if !open => None,
            other => other?,
        };
        if let Some(answer) = &answer {
            let before = store.update(|state| state.answer(id, answer))?;
            found.push(told(id, answer, before.as_deref()));
        }
        if !open || answer.is_some() {
            // Read again, since an agent may have asked something new in the meantime.
            let mut waiting = Waiting::read(store.local())?;
            waiting.posted.remove(&id);
            waiting.answered.extend(answer.map(|_| id));
            waiting.write(store.local())?;
        }
    }
    Ok(found)
}

/// What a session hears about answers from Discord, each once.
pub fn news(
    store: &Store,
    state: &State,
    mut first: impl FnMut(&str) -> bool,
) -> Result<Option<String>, String> {
    let answered = Waiting::read(store.local())?.answered;
    let lines: Vec<String> = state
        .questions
        .iter()
        .filter(|question| answered.contains(&question.id))
        .filter_map(|question| match &question.outcome {
            Outcome::Answered(answer) if first(&format!("answer q{}", question.id)) => {
                Some(format!("- q{} {}: {answer}", question.id, question.text))
            }
            _ => None,
        })
        .collect();
    Ok((!lines.is_empty()).then(|| format!("The user answered in Discord:\n{}", lines.join("\n"))))
}

fn told(id: u32, answer: &str, before: Option<&str>) -> String {
    let change = before
        .map(|option| format!(" Work went on with \"{option}\". Change it to match this answer."));
    format!("q{id} answered in Discord: {answer}.{}", change.unwrap_or_default())
}

/// Whether a text looks personal, or says much the same as a confidential fact.
fn private(text: &str) -> Result<bool, String> {
    if sensitive(text).is_some() {
        return Ok(true);
    }
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let facts = knowledge::open(&here)?.all()?;
    let secret: Vec<&str> =
        facts.iter().filter(|fact| fact.confidential).map(|fact| fact.text.as_str()).collect();
    Ok(!matching(text, &secret, 3, 1).is_empty())
}

/// Sends a request with curl. The keys go through its input, since every user of the computer
/// can see the arguments of a program.
fn http(request: &Request) -> Result<(u16, String), String> {
    let quoted = |text: &str| {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    };
    let mut config = format!("url = {}\nrequest = {}\n", quoted(&request.url), request.method);
    if let Some(proof) = &request.authorization {
        config.push_str(&format!("header = {}\n", quoted(&format!("Authorization: {proof}"))));
    }
    if let Some(body) = &request.body {
        config.push_str("header = \"Content-Type: application/json\"\n");
        config.push_str(&format!("data-raw = {}\n", quoted(body)));
    } else if request.method == "PUT" {
        config.push_str("header = \"Content-Length: 0\"\n");
    }
    let mut curl = Command::new("curl")
        .args(["-sS", "--proto", "=https", "--max-time", "20", "-w", "\n%{http_code}", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    let mut input = curl.stdin.take().ok_or("curl takes no input")?;
    input.write_all(config.as_bytes()).map_err(|e| format!("curl: {e}"))?;
    drop(input);
    let output = curl.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if !output.status.success() {
        return Err(format!("curl: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let (body, status) = text.rsplit_once('\n').ok_or("curl named no status")?;
    Ok((status.trim().parse().map_err(|_| "curl named no status")?, body.to_owned()))
}
