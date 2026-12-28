//! OV170-282: the guide `docs/guides/multiple-computers.md` and its English twin, followed step
//! by step. Every command comes from the guide and every screen in the guide is one that Hive
//! really shows. The services are the made-up ones of `command_tests`.

use super::super::command::human;
use super::*;
use crate::user_setup::cloud_copy_in_a_terminal;
use std::collections::BTreeSet;

/// Commands of the guide that do not belong to `hive knowledge cloud` or `hive setup --join`.
/// Commands of other programs count when a screen of Hive gives them.
const ELSEWHERE: [&str; 2] = ["hive setup", "hive update"];

struct Walk {
    language: InterfaceLanguage,
    guide: String,
    screens: Vec<String>,
    ran: BTreeSet<String>,
}

impl Walk {
    fn new(language: InterfaceLanguage) -> Self {
        let name = match language {
            InterfaceLanguage::Ko => "multiple-computers.md",
            InterfaceLanguage::En => "multiple-computers.en.md",
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/guides")
            .join(name);
        Self {
            language,
            guide: fs::read_to_string(path).unwrap().replace("\r\n", "\n"),
            screens: Vec::new(),
            ran: BTreeSet::new(),
        }
    }

    fn say<'a>(&self, ko: &'a str, en: &'a str) -> &'a str {
        match self.language {
            InterfaceLanguage::Ko => ko,
            InterfaceLanguage::En => en,
        }
    }

    fn computer(&self) -> Computer {
        let mut computer = Computer::empty();
        computer.language = self.language;
        computer
    }

    /// Fenced blocks with this language word.
    fn blocks(&self, kind: &str) -> Vec<String> {
        let open = format!("```{kind}\n");
        let parts = self.guide.split(&open).skip(1);
        parts
            .map(|part| part.split("\n```").next().unwrap().to_owned())
            .collect()
    }

    fn keep(&mut self, screen: &str) {
        self.screens.push(steady(screen));
    }

    fn shown(&mut self, result: &KnowledgeResult) {
        let korean = self.language == InterfaceLanguage::Ko;
        let screen = human(&serde_json::to_value(result).unwrap(), korean).unwrap();
        self.keep(&screen);
    }

    /// Run a command the reader copies from the guide.
    fn copy(&mut self, computer: &mut Computer, command: &str, code: &str) -> KnowledgeResult {
        assert!(
            self.blocks("console").iter().any(|block| block == command),
            "the guide does not give `{command}`"
        );
        self.ran.insert(command.to_owned());
        let line = command
            .strip_prefix("hive knowledge cloud ")
            .or_else(|| command.strip_prefix("hive setup --"))
            .unwrap();
        let result = computer.run(line);
        assert_eq!(result.code, code, "{}", result.message);
        self.shown(&result);
        result
    }

    /// Run the command that the last screen offers below a choice.
    fn pick(
        &mut self,
        computer: &mut Computer,
        screen: &KnowledgeResult,
        number: usize,
        code: &str,
    ) -> KnowledgeResult {
        let result = computer.choose(screen, number - 1);
        assert_eq!(result.code, code, "{}", result.message);
        self.shown(&result);
        result
    }
}

/// Replace what differs between two runs or two test systems.
fn steady(screen: &str) -> String {
    let mut text = screen
        .replace("macOS ", "Windows ")
        .replace("Linux ", "Windows ");
    for (option, name) in [
        ("--computer ", "<computer>"),
        ("--confirm ", "<code>"),
        ("--apply ", "<code>"),
        ("--id ", "<code>"),
        ("region ", "<region>"),
        ("지역 ", "<region>"),
    ] {
        let mut parts = text.split(option);
        let mut next = parts.next().unwrap().to_owned();
        for part in parts {
            let end = part.find([' ', '\n', '`']).unwrap_or(part.len());
            next.push_str(option);
            next.push_str(name);
            next.push_str(&part[end..]);
        }
        text = next;
    }
    // The day a piece of knowledge was written is the day of the test.
    let lines = text.lines().map(|line| match line.strip_prefix("- 2") {
        Some(rest) if rest.get(9..).is_some_and(|rest| rest.starts_with(" · ")) => {
            format!("- {TODAY}{}", &rest[9..])
        }
        _ => line.trim_end().to_owned(),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// `…` on its own line stands for left-out lines.
fn is_shown(block: &str, screen: &str) -> bool {
    let mut rest = screen;
    block.split("\n…\n").all(|part| match rest.find(part) {
        Some(at) => {
            rest = &rest[at + part.len()..];
            true
        }
        None => false,
    })
}

const CONFIRM: &str = "hive.cloud-confirmation-needed";
const CONNECTED: &str = "hive.cloud-connected";

#[allow(clippy::too_many_lines)] // One reader walks through the whole guide in order.
fn follow(language: InterfaceLanguage) {
    let mut walk = Walk::new(language);
    let dark = walk.say("편집기는 어두운 화면 선호", "Prefers a dark editor");
    let bright = walk.say("편집기는 밝은 화면 선호", "Prefers a bright editor");
    let quiet = walk.say("알림 소리 끄기 선호", "Prefers silent notifications");

    // First connection.
    let mut one = walk.computer();
    one.remember("editor", dark);
    walk.copy(&mut one, "hive knowledge cloud status", "hive.cloud-status");
    one.world.signed_in = false;
    let connect = "hive knowledge cloud connect --provider neon";
    walk.copy(&mut one, connect, "hive.cloud-sign-in-needed");
    one.world.signed_in = true;
    let screen = walk.copy(&mut one, connect, CONFIRM);
    walk.pick(&mut one, &screen, 1, CONNECTED);
    walk.copy(&mut one, "hive knowledge cloud status", "hive.cloud-status");

    // A new second computer. Nothing but the account is shared.
    let add = "hive knowledge cloud add-computer";
    walk.copy(&mut one, add, "hive.cloud-computer-guide");
    let mut two = walk.computer().sign_in_like(&one);
    let join = "hive setup --join neon";
    let screen = walk.copy(&mut two, join, CONFIRM);
    walk.pick(&mut two, &screen, 1, CONNECTED);
    assert_eq!(two.claims(), one.claims());
    two.remember("sound", quiet);
    let sync = "hive knowledge cloud sync";
    walk.copy(&mut two, sync, "hive.cloud-synced");
    walk.copy(&mut one, sync, "hive.cloud-synced");
    assert_eq!(two.claims(), one.claims());
    assert_eq!(one.claims().len(), 2);

    // Settings of the first computer on the second one.
    let settings = "hive knowledge cloud settings";
    let setup = one.root.path().join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&setup).unwrap();
    assert!(text.contains("id: balanced"));
    fs::write(&setup, text.replace("id: balanced", "id: strict")).unwrap();
    walk.copy(&mut one, sync, "hive.cloud-synced");
    walk.copy(&mut two, sync, "hive.cloud-synced");
    let screen = walk.copy(&mut two, settings, "hive.cloud-settings-question");
    walk.pick(&mut two, &screen, 1, "hive.cloud-settings-applied");
    let undo = "hive knowledge cloud settings --undo yes";
    walk.copy(&mut two, undo, "hive.cloud-settings-undone");

    // The same subject, written differently on both.
    one.remember("editor", bright);
    let paper = walk.say(
        "편집기는 종이색 화면 선호",
        "Prefers a paper-colored editor",
    );
    two.remember("editor", paper);
    one.run("sync");
    two.run("sync");
    let conflicts = "hive knowledge cloud conflicts";
    let screen = walk.copy(&mut two, conflicts, "hive.cloud-conflict-question");
    walk.pick(&mut two, &screen, 1, "hive.cloud-conflict-settled");

    // An old computer with knowledge of its own, from the question after its update.
    let mut old = walk.computer().sign_in_like(&one);
    old.remember("editor", dark);
    old.remember("tabs", walk.say("탭은 네 칸 선호", "Prefers tabs of four"));
    let root = old.root.path().to_owned();
    let mut last = None;
    let korean = language == InterfaceLanguage::Ko;
    let shown = cloud_copy_in_a_terminal(&root, language, "3\n1\n", &mut |join, service| {
        assert!(join);
        let result = old.run(&format!("join {service}"));
        let screen = human(&serde_json::to_value(&result).unwrap(), korean).unwrap();
        last = Some(result);
        (true, screen)
    });
    walk.keep(&shown);
    let merge = walk.pick(&mut old, &last.unwrap(), 1, "hive.cloud-merge-question");
    let only = walk.pick(&mut old, &merge, 1, "hive.cloud-local-only-question");
    walk.pick(&mut old, &only, 1, "hive.cloud-synced");

    // One piece of knowledge stays only on this computer.
    let keep = "hive knowledge cloud keep-here --claim <id> --answer yes";
    assert!(walk.blocks("console").iter().any(|block| block == keep));
    let mut private = walk.computer();
    private.remember("editor", dark);
    let id = private.claims()[0].replace(".md", "");
    let kept = private.run(&format!("keep-here --claim {id} --answer yes"));
    assert_eq!(kept.code, "hive.cloud-keep-here", "{}", kept.message);
    walk.ran.insert(keep.to_owned());

    // A lost computer.
    let remove = "hive knowledge cloud remove-computer";
    let which = walk.copy(&mut one, remove, "hive.cloud-computer-question");
    let sure = walk.pick(
        &mut one,
        &which,
        1,
        "hive.cloud-removal-confirmation-needed",
    );
    walk.pick(&mut one, &sure, 1, "hive.cloud-computer-removed");
    assert_ne!(two.run("sync").exit_code, 0, "the lost computer is out");
    assert_eq!(old.run("sync").exit_code, 0, "the other one is not");

    // Nobody remembers the service, or nothing is there.
    let mut forgetful = walk.computer();
    let service = walk.copy(
        &mut forgetful,
        "hive setup --join",
        "hive.cloud-service-question",
    );
    walk.pick(&mut forgetful, &service, 4, "hive.cloud-account-question");
    walk.copy(&mut forgetful, join, "hive.cloud-copy-not-found");

    // Supabase: every computer has one key.
    let mut shared = walk.computer();
    shared.remember("editor", dark);
    shared.connect("supabase");
    let changed = "hive knowledge cloud connect --provider supabase --password-changed yes";
    walk.copy(&mut shared, changed, CONNECTED);
    let mut other = walk.computer().sign_in_like(&shared);
    let screen = walk.copy(&mut other, "hive setup --join supabase", CONFIRM);
    walk.pick(&mut other, &screen, 1, CONNECTED);
    let which = shared.run("remove-computer");
    let page = shared.choose(&which, 0);
    assert_eq!(page.code, "hive.cloud-key-replacement-needed");
    assert!(page.message.contains("`hive setup --join supabase`"));

    let disconnect = "hive knowledge cloud disconnect";
    walk.copy(&mut old, disconnect, "hive.cloud-disconnected");

    // Everything the guide shows was seen, and everything it gives was run.
    for block in walk.blocks("text") {
        assert!(
            walk.screens.iter().any(|screen| is_shown(&block, screen)),
            "Hive does not show this screen of the guide:\n{block}\n\nIt shows:\n\n{}",
            walk.screens.join("\n\n=====\n\n")
        );
    }
    for command in walk.blocks("console") {
        assert!(
            walk.ran.contains(&command)
                || ELSEWHERE.contains(&command.as_str())
                || walk
                    .screens
                    .iter()
                    .any(|screen| screen.contains(&format!("`{command}`"))),
            "nobody ran `{command}`"
        );
    }
    let prompt = walk.say(
        "다른 컴퓨터에서 Hive를 쓰고 있나요?",
        "Do you use Hive on another computer?",
    );
    let questions = include_str!("../../../../../harness/setup/questions.yml");
    assert!(questions.contains(prompt) && walk.guide.contains(prompt));
}

#[test]
fn the_korean_guide_connects_a_second_computer() {
    follow(InterfaceLanguage::Ko);
}

#[test]
fn the_english_guide_connects_a_second_computer() {
    follow(InterfaceLanguage::En);
}

/// Both screens name the guide and the steps, so the steps are there without the internet.
#[test]
fn the_ways_out_name_the_guide_and_its_steps() {
    for (language, page) in [
        (InterfaceLanguage::Ko, "/docs/guides/multiple-computers.md"),
        (
            InterfaceLanguage::En,
            "/docs/guides/multiple-computers.en.md",
        ),
    ] {
        for line in ["join unsure", "join neon"] {
            let mut computer = Computer::empty();
            computer.language = language;
            let screen = computer.run(line).message;
            assert!(screen.lines().any(|line| line.ends_with(page)), "{screen}");
            for step in [
                "\n1. ",
                "\n2. ",
                "\n3. ",
                "`hive knowledge cloud status`",
                "`hive setup --join neon`",
            ] {
                assert!(screen.contains(step), "{step} in {screen}");
            }
        }
    }
}
