use std::cell::RefCell;

use hive_discord::{Account, Bot, Posted, Request, Waiting};
use serde_json::json;

const HOOK: &str = "https://discord.com/api/webhooks/1/abc-DEF_9";

/// A Discord that answers every request with what `reply` says, and remembers the requests.
struct Server<'a> {
    seen: RefCell<Vec<Request>>,
    reply: &'a dyn Fn(&Request) -> (u16, String),
}

impl Server<'_> {
    fn http(&self) -> impl Fn(&Request) -> Result<(u16, String), String> + '_ {
        |request| {
            let reply = (self.reply)(request);
            self.seen.borrow_mut().push(Request {
                method: request.method,
                url: request.url.clone(),
                authorization: request.authorization.clone(),
                body: request.body.clone(),
            });
            Ok(reply)
        }
    }
}

fn with_bot() -> Account {
    let mut account = Account::new(HOOK).unwrap();
    account.bot = Some(Bot { token: "t0k".into(), user: "me".into() });
    account
}

fn posted() -> Posted {
    Posted { channel: "7".into(), message: "8".into(), options: vec!["A".into(), "B".into()] }
}

#[test]
fn only_the_address_of_a_webhook_is_taken() {
    assert!(Account::new(&format!("  {HOOK}\n")).is_ok());
    for wrong in ["https://evil.example/api/webhooks/1/a", "https://discord.com/api/webhooks/1", ""]
    {
        assert!(Account::new(wrong).is_err(), "{wrong}");
    }
    assert!(Account::new(&format!("{HOOK}\" -o x")).is_err());
}

#[test]
fn a_question_comes_with_one_emoji_for_each_option() {
    let reply = |_: &Request| (200, json!({"id": "8", "channel_id": "7"}).to_string());
    let server = Server { seen: RefCell::default(), reply: &reply };
    let options = ["A".to_owned(), "B".to_owned()];
    let sent = with_bot()
        .question(&server.http(), "Which one? @everyone", &options, "Click", "In the app")
        .unwrap();
    assert_eq!(sent, posted());
    let seen = server.seen.borrow();
    assert_eq!(seen.len(), 3);
    let body = seen[0].body.as_ref().unwrap();
    assert!(body.contains("2️⃣ B\\nClick") && body.contains(r#""allowed_mentions":{"parse":[]}"#));
    assert_eq!(seen[0].authorization, None, "the token goes only to the bot's own addresses");
    assert!(
        seen[1].url.starts_with("https://discord.com/api/v10/channels/7/messages/8/reactions/")
    );
    assert_eq!(seen[1].authorization.as_deref(), Some("Bot t0k"));
    drop(seen);

    // Nobody could read or choose these, so they are only listed.
    let many: Vec<String> = (0..10).map(|n| format!("Option {n}")).collect();
    let long = ["x".repeat(1200), "y".to_owned()];
    let alone = Account::new(HOOK).unwrap();
    for (account, options) in [(alone, &options[..]), (with_bot(), &many), (with_bot(), &long)] {
        server.seen.borrow_mut().clear();
        let sent =
            account.question(&server.http(), &"?".repeat(3000), options, "Click", "In the app");
        assert!(sent.unwrap().options.is_empty());
        let seen = server.seen.borrow();
        let body: serde_json::Value = serde_json::from_str(seen[0].body.as_ref().unwrap()).unwrap();
        let text = body["content"].as_str().unwrap();
        assert!(seen.len() == 1 && text.contains("- ") && !text.contains("1️⃣"));
        assert!(text.chars().count() <= 2000, "{}", text.chars().count());
    }
    // A long question is cut, and its options are not.
    server.seen.borrow_mut().clear();
    with_bot().question(&server.http(), &"?".repeat(3000), &options, "Click", "x").unwrap();
    assert!(server.seen.borrow()[0].body.as_ref().unwrap().contains("…\\n1️⃣ A\\n2️⃣ B"));
}

#[test]
fn only_the_users_own_click_is_an_answer() {
    let ask = |count: u64, people: serde_json::Value| {
        let reply = move |request: &Request| {
            let message = json!({"reactions": [
                {"emoji": {"name": "1\u{20e3}"}, "count": 1}, {"emoji": {"name": "2\u{20e3}"}, "count": count},
            ]});
            let text = if request.url.contains("reactions/") { &people } else { &message };
            (200, text.to_string())
        };
        let server = Server { seen: RefCell::default(), reply: &reply };
        let answer = with_bot().answer(&server.http(), &posted()).unwrap();
        (answer, server.seen.borrow().len())
    };
    assert_eq!(ask(1, json!([])), (None, 1), "one request while nobody clicked");
    assert_eq!(ask(2, json!([{"id": "stranger"}])).0, None);
    assert_eq!(ask(2, json!([{"id": "me", "bot": true}])).0, None);
    assert_eq!(ask(2, json!([{"id": "me"}])).0.as_deref(), Some("B"));
}

#[test]
fn the_bot_belongs_to_whoever_clicks_first() {
    let looks = RefCell::new(0);
    let reply = |request: &Request| {
        let people = request.method == "GET" && request.url.contains("reactions/");
        if people {
            *looks.borrow_mut() += 1;
        }
        let found = people && *looks.borrow() > 2;
        let users = if found { json!([{"id": "b", "bot": true}, {"id": "me"}]) } else { json!([]) };
        (200, if people { users } else { json!({"id": "8", "channel_id": "7"}) }.to_string())
    };
    let server = Server { seen: RefCell::default(), reply: &reply };
    let mut account = Account::new(HOOK).unwrap();
    account.connect_bot(&server.http(), "t0k", "Click", &mut || true).unwrap();
    assert_eq!(account.bot.as_ref().unwrap().user, "me");

    *looks.borrow_mut() = 0;
    let mut account = Account::new(HOOK).unwrap();
    assert!(account.connect_bot(&server.http(), "t0k", "Click", &mut || false).is_err());
    assert!(
        account.bot.is_none()
            && account.connect_bot(&server.http(), "", "x", &mut || true).is_err()
    );
}

#[test]
fn what_discord_refuses_is_said_in_words_and_without_keys() {
    for (status, word) in [(401, "token"), (403, "may not"), (404, "webhook"), (500, "500")] {
        let reply = move |_: &Request| (status, "{}".to_owned());
        let server = Server { seen: RefCell::default(), reply: &reply };
        let error = with_bot().send(&server.http(), "x").unwrap_err();
        assert!(error.contains(word) && !error.contains("t0k") && !error.contains("abc-DEF"));
    }
}

#[test]
fn the_keys_stay_in_one_file() {
    let hive = tempfile::tempdir().unwrap();
    assert!(Account::read(hive.path()).unwrap().is_none());
    with_bot().write(hive.path()).unwrap();
    assert_eq!(Account::read(hive.path()).unwrap().unwrap().bot.unwrap().user, "me");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = hive.path().join("local/discord.json");
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o077, 0);
    }
    Account::forget(hive.path()).unwrap();
    assert!(Account::read(hive.path()).unwrap().is_none());
}

#[test]
fn two_sessions_add_to_the_same_list() {
    let folder = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for id in 0..8 {
            let folder = folder.path();
            scope.spawn(move || {
                Waiting::change(folder, |waiting| {
                    waiting.posted.insert(id, posted());
                })
                .unwrap();
            });
        }
    });
    assert_eq!(Waiting::read(folder.path()).unwrap().posted.len(), 8);
}
