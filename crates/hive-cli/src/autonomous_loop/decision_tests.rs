//! OV170-005 decision requests against a fake Discord. No test reaches the network.

use super::decision::{answer_with, ask_with, resume_at, wait_with};
use super::execute;
use crate::discord::bot::{BotError, DiscordBot};
use crate::run::PinnedTarget;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

const USER: &str = "111111111111111111";
const OTHER: &str = "222222222222222222";
const BOT: &str = "999999999999999999";
const CHANNEL: &str = "333333333333333333";
const APPROVE: &str = "\u{2705}";
const REJECT: &str = "\u{274c}";

#[derive(Default)]
struct Message {
    channel: String,
    content: String,
    reactions: BTreeMap<String, Vec<String>>,
}

#[derive(Default)]
struct Discord {
    next_id: u64,
    messages: BTreeMap<String, Message>,
    /// Plain channel messages people typed. The bot has no call that reads them.
    channel_text: Vec<(String, String)>,
    calls: Vec<String>,
    down: bool,
    /// The bot's own user id, as a real token would encode it; empty means `BOT`.
    bot_id: String,
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Discord>>);

impl Fake {
    fn react(&self, message: &str, emoji: &str, user: &str) {
        self.0
            .borrow_mut()
            .messages
            .get_mut(message)
            .unwrap()
            .reactions
            .entry(emoji.to_owned())
            .or_default()
            .push(user.to_owned());
    }

    fn calls(&self) -> Vec<String> {
        self.0.borrow().calls.clone()
    }

    fn content(&self, message: &str) -> String {
        self.0.borrow().messages[message].content.clone()
    }
}

impl DiscordBot for Fake {
    fn bot_user_id(&self) -> Option<String> {
        let id = self.0.borrow().bot_id.clone();
        Some(if id.is_empty() { BOT.to_owned() } else { id })
    }

    fn create_message(&mut self, channel_id: &str, content: &str) -> Result<String, BotError> {
        let mut discord = self.0.borrow_mut();
        if discord.down {
            return Err(BotError::Unavailable);
        }
        discord.next_id += 1;
        let id = format!("{}", 500_000_000_000_000_000_u64 + discord.next_id);
        discord.calls.push(format!("create:{channel_id}"));
        discord.messages.insert(
            id.clone(),
            Message {
                channel: channel_id.to_owned(),
                content: content.to_owned(),
                reactions: BTreeMap::new(),
            },
        );
        Ok(id)
    }

    fn add_reaction(
        &mut self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), BotError> {
        let mut discord = self.0.borrow_mut();
        discord.calls.push(format!("react:{message_id}:{emoji}"));
        let message = discord
            .messages
            .get_mut(message_id)
            .filter(|message| message.channel == channel_id)
            .ok_or(BotError::Rejected(404))?;
        message
            .reactions
            .entry(emoji.to_owned())
            .or_default()
            .push(BOT.to_owned());
        Ok(())
    }

    fn reaction_users(
        &mut self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<Vec<String>, BotError> {
        let mut discord = self.0.borrow_mut();
        if discord.down {
            return Err(BotError::Unavailable);
        }
        discord.calls.push(format!("users:{message_id}"));
        let message = discord
            .messages
            .get(message_id)
            .filter(|message| message.channel == channel_id)
            .ok_or(BotError::Rejected(404))?;
        Ok(message.reactions.get(emoji).cloned().unwrap_or_default())
    }

    fn edit_message(
        &mut self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<(), BotError> {
        let mut discord = self.0.borrow_mut();
        if discord.down {
            return Err(BotError::Unavailable);
        }
        discord.calls.push(format!("edit:{message_id}"));
        let message = discord
            .messages
            .get_mut(message_id)
            .filter(|message| message.channel == channel_id)
            .ok_or(BotError::Rejected(404))?;
        message.content = content.to_owned();
        Ok(())
    }
}

struct Project {
    root: tempfile::TempDir,
    target: PathBuf,
    user: PathBuf,
}

fn project(on_timeout: &str, roster: Option<&str>) -> Project {
    project_with(on_timeout, roster, Some(CHANNEL))
}

fn project_with(on_timeout: &str, roster: Option<&str>, channel: Option<&str>) -> Project {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let target = base.join("project");
    let user = base.join("user");
    std::fs::create_dir_all(target.join(".hive")).unwrap();
    std::fs::create_dir_all(user.join(".hive")).unwrap();
    if let Some(roster) = roster {
        std::fs::write(user.join(".hive/roster.toml"), roster).unwrap();
    }
    std::fs::write(base.join("goal.md"), "# Site\n\n- builds\n").unwrap();
    let scorecard = json!({
        "scorecard": {"items": [
            {"id":"build","kind":"build","weight":0.7,"pass_threshold":1.0},
            {"id":"review","kind":"critique","weight":0.3,"pass_threshold":0.8}]},
        "budget": {"max_iterations":3,"max_wall_seconds":3600,"usage_floor_percent":10,
            "plateau_iterations":2,"repeated_failure_limit":2},
        "decision_points": [
            {"id":"publish","question":"Publish the site?","irreversible":true},
            {"id":"palette","question":"Which palette?","irreversible":false,
             "options":["warm","cool","mono"]},
            {"id":"layout","question":"Which layout?","irreversible":false,
             "options":["grid","list","cards","table"]}],
        "decision_channel": {
            "channel_id": CHANNEL, "allowed_user_ids": [USER],
            "timeout_seconds": 600, "on_timeout": on_timeout},
    });
    let mut scorecard = scorecard;
    match channel {
        Some(channel) => scorecard["decision_channel"]["channel_id"] = json!(channel),
        None => {
            scorecard["decision_channel"]
                .as_object_mut()
                .unwrap()
                .remove("channel_id");
        }
    }
    std::fs::write(base.join("scorecard.json"), scorecard.to_string()).unwrap();
    Project { root, target, user }
}

impl Project {
    fn base(&self) -> PathBuf {
        self.root.path().canonicalize().unwrap()
    }

    fn run(&self, values: &[&str]) -> Result<Value, String> {
        let mut all: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
        for extra in [
            "--target",
            self.target.to_str().unwrap(),
            "--user-root",
            self.user.to_str().unwrap(),
        ] {
            all.push(extra.to_owned());
        }
        execute(&all)
    }

    fn start(&self, loop_id: &str) -> Value {
        let base = self.base();
        self.run(&[
            "start",
            "--goal",
            base.join("goal.md").to_str().unwrap(),
            "--scorecard",
            base.join("scorecard.json").to_str().unwrap(),
            "--loop",
            loop_id,
        ])
        .unwrap()
    }

    fn pinned(&self) -> PinnedTarget {
        PinnedTarget::open(&self.target).unwrap()
    }

    fn options<'a>(&'a self, loop_id: &'a str, decision: &'a str) -> Vec<(&'a str, &'a str)> {
        vec![
            ("--loop", loop_id),
            ("--decision", decision),
            ("--target", self.target.to_str().unwrap()),
            ("--user-root", self.user.to_str().unwrap()),
        ]
    }

    fn ask(&self, fake: &Fake, loop_id: &str, decision: &str, now: u64) -> Result<Value, String> {
        let fake = fake.clone();
        ask_with(
            &self.pinned(),
            &self.options(loop_id, decision),
            now,
            |_| Ok(fake),
        )
    }

    fn answer(&self, fake: &Fake, loop_id: &str, decision: &str, now: u64) -> Value {
        let fake = fake.clone();
        answer_with(
            &self.pinned(),
            &self.options(loop_id, decision),
            now,
            |_| Ok(fake),
        )
        .unwrap()
    }

    fn file(&self, relative: &str) -> Option<String> {
        std::fs::read_to_string(self.target.join(relative)).ok()
    }
}

fn message_id(asked: &Value) -> String {
    asked["data"]["decision"]["message_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn answer_path_takes_the_first_allowed_reaction_and_ignores_later_ones() {
    let project = project("independent-work", None);
    project.start("site");
    let fake = Fake::default();
    let asked = project.ask(&fake, "site", "publish", 1000).unwrap();
    assert_eq!(asked["code"], "hive.loop-decision-asked");
    assert_eq!(asked["data"]["discord_calls"], 3);
    let message = message_id(&asked);
    let record = project
        .file(".hive/loops/site/decisions/publish.json")
        .unwrap();
    let record: Value = serde_json::from_str(&record).unwrap();
    // The record binds this message to exactly this loop and decision.
    assert_eq!(record["message_id"], message);
    assert_eq!(record["loop_id"], "site");
    assert_eq!(record["decision_id"], "publish");
    assert_eq!(record["reactions_added"], 2);
    assert!(fake
        .content(&message)
        .contains("👆 Tap one reaction below to answer"));
    crate::usage_notice::no_measurement_failure(&fake.content(&message));

    // Asking again posts nothing.
    let again = project.ask(&fake, "site", "publish", 1001).unwrap();
    assert_eq!(again["code"], "hive.loop-decision-already-asked");
    assert_eq!(again["data"]["discord_calls"], 0);

    // Only the bot's own reactions so far: nothing answers.
    let waiting = project.answer(&fake, "site", "publish", 1100);
    assert_eq!(waiting["code"], "hive.loop-decision-waiting");

    fake.react(&message, APPROVE, USER);
    let answered = project.answer(&fake, "site", "publish", 1200);
    assert_eq!(answered["code"], "hive.loop-decision-answered");
    assert_eq!(answered["data"]["decision"]["state"]["label"], "approve");
    assert_eq!(answered["data"]["decision"]["state"]["user_id"], USER);
    assert_eq!(answered["data"]["decision"]["message_edited"], true);
    assert!(fake.content(&message).contains("Answered"));

    // A second reaction after the answer changes nothing and calls Discord zero times.
    fake.react(&message, REJECT, USER);
    let before = fake.calls().len();
    let later = project.answer(&fake, "site", "publish", 1300);
    assert_eq!(later["code"], "hive.loop-decision-final");
    assert_eq!(later["data"]["discord_calls"], 0);
    assert_eq!(later["data"]["decision"]["state"]["label"], "approve");
    assert_eq!(fake.calls().len(), before);
    let status = project.run(&["status", "--loop", "site"]).unwrap();
    assert_eq!(status["data"]["decisions"][0]["state"]["label"], "approve");
}

fn attached(fake: &Fake, message: &str) -> Vec<String> {
    let prefix = format!("react:{message}:");
    fake.calls()
        .iter()
        .filter_map(|call| call.strip_prefix(&prefix).map(str::to_owned))
        .collect()
}

#[test]
fn the_bot_pre_attaches_every_option_in_order_and_its_own_reactions_never_answer() {
    let project = project("independent-work", None);
    project.start("site");
    let fake = Fake::default();
    let yes_no = message_id(&project.ask(&fake, "site", "publish", 1000).unwrap());
    assert_eq!(attached(&fake, &yes_no), [APPROVE, REJECT]);
    let four = project.ask(&fake, "site", "layout", 1000).unwrap();
    assert_eq!(four["data"]["decision"]["reactions_added"], 4);
    let four = message_id(&four);
    assert_eq!(
        attached(&fake, &four),
        [
            "1\u{fe0f}\u{20e3}",
            "2\u{fe0f}\u{20e3}",
            "3\u{fe0f}\u{20e3}",
            "4\u{fe0f}\u{20e3}"
        ]
    );
    // The message text says which number means which option.
    let text = fake.content(&four);
    for line in [
        "1\u{fe0f}\u{20e3} grid",
        "2\u{fe0f}\u{20e3} list",
        "3\u{fe0f}\u{20e3} cards",
        "4\u{fe0f}\u{20e3} table",
    ] {
        assert!(text.contains(line), "{text}");
    }
    // Every option shows a count of 1: only the bot. Nothing answers.
    assert_eq!(
        project.answer(&fake, "site", "layout", 1100)["code"],
        "hive.loop-decision-waiting"
    );
    // Even an id on the allowed list is dropped when it is the bot's own.
    fake.0.borrow_mut().bot_id = USER.to_owned();
    fake.react(&four, "2\u{fe0f}\u{20e3}", USER);
    assert_eq!(
        project.answer(&fake, "site", "layout", 1200)["code"],
        "hive.loop-decision-waiting"
    );
    fake.0.borrow_mut().bot_id = BOT.to_owned();
    // An unrelated emoji from the allowed user is ignored; a pre-attached one answers.
    fake.react(&yes_no, "\u{1f44d}", USER);
    assert_eq!(
        project.answer(&fake, "site", "publish", 1300)["code"],
        "hive.loop-decision-waiting"
    );
    fake.react(&yes_no, REJECT, USER);
    let answered = project.answer(&fake, "site", "publish", 1400);
    assert_eq!(answered["data"]["decision"]["state"]["label"], "reject");
}

#[test]
fn timeout_without_a_valid_reaction_takes_the_no_reply_path() {
    // Independent work: the loop keeps running and the message says so.
    let project_one = project("independent-work", None);
    project_one.start("site");
    let fake = Fake::default();
    let message = message_id(&project_one.ask(&fake, "site", "palette", 1000).unwrap());
    fake.react(&message, "3\u{fe0f}\u{20e3}", OTHER);
    let early = project_one.answer(&fake, "site", "palette", 1599);
    assert_eq!(early["code"], "hive.loop-decision-waiting");
    assert_eq!(early["data"]["seconds_left"], 1);
    let late = project_one.answer(&fake, "site", "palette", 1600);
    assert_eq!(late["code"], "hive.loop-decision-timed-out");
    assert_eq!(
        late["data"]["decision"]["state"]["action"],
        "independent-work"
    );
    assert_eq!(late["data"]["loop"]["status"]["status"], "running");
    assert!(fake.content(&message).contains("No answer in time"));

    // Pause: the loop stops for the decision, and nothing more goes to Discord.
    let project_two = project("pause", None);
    project_two.start("site");
    let fake = Fake::default();
    project_two.ask(&fake, "site", "publish", 1000).unwrap();
    let paused = project_two.answer(&fake, "site", "publish", 2000);
    assert_eq!(paused["code"], "hive.loop-decision-timed-out");
    assert_eq!(
        paused["data"]["loop"]["status"]["reason"],
        "decision-unanswered"
    );
    let report = project_two.file(".hive/loops/site/report.md").unwrap();
    assert!(report.contains("publish"), "{report}");
    let before = fake.calls().len();
    let refused = project_two.ask(&fake, "site", "palette", 2001).unwrap_err();
    assert!(refused.contains("already stopped"), "{refused}");
    assert_eq!(fake.calls().len(), before);
}

#[test]
fn two_loops_asking_at_once_each_read_only_their_own_message() {
    let project = project("independent-work", None);
    project.start("alpha");
    project.start("beta");
    let fake = Fake::default();
    let alpha = message_id(&project.ask(&fake, "alpha", "publish", 1000).unwrap());
    let beta = message_id(&project.ask(&fake, "beta", "publish", 1000).unwrap());
    assert_ne!(alpha, beta);

    fake.react(&alpha, APPROVE, USER);
    // Beta's request is still open although the same user answered alpha's.
    let beta_waiting = project.answer(&fake, "beta", "publish", 1100);
    assert_eq!(beta_waiting["code"], "hive.loop-decision-waiting");
    for call in fake
        .calls()
        .iter()
        .filter(|call| call.starts_with("users:"))
    {
        assert_eq!(call, &format!("users:{beta}"));
    }
    fake.react(&beta, REJECT, USER);
    let alpha_answer = project.answer(&fake, "alpha", "publish", 1200);
    let beta_answer = project.answer(&fake, "beta", "publish", 1200);
    assert_eq!(
        alpha_answer["data"]["decision"]["state"]["label"],
        "approve"
    );
    assert_eq!(beta_answer["data"]["decision"]["state"]["label"], "reject");
    assert_eq!(alpha_answer["data"]["decision"]["loop_id"], "alpha");
    assert_eq!(beta_answer["data"]["decision"]["loop_id"], "beta");
}

#[test]
fn channel_messages_and_other_users_never_answer() {
    let project = project("independent-work", None);
    project.start("site");
    let fake = Fake::default();
    let message = message_id(&project.ask(&fake, "site", "palette", 1000).unwrap());
    fake.0.borrow_mut().channel_text.extend([
        (USER.to_owned(), "warm".to_owned()),
        (USER.to_owned(), "1".to_owned()),
    ]);
    fake.react(&message, "1\u{fe0f}\u{20e3}", OTHER);
    fake.react(&message, "👍", USER);
    let waiting = project.answer(&fake, "site", "palette", 1100);
    assert_eq!(waiting["code"], "hive.loop-decision-waiting");
    // Every read was a reaction list of this message; there is no channel read at all.
    assert!(fake
        .calls()
        .iter()
        .filter(|call| !call.starts_with("create:") && !call.starts_with("react:"))
        .all(|call| call == &format!("users:{message}")));
    // Two options from the allowed user before one poll: the first observed (option order) wins.
    fake.react(&message, "2\u{fe0f}\u{20e3}", USER);
    fake.react(&message, "1\u{fe0f}\u{20e3}", USER);
    let answered = project.answer(&fake, "site", "palette", 1200);
    assert_eq!(answered["code"], "hive.loop-decision-answered");
    assert_eq!(answered["data"]["decision"]["state"]["label"], "warm");
    assert!(fake.content(&message).contains("warm"));
}

#[test]
fn discord_outage_waits_before_the_deadline_and_times_out_after_it() {
    let project = project("independent-work", None);
    project.start("site");
    let fake = Fake::default();
    project.ask(&fake, "site", "publish", 1000).unwrap();
    fake.0.borrow_mut().down = true;
    let early = project.answer(&fake, "site", "publish", 1100);
    assert_eq!(early["code"], "hive.loop-decision-unreachable");
    assert_eq!(early["data"]["decision"]["state"]["state"], "waiting");
    let late = project.answer(&fake, "site", "publish", 1600);
    assert_eq!(late["code"], "hive.loop-decision-timed-out");
    assert_eq!(late["data"]["decision"]["message_edited"], false);
    // A settings mistake that lists the bot itself is refused before anything is posted.
    let mistaken = Fake::default();
    mistaken.0.borrow_mut().bot_id = USER.to_owned();
    let refused = project.ask(&mistaken, "site", "palette", 1700).unwrap_err();
    assert!(refused.contains("includes the bot itself"), "{refused}");
    assert_eq!(mistaken.calls().len(), 0);
    // The bot token is always read from the fixed HIVE_DISCORD_BOT_TOKEN, never a configured
    // name; without a token nothing is sent and the value is never shown.
    let mut asked_for = Vec::new();
    let refused = ask_with(
        &project.pinned(),
        &project.options("site", "palette"),
        1700,
        |name| {
            asked_for.push(name.to_owned());
            Err::<Fake, _>(BotError::MissingToken)
        },
    )
    .unwrap_err();
    assert_eq!(asked_for, ["HIVE_DISCORD_BOT_TOKEN"]);
    assert!(
        refused.contains("HIVE_DISCORD_BOT_TOKEN is not set"),
        "{refused}"
    );
    assert!(project
        .file(".hive/loops/site/decisions/palette.json")
        .is_none());
}

fn record(project: &Project, name: &str, event: &Value) -> Result<Value, String> {
    let path = project.base().join(format!("{name}.json"));
    std::fs::write(&path, event.to_string()).unwrap();
    project.run(&[
        "record",
        "--loop",
        "site",
        "--event",
        path.to_str().unwrap(),
    ])
}

#[test]
fn a_denied_provider_gets_zero_loop_work() {
    let project = project(
        "independent-work",
        Some("[providers.codex]\nautonomous_loop = \"deny\"\n"),
    );
    let started = project.start("site");
    assert_eq!(
        started["data"]["continuation"]["autonomous_loop"]["codex"],
        "deny"
    );
    assert_eq!(
        started["data"]["continuation"]["autonomous_loop"]["claude"],
        "allow"
    );
    assert!(started["data"]["continuation"]["codex"]
        .as_str()
        .unwrap()
        .contains("denied"));
    let key = started["data"]["continuation"]["next_dedupe_key"]
        .as_str()
        .unwrap()
        .to_owned();
    let run_before = project.file(".hive/loops/site/run.json").unwrap();
    let refused = record(
        &project,
        "codex",
        &json!({"event":"continued","dedupe_key":key,"worker":"codex","now":0}),
    )
    .unwrap_err();
    assert!(refused.contains("denied autonomous-loop work"), "{refused}");
    assert_eq!(
        project.file(".hive/loops/site/run.json").unwrap(),
        run_before
    );

    let digest = format!("sha256:{}", "a".repeat(64));
    for (name, event) in [
        (
            "1",
            json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0}),
        ),
        ("2", json!({"event":"planned","plan_digest":digest})),
        (
            "3",
            json!({"event":"receipt","dedupe_key":key,"receipt_digest":digest,"changes_digest":digest}),
        ),
        ("4", json!({"event":"checked","scores":{"build":0.5}})),
    ] {
        record(&project, name, &event).unwrap();
    }
    let critique = record(
        &project,
        "5",
        &json!({"event":"critiqued","critic":"codex","score":0.5,"severe":0}),
    )
    .unwrap_err();
    assert!(
        critique.contains("denied autonomous-loop work"),
        "{critique}"
    );
    let run: Value =
        serde_json::from_str(&project.file(".hive/loops/site/run.json").unwrap()).unwrap();
    assert_eq!(run["iterations"].as_array().unwrap().len(), 1);
    assert_eq!(run["iterations"][0]["worker"], "claude");
    assert_eq!(run["iterations"][0]["phase"], "checked");
}

#[test]
fn no_continuation_after_the_schedule_expires() {
    let project = project("independent-work", None);
    let started = project.start("site");
    let key = started["data"]["continuation"]["next_dedupe_key"]
        .as_str()
        .unwrap()
        .to_owned();
    // Rewind the start by more than the wall budget: the schedule has expired.
    let path = project.target.join(".hive/loops/site/run.json");
    let mut run: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    run["started_at"] = json!(1);
    std::fs::write(&path, run.to_string()).unwrap();
    let refused = record(
        &project,
        "late",
        &json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0}),
    )
    .unwrap_err();
    assert!(refused.contains("time budget spent"), "{refused}");
    let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(after["iterations"].as_array().unwrap().len(), 0);
    let guidance = &started["data"]["continuation"]["schedule_limits"];
    assert!(guidance["claude"]
        .as_str()
        .unwrap()
        .contains("never extends"));
    assert!(guidance["codex"]
        .as_str()
        .unwrap()
        .contains("no schedule support"));
}

/// The user's saved Discord layout, as `hive setup` writes it (OV170-060).
fn save_discord(project: &Project, discord: &str) {
    let config = project.user.join(".hive/config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("user-setup.yml"),
        format!(
            "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n  enabled: false\nusage_monitor:\n  enabled: true\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n  project_overrides: {{}}\n  discord:\n    enabled: true\n{discord}    request_privacy: summary\n    message_fields:\n      - project\n"
        ),
    )
    .unwrap();
}

fn asked_channel(asked: &Value) -> &str {
    asked["data"]["decision"]["channel_id"].as_str().unwrap()
}

#[test]
fn a_loop_without_its_own_channel_uses_the_saved_decision_route() {
    const DEFAULT: &str = "100000000000000001";
    const DECISIONS: &str = "400000000000000004";
    // One channel for everything.
    let single = project_with("independent-work", None, None);
    single.start("site");
    save_discord(&single, &format!("    default_channel_id: '{DEFAULT}'\n"));
    let fake = Fake::default();
    let asked = single.ask(&fake, "site", "publish", 1000).unwrap();
    assert_eq!(asked_channel(&asked), DEFAULT);
    assert_eq!(fake.calls()[0], format!("create:{DEFAULT}"));

    // Decisions split out to their own channel; usage monitor notices stay in the default.
    let split = project_with("independent-work", None, None);
    split.start("site");
    save_discord(
        &split,
        &format!("    layout: split\n    default_channel_id: '{DEFAULT}'\n    category_channels:\n      decision: '{DECISIONS}'\n"),
    );
    let asked = split
        .ask(&Fake::default(), "site", "publish", 1000)
        .unwrap();
    assert_eq!(asked_channel(&asked), DECISIONS);
}

#[test]
fn a_loop_scorecard_channel_overrides_the_saved_route() {
    let project = project("independent-work", None);
    project.start("site");
    save_discord(&project, "    default_channel_id: '100000000000000001'\n");
    let fake = Fake::default();
    let asked = project.ask(&fake, "site", "publish", 1000).unwrap();
    assert_eq!(asked_channel(&asked), CHANNEL);
    assert_eq!(fake.calls()[0], format!("create:{CHANNEL}"));
}

#[test]
fn no_channel_anywhere_is_not_configured_without_any_discord_call() {
    let project = project_with("independent-work", None, None);
    project.start("site");
    let outcome = ask_with(
        &project.pinned(),
        &project.options("site", "publish"),
        1000,
        |_| -> Result<Fake, BotError> { panic!("Discord must not be reached") },
    )
    .unwrap();
    assert_eq!(outcome["code"], "hive.loop-decision-channel-not-configured");
    assert_eq!(outcome["data"]["outcome"], "channel-not-configured");
    assert_eq!(outcome["data"]["discord_calls"], 0);
    assert!(project
        .file(".hive/loops/site/decisions/publish.json")
        .is_none());
    // Discord switched off hides a saved channel too.
    save_discord(&project, "    default_channel_id: '100000000000000001'\n");
    let config = project.user.join(".hive/config/user-setup.yml");
    let off = std::fs::read_to_string(&config).unwrap().replace(
        "  discord:\n    enabled: true\n    default_channel_id: '100000000000000001'\n",
        "  discord:\n    enabled: false\n",
    );
    std::fs::write(&config, off).unwrap();
    let outcome = ask_with(
        &project.pinned(),
        &project.options("site", "publish"),
        1000,
        |_| -> Result<Fake, BotError> { panic!("Discord must not be reached") },
    )
    .unwrap();
    assert_eq!(outcome["code"], "hive.loop-decision-channel-not-configured");
}

/// The scorecard without its own `decision_channel.allowed_user_ids` (OV170-074).
fn without_own_users(project: &Project) {
    let path = project.base().join("scorecard.json");
    let mut scorecard: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    scorecard["decision_channel"]
        .as_object_mut()
        .unwrap()
        .remove("allowed_user_ids");
    std::fs::write(&path, scorecard.to_string()).unwrap();
}

#[test]
fn a_loop_without_its_own_users_uses_the_saved_answerers() {
    let project = project("independent-work", None);
    without_own_users(&project);
    project.start("site");
    save_discord(
        &project,
        &format!("    allowed_user_ids:\n      - '{OTHER}'\n"),
    );
    let fake = Fake::default();
    let asked = project.ask(&fake, "site", "publish", 1000).unwrap();
    assert_eq!(asked["code"], "hive.loop-decision-asked");
    assert_eq!(
        asked["data"]["decision"]["allowed_user_ids"],
        json!([OTHER])
    );
    // The saved person answers; the scorecard's absent list did not block it.
    fake.react(&message_id(&asked), APPROVE, OTHER);
    let answered = project.answer(&fake, "site", "publish", 1010);
    assert_eq!(answered["code"], "hive.loop-decision-answered");
}

#[test]
fn a_loop_scorecard_user_list_wins_over_the_saved_answerers() {
    let project = project("independent-work", None);
    project.start("site");
    save_discord(
        &project,
        &format!("    allowed_user_ids:\n      - '{OTHER}'\n"),
    );
    let asked = project
        .ask(&Fake::default(), "site", "publish", 1000)
        .unwrap();
    assert_eq!(asked["data"]["decision"]["allowed_user_ids"], json!([USER]));
}

#[test]
fn nobody_to_answer_anywhere_is_not_configured_without_any_discord_call() {
    let project = project("independent-work", None);
    without_own_users(&project);
    project.start("site");
    let outcome = ask_with(
        &project.pinned(),
        &project.options("site", "publish"),
        1000,
        |_| -> Result<Fake, BotError> { panic!("Discord must not be reached") },
    )
    .unwrap();
    assert_eq!(outcome["code"], "hive.loop-decision-users-not-configured");
    assert_eq!(outcome["status"], "not-configured");
    assert_eq!(outcome["data"]["discord_calls"], 0);
    assert!(outcome["next_action"]
        .as_str()
        .unwrap()
        .contains("hive discord register"));
    assert!(project
        .file(".hive/loops/site/decisions/publish.json")
        .is_none());
}

#[test]
fn a_scorecard_with_its_own_users_keeps_its_fingerprint() {
    use hive_core::loop_decision::{DecisionChannel, TimeoutAction};
    let channel = DecisionChannel {
        bot_token_env: None,
        channel_id: Some(CHANNEL.into()),
        allowed_user_ids: vec![USER.into()],
        timeout_seconds: Some(600),
        on_timeout: Some(TimeoutAction::IndependentWork),
    };
    // The same bytes as before the list became optional, so existing loop digests hold.
    assert_eq!(
        serde_json::to_string(&channel).unwrap(),
        format!(
            r#"{{"channel_id":"{CHANNEL}","allowed_user_ids":["{USER}"],"timeout_seconds":600,"on_timeout":"independent-work"}}"#
        )
    );
}

/// The scorecard's `decision_channel` without the named keys (OV170-075).
fn without_channel_keys(project: &Project, keys: &[&str]) {
    let path = project.base().join("scorecard.json");
    let mut scorecard: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for key in keys {
        scorecard["decision_channel"]
            .as_object_mut()
            .unwrap()
            .remove(*key);
    }
    std::fs::write(&path, scorecard.to_string()).unwrap();
}

fn set_channel_key(project: &Project, key: &str, value: &Value) {
    let path = project.base().join("scorecard.json");
    let mut scorecard: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    scorecard["decision_channel"][key] = value.clone();
    std::fs::write(&path, scorecard.to_string()).unwrap();
}

/// Ask `publish` at 1000 with the scorecard's own `on_timeout` (or none) and a saved mode.
fn asked_under(own: Option<&str>, saved: Option<&str>) -> Value {
    let project = project(own.unwrap_or("independent-work"), None);
    if own.is_none() {
        without_channel_keys(&project, &["on_timeout"]);
    }
    project.start("site");
    if let Some(mode) = saved {
        save_discord(&project, &format!("    no_reply_mode: {mode}\n"));
    }
    project
        .ask(&Fake::default(), "site", "publish", 1000)
        .unwrap()
}

#[test]
fn the_saved_mode_decides_what_happens_without_an_answer() {
    for (own, saved, action, mode) in [
        // Auto (or nothing saved): the loop's own choice, else independent work.
        (Some("pause"), None, "pause", "auto"),
        (Some("pause"), Some("auto"), "pause", "auto"),
        (
            Some("independent-work"),
            Some("auto"),
            "independent-work",
            "auto",
        ),
        (None, Some("auto"), "independent-work", "auto"),
        (None, None, "independent-work", "auto"),
        // Manual always pauses; independent always keeps working.
        (Some("independent-work"), Some("manual"), "pause", "manual"),
        (None, Some("manual"), "pause", "manual"),
        (
            Some("pause"),
            Some("independent"),
            "independent-work",
            "independent",
        ),
    ] {
        let asked = asked_under(own, saved);
        let label = format!("{own:?} {saved:?}");
        assert_eq!(asked["data"]["decision"]["on_timeout"], action, "{label}");
        assert_eq!(asked["data"]["mode"], mode, "{label}");
        assert_eq!(asked["data"]["decision"]["no_reply_mode"], mode, "{label}");
        let holds = action == "pause";
        assert_eq!(asked["data"]["hold_work"], holds, "{label}");
        assert_eq!(
            asked["code"],
            if holds {
                "hive.loop-decision-asked-hold"
            } else {
                "hive.loop-decision-asked"
            },
            "{label}"
        );
        if holds {
            assert!(asked["data"]["next"]
                .as_str()
                .unwrap()
                .starts_with("hive loop wait --loop site --decision publish"));
        }
    }
}

/// Seconds between asking and the deadline with the scorecard's own time and a saved maximum.
fn waiting_time(own: Option<u64>, saved: Option<u64>) -> u64 {
    let project = project("independent-work", None);
    match own {
        Some(seconds) => set_channel_key(&project, "timeout_seconds", &json!(seconds)),
        None => without_channel_keys(&project, &["timeout_seconds"]),
    }
    project.start("site");
    if let Some(seconds) = saved {
        save_discord(&project, &format!("    decision_wait_seconds: {seconds}\n"));
    }
    let asked = project
        .ask(&Fake::default(), "site", "publish", 1000)
        .unwrap();
    asked["data"]["decision"]["deadline"].as_u64().unwrap() - 1000
}

#[test]
fn the_waiting_time_prefers_the_loop_value_and_the_saved_value_is_the_maximum() {
    assert_eq!(waiting_time(None, None), 1800);
    assert_eq!(waiting_time(None, Some(3600)), 3600);
    assert_eq!(waiting_time(Some(600), None), 600);
    assert_eq!(waiting_time(Some(600), Some(3600)), 600);
    assert_eq!(waiting_time(Some(7200), Some(3600)), 3600);
}

#[test]
fn an_existing_loop_with_explicit_values_keeps_its_digest() {
    let project = project("independent-work", None);
    set_channel_key(&project, "timeout_seconds", &json!(1800));
    project.start("site");
    let stored = project.file(".hive/loops/site/input.json").unwrap();
    // The stored record holds both values explicitly, exactly as before they became optional.
    assert!(stored.contains(r#""timeout_seconds": 1800"#), "{stored}");
    assert!(
        stored.contains(r#""on_timeout": "independent-work""#),
        "{stored}"
    );
    // Reading and writing it again gives the same bytes, so the digest stays the same.
    let input: hive_core::autonomous_loop::LoopInput = serde_json::from_str(&stored).unwrap();
    let rewritten = format!(
        "{}
",
        serde_json::to_string_pretty(&input).unwrap()
    );
    assert_eq!(rewritten, stored);
    let run: Value =
        serde_json::from_str(&project.file(".hive/loops/site/run.json").unwrap()).unwrap();
    assert_eq!(run["input_digest"], input.digest().unwrap().as_str());
    // The loop still loads and asks with its own values.
    let asked = project
        .ask(&Fake::default(), "site", "publish", 1000)
        .unwrap();
    assert_eq!(asked["data"]["decision"]["deadline"], 2800);
}

fn iteration_key(project: &Project) -> String {
    let status = project.run(&["status", "--loop", "site"]).unwrap();
    status["data"]["continuation"]["next_dedupe_key"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_manual_request_holds_work_events_until_the_answer_arrives() {
    let project = project("independent-work", None);
    project.start("site");
    save_discord(&project, "    no_reply_mode: manual\n");
    let fake = Fake::default();
    let asked = project.ask(&fake, "site", "publish", 1000).unwrap();
    assert_eq!(asked["code"], "hive.loop-decision-asked-hold");
    let key = iteration_key(&project);
    let run_before = project.file(".hive/loops/site/run.json").unwrap();
    let digest = format!("sha256:{}", "a".repeat(64));
    for (name, event) in [
        (
            "continued",
            json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0}),
        ),
        ("planned", json!({"event":"planned","plan_digest":digest})),
        (
            "critiqued",
            json!({"event":"critiqued","critic":"claude","score":0.5,"severe":0}),
        ),
    ] {
        let refused = record(&project, name, &event).unwrap();
        assert_eq!(refused["code"], "hive.loop-decision-holding", "{name}");
        assert_eq!(refused["status"], "blocked", "{name}");
        assert_eq!(refused["exit_code"], 3, "{name}");
        assert_eq!(refused["data"]["decision"]["decision_id"], "publish");
    }
    assert_eq!(
        project.file(".hive/loops/site/run.json").unwrap(),
        run_before
    );
    // Asking again still says to hold.
    let again = project.ask(&fake, "site", "publish", 1001).unwrap();
    assert_eq!(again["data"]["hold_work"], true);
    // The answer ends the hold; work records again.
    fake.react(&message_id(&asked), APPROVE, USER);
    let answered = project.answer(&fake, "site", "publish", 1100);
    assert_eq!(answered["code"], "hive.loop-decision-answered");
    assert_eq!(answered["data"]["mode"], "manual");
    assert_eq!(answered["data"]["hold_work"], false);
    let recorded = record(
        &project,
        "after",
        &json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0}),
    )
    .unwrap();
    assert_eq!(recorded["code"], "hive.loop-recorded");
}

#[test]
fn an_independent_request_never_holds_work() {
    let project = project("pause", None);
    project.start("site");
    save_discord(&project, "    no_reply_mode: independent\n");
    project
        .ask(&Fake::default(), "site", "publish", 1000)
        .unwrap();
    let key = iteration_key(&project);
    let recorded = record(
        &project,
        "continued",
        &json!({"event":"continued","dedupe_key":key,"worker":"claude","now":0}),
    )
    .unwrap();
    assert_eq!(recorded["code"], "hive.loop-recorded");
}

/// Run `hive loop wait` with a fake clock that the fake sleep moves forward.
fn wait(
    project: &Project,
    fake: &Fake,
    decision: &str,
    interval: &str,
    start: u64,
    mut on_sleep: impl FnMut(u32),
) -> (Result<Value, String>, Vec<u64>) {
    let clock = Cell::new(start);
    let mut sleeps = Vec::new();
    let mut options = project.options("site", decision);
    options.push(("--interval", interval));
    let outcome = wait_with(
        &project.pinned(),
        &options,
        || clock.get(),
        |seconds| {
            sleeps.push(seconds);
            clock.set(clock.get() + seconds);
            on_sleep(u32::try_from(sleeps.len()).unwrap());
        },
        |_| Ok(fake.clone()),
    );
    (outcome, sleeps)
}

#[test]
fn wait_polls_until_the_answer_without_a_model_or_a_real_sleep() {
    let project = project("pause", None);
    project.start("site");
    let fake = Fake::default();
    let message = message_id(&project.ask(&fake, "site", "publish", 1000).unwrap());
    let (outcome, sleeps) = wait(&project, &fake, "publish", "60", 1000, |count| {
        if count == 2 {
            fake.react(&message, APPROVE, USER);
        }
    });
    let outcome = outcome.unwrap();
    assert_eq!(outcome["code"], "hive.loop-decision-answered");
    assert_eq!(outcome["data"]["wait"]["polls"], 3);
    assert_eq!(outcome["data"]["wait"]["model_calls"], 0);
    assert_eq!(sleeps, [60, 60]);
    // Every Discord read was a reaction list of that one message.
    assert!(fake
        .calls()
        .iter()
        .filter(|call| call.starts_with("users:"))
        .all(|call| call == &format!("users:{message}")));
    // An out-of-range interval is refused before any poll.
    let (refused, sleeps) = wait(&project, &fake, "palette", "5", 1000, |_| {});
    assert!(refused.unwrap_err().contains("--interval"));
    assert_eq!(sleeps, Vec::<u64>::new());
}

#[test]
fn wait_ends_at_the_deadline_and_never_sleeps_past_it() {
    let project = project("pause", None);
    project.start("site");
    let fake = Fake::default();
    project.ask(&fake, "site", "publish", 1000).unwrap();
    // Deadline 1600: polls at 1000, 1250, 1500, then a short sleep to exactly 1600.
    let (outcome, sleeps) = wait(&project, &fake, "publish", "250", 1000, |_| {});
    let outcome = outcome.unwrap();
    assert_eq!(outcome["code"], "hive.loop-decision-timed-out");
    assert_eq!(sleeps, [250, 250, 100]);
    assert_eq!(
        outcome["data"]["loop"]["status"]["reason"],
        "decision-unanswered"
    );
    assert!(outcome["data"]["next"]
        .as_str()
        .unwrap()
        .starts_with("hive loop resume --loop site --decision publish"));
    // A stopped loop or a final record ends a later wait at once.
    let (again, sleeps) = wait(&project, &fake, "publish", "30", 1700, |_| {});
    assert_eq!(again.unwrap()["code"], "hive.loop-decision-final");
    assert_eq!(sleeps, Vec::<u64>::new());
}

#[test]
fn resume_needs_the_loop_paused_by_this_decision_and_one_of_its_options() {
    let project = project("pause", None);
    project.start("site");
    let fake = Fake::default();
    let message = message_id(&project.ask(&fake, "site", "publish", 1000).unwrap());
    project.ask(&fake, "site", "palette", 1000).unwrap();
    let resume = |decision: &str, choice: &str, now: u64| {
        let mut options = project.options("site", decision);
        options.push(("--choice", choice));
        resume_at(&project.pinned(), &options, now).unwrap()
    };
    // Still running: nothing to resume.
    let early = resume("publish", "approve", 1100);
    assert_eq!(early["code"], "hive.loop-decision-not-paused");
    assert_eq!(early["exit_code"], 3);
    // The deadline pauses the loop.
    let paused = project.answer(&fake, "site", "publish", 1600);
    assert_eq!(
        paused["data"]["loop"]["status"]["reason"],
        "decision-unanswered"
    );
    // Another decision cannot resume it; neither can an unknown choice.
    assert_eq!(
        resume("palette", "warm", 1700)["code"],
        "hive.loop-decision-not-paused"
    );
    let unknown = resume("publish", "maybe", 1700);
    assert_eq!(unknown["code"], "hive.loop-decision-invalid-choice");
    assert_eq!(unknown["data"]["options"][0]["label"], "approve");
    // The session answer, by emoji, resumes the loop.
    let resumed = resume("publish", REJECT, 1800);
    assert_eq!(resumed["code"], "hive.loop-decision-resumed");
    assert_eq!(resumed["data"]["loop"]["status"]["status"], "running");
    assert_eq!(
        resumed["data"]["decision"]["session_answer"]["label"],
        "reject"
    );
    assert_eq!(
        resumed["data"]["decision"]["session_answer"]["answered_at"],
        1800
    );
    assert_eq!(resumed["data"]["discord_calls"], 0);
    let stored = project
        .file(".hive/loops/site/decisions/publish.json")
        .unwrap();
    assert!(stored.contains("session_answer"), "{stored}");
    // Later reactions are ignored and resuming again changes nothing.
    fake.react(&message, APPROVE, USER);
    let later = project.answer(&fake, "site", "publish", 1900);
    assert_eq!(later["code"], "hive.loop-decision-final");
    assert_eq!(later["data"]["decision"]["state"]["state"], "timed-out");
    assert_eq!(
        resume("publish", "approve", 2000)["code"],
        "hive.loop-decision-not-paused"
    );
    // The command line takes the same choice option.
    let cli = project
        .run(&[
            "resume",
            "--loop",
            "site",
            "--decision",
            "publish",
            "--choice",
            "approve",
        ])
        .unwrap();
    assert_eq!(cli["code"], "hive.loop-decision-not-paused");
}
