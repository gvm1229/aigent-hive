//! Messages to the user's own Discord channel, and answers by emoji from there.
//!
//! A webhook is enough to send. Answers also need a bot of the user's own, because only a bot can
//! read reactions. Both keys lie in a file on this computer that no backup and no sync reads.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const API: &str = "https://discord.com/api/v10";
/// One for each option. Discord shows them as buttons under the message.
const EMOJI: [&str; 9] = ["1️⃣", "2️⃣", "3️⃣", "4️⃣", "5️⃣", "6️⃣", "7️⃣", "8️⃣", "9️⃣"];
const YES: &str = "✅";
/// Discord refuses longer messages.
const LONGEST: usize = 1900;

/// One request and how it is sent. Returns the status and the body.
pub type Http<'a> = &'a dyn Fn(&Request) -> Result<(u16, String), String>;

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    /// The value of the header that proves who asks.
    pub authorization: Option<String>,
    pub body: Option<String>,
}

/// The keys, and whose answers count.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Account {
    pub webhook: String,
    #[serde(default)]
    pub bot: Option<Bot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bot {
    pub token: String,
    /// The only user whose reactions are answers.
    pub user: String,
}

/// A message that waits for a reaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Posted {
    pub channel: String,
    pub message: String,
    /// What each emoji stands for, in their order.
    pub options: Vec<String>,
}

impl Account {
    /// Reads the keys under Hive's own folder. `None` when nothing is connected.
    pub fn read(hive: &Path) -> Result<Option<Self>, String> {
        let file = file(hive);
        match fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| at(&file, e)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(at(&file, error)),
        }
    }

    pub fn write(&self, hive: &Path) -> Result<(), String> {
        let file = file(hive);
        fs::create_dir_all(hive.join("local")).map_err(|e| at(&file, e))?;
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        let next = file.with_extension("next");
        write_private(&next, text.as_bytes())
            .and_then(|()| fs::rename(&next, &file))
            .map_err(|e| at(&file, e))
    }

    pub fn forget(hive: &Path) -> Result<(), String> {
        match fs::remove_file(file(hive)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    /// Takes the address of a webhook, which is a key as well.
    pub fn new(webhook: &str) -> Result<Self, String> {
        let webhook = webhook.trim();
        let known = ["https://discord.com/api/webhooks/", "https://discordapp.com/api/webhooks/"];
        let rest = known.iter().find_map(|start| webhook.strip_prefix(start));
        let plain = |c: char| c.is_ascii_alphanumeric() || "-_/".contains(c);
        if !rest.is_some_and(|rest| rest.contains('/') && rest.chars().all(plain)) {
            return Err("this is not the address of a Discord webhook".to_owned());
        }
        Ok(Self { webhook: webhook.to_owned(), bot: None })
    }

    /// Sends a text and nothing else.
    pub fn send(&self, http: Http, text: &str) -> Result<Posted, String> {
        let text: String = text.chars().take(LONGEST).collect();
        // Nobody is called by a name that happens to stand in the text.
        let body = json!({"content": text, "allowed_mentions": {"parse": []}});
        let reply = self.ask(http, "POST", &format!("{}?wait=true", self.webhook), Some(&body))?;
        let field = |name: &str| reply[name].as_str().map(str::to_owned);
        Ok(Posted {
            channel: field("channel_id").ok_or("Discord named no channel")?,
            message: field("id").ok_or("Discord named no message")?,
            options: Vec::new(),
        })
    }

    /// Sends a question with the reactions to click already there, and `clicks` below it. Where it
    /// cannot be answered in Discord, `elsewhere` stands there instead and no options come back.
    pub fn question(
        &self,
        http: Http,
        text: &str,
        options: &[String],
        clicks: &str,
        elsewhere: &str,
    ) -> Result<Posted, String> {
        let can = self.bot.is_some() && (1..=EMOJI.len()).contains(&options.len());
        let list = |can: bool| {
            let marks = EMOJI.iter().copied().filter(|_| can).chain(std::iter::repeat("-"));
            let lines = marks.zip(options).map(|(mark, option)| format!("\n{mark} {option}"));
            lines.collect::<String>() + "\n" + if can { clicks } else { elsewhere }
        };
        let long = |list: &str| list.chars().count() > LONGEST / 2;
        // Options that do not fit cannot be chosen by a number.
        let can = can && !long(&list(true));
        let list = list(can);
        let room = LONGEST.saturating_sub(list.chars().count().min(LONGEST / 2));
        let cut = text.chars().count() > room;
        let mut message: String = text.chars().take(room - usize::from(cut)).collect();
        message.push_str(if cut { "…" } else { "" });
        let mut posted = self.send(http, &(message + &list))?;
        let reacted = |posted: &Posted| {
            EMOJI.iter().take(options.len()).try_for_each(|emoji| self.react(http, posted, emoji))
        };
        if can {
            reacted(&posted)?;
            posted.options = options.to_vec();
        }
        Ok(posted)
    }

    /// Shows in Discord that an answer arrived.
    pub fn confirm(&self, http: Http, posted: &Posted) -> Result<(), String> {
        self.react(http, posted, YES)
    }

    /// Connects a bot: the user clicks on a message, and from then on only their clicks count.
    /// `wait` pauses between two looks and says whether to go on.
    pub fn connect_bot(
        &mut self,
        http: Http,
        token: &str,
        text: &str,
        wait: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        let token = token.trim();
        if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic() && c != '"') {
            return Err("this is not the token of a bot".to_owned());
        }
        let posted = self.send(http, text)?;
        let mut account = self.clone();
        account.bot = Some(Bot { token: token.to_owned(), user: String::new() });
        account.react(http, &posted, YES)?;
        loop {
            if let Some(user) = account.people(http, &posted, YES)?.into_iter().next() {
                self.bot = Some(Bot { token: token.to_owned(), user });
                return Ok(());
            }
            if !wait() {
                return Err("nobody clicked, so the bot is not connected".to_owned());
            }
        }
    }

    /// The option that the user chose, if they have.
    pub fn answer(&self, http: Http, posted: &Posted) -> Result<Option<String>, String> {
        let Some(bot) = &self.bot else { return Ok(None) };
        let message = self.ask(http, "GET", &place(posted), None)?;
        // The bot's own click counts as one, so a single look is enough while nobody answered.
        let clicked = |emoji: &str| {
            let all = message["reactions"].as_array().into_iter().flatten();
            let mut mine = all.filter(|one| same(one["emoji"]["name"].as_str(), emoji));
            mine.any(|one| one["count"].as_u64().unwrap_or(0) > 1)
        };
        for (emoji, option) in EMOJI.iter().zip(&posted.options) {
            if clicked(emoji) && self.clicked(http, posted, emoji, &bot.user)? {
                return Ok(Some(option.clone()));
            }
        }
        Ok(None)
    }

    fn react(&self, http: Http, posted: &Posted, emoji: &str) -> Result<(), String> {
        let url = format!("{}/reactions/{}/@me", place(posted), encoded(emoji));
        self.ask(http, "PUT", &url, None).map(|_| ())
    }

    /// Who clicked on an emoji, without bots.
    fn people(&self, http: Http, posted: &Posted, emoji: &str) -> Result<Vec<String>, String> {
        let url = format!("{}/reactions/{}?limit=100", place(posted), encoded(emoji));
        let users = self.ask(http, "GET", &url, None)?;
        let people = users.as_array().into_iter().flatten().filter(|user| user["bot"] != true);
        Ok(people.filter_map(|user| user["id"].as_str().map(str::to_owned)).collect())
    }

    /// Whether this user clicked on an emoji, however many others did.
    fn clicked(
        &self,
        http: Http,
        posted: &Posted,
        emoji: &str,
        user: &str,
    ) -> Result<bool, String> {
        // Discord lists users by their number, so the one after the number before is the one.
        let before = user.parse::<u64>().map_or(0, |number| number.saturating_sub(1));
        let url = format!("{}/reactions/{}?limit=1&after={before}", place(posted), encoded(emoji));
        let users = self.ask(http, "GET", &url, None)?;
        let mut users = users.as_array().into_iter().flatten();
        Ok(users.any(|one| one["id"] == user && one["bot"] != true))
    }

    fn ask(
        &self,
        http: Http,
        method: &'static str,
        url: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        // The webhook needs no other proof than its address.
        let bot = self.bot.as_ref().filter(|_| url.starts_with(API));
        let request = Request {
            method,
            url: url.to_owned(),
            authorization: bot.map(|bot| format!("Bot {}", bot.token)),
            body: body.map(Value::to_string),
        };
        let (status, text) = http(&request)?;
        match status {
            200..300 => Ok(serde_json::from_str(&text).unwrap_or(Value::Null)),
            401 => Err(REFUSED[0].to_owned()),
            403 => Err(REFUSED[1].to_owned()),
            404 => Err(GONE.to_owned()),
            429 => Err(BUSY.to_owned()),
            _ => Err(format!("Discord answered {status}")),
        }
    }
}

/// What a request fails with when Discord wants fewer of them.
pub const BUSY: &str = "Discord asks for a pause";
/// The message or the webhook was deleted.
pub const GONE: &str = "Discord does not know the webhook or the message any more";
/// What only the user can put right.
pub const REFUSED: [&str; 2] = [
    "Discord does not accept the token of the bot",
    "the bot may not read or react in that channel; add it to the channel",
];

/// The messages of one project that wait for a reaction, by question, and the answers that came.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Waiting {
    #[serde(default)]
    pub posted: BTreeMap<u32, Posted>,
    /// Questions that were answered in Discord, with the second. Sessions are told for a day.
    #[serde(default)]
    pub answered: BTreeMap<u32, u64>,
}

impl Waiting {
    pub fn read(folder: &Path) -> Result<Self, String> {
        let file = folder.join("discord.json");
        match fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| at(&file, e)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(at(&file, error)),
        }
    }

    /// Changes the list while nobody else does.
    pub fn change(folder: &Path, change: impl FnOnce(&mut Self)) -> Result<(), String> {
        fs::create_dir_all(folder).map_err(|e| at(folder, e))?;
        let lock = folder.join("discord.lock");
        let lock = File::create(&lock).map_err(|e| at(&lock, e))?;
        lock.lock().map_err(|e| e.to_string())?;
        let mut waiting = Self::read(folder)?;
        change(&mut waiting);
        waiting.write(folder)
    }

    fn write(&self, folder: &Path) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        let file = folder.join("discord.json");
        let next = folder.join(format!("discord.{}.next", std::process::id()));
        fs::write(&next, text).and_then(|()| fs::rename(&next, &file)).map_err(|e| at(&file, e))
    }
}

fn place(posted: &Posted) -> String {
    format!("{API}/channels/{}/messages/{}", posted.channel, posted.message)
}

/// Discord may leave out the sign that only asks for the coloured form.
fn same(one: Option<&str>, other: &str) -> bool {
    let plain = |emoji: &str| emoji.replace('\u{fe0f}', "");
    one.is_some_and(|one| plain(one) == plain(other))
}

fn encoded(emoji: &str) -> String {
    emoji.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

fn file(hive: &Path) -> PathBuf {
    hive.join("local").join("discord.json")
}

/// Other accounts on this computer may not read the keys.
fn write_private(path: &Path, text: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text)
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}
