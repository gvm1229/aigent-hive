//! `hive setup`: the user's choices, asked by this program and not by an agent. An agent could
//! forget to ask, or ask in plain text and stop.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use hive_checklist::{Answer, Checklist, Choice};
use hive_core::{Language, Settings, WorkStyle, say};
use hive_hosts::Host;
use serde_json::{Value, json};

use crate::{checklist, hive_home, home, system_language};

type Answers = BTreeMap<String, Answer>;

pub fn run(language: Option<Language>, terminal: bool) -> Result<(), String> {
    let hive = hive_home()?;
    let settings = Settings::read(&hive)?;
    let language = language.or(settings.language).unwrap_or_else(system_language);
    let hosts = hosts()?;
    let list = questions(&settings, language, &hosts);
    let answers =
        if terminal { type_them(&list, language)? } else { click_them(&list, &hive, language)? };
    // Something else may have changed the settings while the page was open.
    let mut settings = Settings::read(&hive)?;
    let problems = apply(&answers, &mut settings, &hive);
    settings.write(&hive)?;
    println!("{}", language.pick("Your settings are saved.", "설정을 저장했습니다."));
    if !problems.is_empty() {
        println!(
            "{}",
            language.pick(
                "Except for these, which stay as they were:",
                "다음은 바꾸지 않고 그대로 두었습니다:"
            )
        );
        problems.iter().for_each(|line| println!("- {}", say(language, line)));
    }
    let after = for_the_agent(&answers, &hosts);
    if !after.is_empty() {
        println!("\n{}", language.pick(
            "If you run this yourself, ask your agent to do the following, for example by pasting it:",
            "직접 실행하셨다면 아래 내용을 에이전트에게 붙여 넣어 부탁하세요:",
        ));
        println!("For the agent, because the user said yes to this:");
        after.iter().for_each(|line| println!("- {line}"));
    }
    Ok(())
}

fn hosts() -> Result<Vec<Host>, String> {
    let home = home()?;
    let here = |host: &Host| host.folder(&home, |name| std::env::var_os(name)).is_dir();
    Ok(hive_hosts::all().into_iter().filter(here).collect())
}

/// The questions as a checklist. What is not answered stays as it is.
fn questions(settings: &Settings, language: Language, hosts: &[Host]) -> Value {
    let say = |en: &str, ko: &str| language.pick(en, ko).to_owned();
    let now = |en: &str, ko: &str, value: &str| {
        format!("{} {}: {value}.", say(en, ko), say("Now", "지금"))
    };
    let option = |value: &str, en: &str, ko: &str| json!({"value": value, "title": say(en, ko)});
    let unset = say("not set", "정하지 않음");
    let style = settings.work_style.map_or(unset.as_str(), |style| match style {
        WorkStyle::HandOver => language.pick("hand over", "맡기기"),
        WorkStyle::Together => language.pick("together", "함께하기"),
        WorkStyle::Short => language.pick("short sessions", "짧은 세션"),
    });
    let place = settings.backup_place.clone();
    let place = place.or_else(|| Some(home().ok()?.join("hive-backups"))).unwrap_or_default();
    let place = place.display().to_string();
    let folders: Vec<String> =
        settings.knowledge_folders.iter().map(|folder| folder.display().to_string()).collect();
    let folders = if folders.is_empty() { say("none", "없음") } else { folders.join("; ") };
    let yes_no = |on: bool| if on { say("yes", "예") } else { say("no", "아니요") };
    let mut keeping = vec![json!({"id": "folders", "input": "text",
            "title": say("Should Hive also look into folders with notes of your own?", "직접 정리한 노트 폴더도 Hive가 찾아보게 할까요?"),
            "detail": now("Optional. Write the full path of a folder with Markdown files. Put ; between two folders. Hive only reads them, and you can change this at any time. Leave it empty to skip.", "선택 사항입니다. Markdown 파일이 있는 폴더의 전체 경로를 적으세요. 여러 개면 ;으로 나누세요. Hive는 읽기만 하고, 언제든 바꿀 수 있습니다. 건너뛰려면 비워 두세요.", &folders)})];
    for host in hosts {
        if let Some(memory) = &host.memory {
            let title = &host.title;
            keeping.push(json!({"id": format!("memory-{}", host.name), "suggest": "yes",
                "title": format!("{title}: {}", say("move its own memory into Hive and turn it off?", "앱 자체 기억을 Hive로 옮기고 끌까요?")),
                "detail": say("Your agent compares both, keeps the newer fact and asks you where it cannot tell. The old files stay where they are.", "에이전트가 둘을 비교해 더 새로운 쪽을 남기고, 판단할 수 없는 것만 여쭙니다. 원래 파일은 그대로 둡니다."),
                "why": format!("{} ({})", say("Two memories drift apart, and one of them is lost when you change apps", "기억이 두 곳에 있으면 서로 어긋나고, 앱을 바꾸면 한쪽을 잃습니다"), hive_core::say(language, &memory.off))}));
        }
    }
    let mut safety = vec![
        json!({"id": "ai-credit", "suggest": "yes",
        "title": say("Stop agents from crediting an AI in your commits?", "커밋에 AI 표시를 넣지 못하게 할까요?"),
        "detail": now("Yes: Hive refuses commands that add a line such as \"Co-Authored-By: NAME OF AN AI\", and looks at new commits again when the agent stops. It cannot see what is added in the cloud.", "예: \"Co-Authored-By: AI 이름\" 같은 줄을 넣는 명령을 막고, 에이전트가 멈출 때 새 커밋을 다시 확인합니다. 클라우드에서 붙는 것은 볼 수 없습니다.", &yes_no(!settings.ai_attribution))}),
        json!({"id": "backup-place", "input": "text",
            "title": say("Where should backups go?", "백업을 어디에 둘까요?"),
            "detail": now("Write the full path of a folder, such as one on another drive. Empty keeps the present place.", "다른 드라이브처럼 원하는 폴더의 전체 경로를 적으세요. 비워 두면 지금 위치를 유지합니다.", &place)}),
        json!({"id": "backup-limit", "input": "number", "max": 1_000_000,
            "title": say("How much space may backups take, in MB?", "백업에 몇 MB까지 쓸까요?"),
            "detail": now("The oldest go first. The newest always stays.", "넘으면 오래된 것부터 지웁니다. 최신 백업은 늘 남깁니다.", &settings.backup_limit_mb.to_string()),
            "suggest_value": "200"}),
        json!({"id": "backup-confidential", "suggest": "yes",
            "title": say("Put confidential facts, such as your address, into backups?", "주소 같은 기밀 지식도 백업에 넣을까요?"),
            "detail": now("Yes: they survive when this computer breaks, if the backups are on another drive. Whoever can open that place can read them. No: they cannot leak from there, and are lost with this computer.", "예: 백업이 다른 드라이브에 있으면 이 컴퓨터가 고장 나도 남습니다. 대신 그곳을 열 수 있는 사람은 읽을 수 있습니다. 아니요: 백업에서 새지 않지만, 이 컴퓨터와 함께 사라집니다.", &yes_no(settings.backup_confidential))}),
    ];
    keeping.push(json!({"id": "sync",
        "title": say("Use Hive on more than one computer?", "컴퓨터 여러 대에서 Hive를 함께 쓸까요?"),
        "detail": now("Yes: facts, instructions and settings sync through a private Git repository of your own, for example on GitHub. Your agent sets it up. No: everything stays on this computer.", "예: 지식과 지침, 설정을 내 비공개 Git 저장소(예: GitHub)로 맞춥니다. 준비는 에이전트가 합니다. 아니요: 모두 이 컴퓨터에만 둡니다.", &yes_no(crate::sync::connected().unwrap_or(false)))}));
    keeping.push(json!({"id": "sync-confidential", "suggest": "yes",
        "title": say("If you sync: also sync confidential facts, such as your address?", "함께 쓴다면 주소 같은 기밀 지식도 맞출까요?"),
        "detail": now("Yes: you have them on every computer. Whoever gets into that account can read them. No: they cannot leak from there, and your other computers do not get them.", "예: 모든 컴퓨터에서 쓸 수 있습니다. 대신 그 계정에 들어온 사람은 읽을 수 있습니다. 아니요: 거기서 새지 않지만, 다른 컴퓨터에서는 쓸 수 없습니다.", &yes_no(settings.sync_confidential))}));
    let discord = hive_discord::Account::read(&hive_home().unwrap_or_default());
    let discord = discord.is_ok_and(|account| account.is_some());
    safety.push(json!({"id": "discord",
        "title": say("Get questions and notices in Discord?", "질문과 알림을 Discord로도 받을까요?"),
        "detail": now("Yes: you can answer from your phone. What looks personal or confidential is not sent. You connect it yourself with `hive discord connect`, and Hive shows the keys to no agent.", "예: 휴대폰에서 답할 수 있습니다. 개인정보나 기밀로 보이는 내용은 보내지 않습니다. 에이전트가 키를 보지 않도록 `hive discord connect`로 직접 연결하시면 됩니다.", &yes_no(discord))}));
    safety.push(json!({"id": "update-check", "suggest": "yes",
        "title": say("Look for a new version of Hive once a day?", "하루에 한 번 새 버전이 있는지 확인할까요?"),
        "detail": now("Hive asks npm for the newest version number and GitHub for its list of suggested models. It sends nothing about you and never installs by itself.", "npm에서 최신 버전 번호를, GitHub에서 추천 모델 목록을 받아 옵니다. 사용자에 관한 것은 보내지 않고, 저절로 설치하지도 않습니다.", &yes_no(settings.update_check))}));
    for host in hosts.iter().filter(|host| host.has_preview()) {
        let title = &host.title;
        safety.push(json!({"id": "own-browser",
            "title": format!("{title}: {}", say("open web pages in your own browser instead of the one in the app?", "앱 내장 브라우저 대신 평소 쓰는 브라우저로 웹 페이지를 열까요?")),
            "detail": now("Yes: pages open where you are signed in. No: the agent can look at a page inside the app, next to the conversation.", "예: 로그인해 둔 브라우저에서 열립니다. 아니요: 앱 안에서 대화 옆에 열립니다.", &yes_no(settings.own_browser))}));
    }
    json!({
        "schema": 1,
        "notes": false,
        "rule": say("Nothing changes until you press the button. What you leave open stays as it is.", "버튼을 눌러야 설정이 바뀝니다. 답하지 않은 것은 지금 그대로 둡니다."),
        "finish": say("Save settings", "설정 저장"),
        "ended": say("Your answers are with Hive, which saves them now. Something that could not be saved is named where you started this. You can close this page.", "답변을 Hive에 넘겼고, 지금 저장합니다. 저장하지 못한 것이 있으면 설정을 시작한 곳에 나옵니다. 이 페이지는 닫아도 됩니다."),
        "title": say("Set up Hive", "Hive 설정"),
        "intro": say("These choices hold in every app. What you leave open stays as it is. To change something later, tell your agent or run `hive setup` again.", "여기서 고른 것은 모든 앱에서 똑같이 적용됩니다. 답하지 않은 것은 지금 그대로 둡니다. 나중에 바꾸려면 에이전트에게 말하거나 `hive setup`을 다시 실행하세요."),
        "groups": [
            {"title": say("How agents work with you", "에이전트와 일하는 방식"), "items": [
                json!({"id": "language", "title": say("Which language should agents speak with you?", "에이전트가 어떤 언어로 말할까요?"),
                    "detail": now("", "", settings.language.map_or(unset.as_str(), |one| one.pick("English", "한국어"))).trim(),
                    "options": [{"value": "en", "title": "English"}, {"value": "ko", "title": "한국어"}]}),
                json!({"id": "work-style",
                    "title": say("How do you want to work together?", "어떻게 함께 일할까요?"),
                    "detail": now("", "", style).trim(),
                    "suggest_value": "hand-over",
                    "options": [
                        option("hand-over", "Hand over: do everything that needs no one, ask at the end", "맡기기: 할 수 있는 일을 다 하고 질문은 마지막에"),
                        option("together", "Together: show each larger step before doing it", "함께하기: 큰 단계마다 먼저 보여 주기"),
                        option("short", "Short sessions: one task, then stop and save", "짧은 세션: 한 가지를 끝내면 저장하고 멈추기"),
                    ]}),
                json!({"id": "persona", "input": "text",
                    "title": say("How should agents talk?", "에이전트가 어떤 말투로 말할까요?"),
                    "detail": now("In your own words.", "편하게 적으세요.", settings.persona.as_deref().unwrap_or(&unset)),
                    "suggest_value": say("Short and direct. Name problems plainly.", "짧고 직접적으로. 문제는 분명하게 말하기.")}),
                json!({"id": "slots", "input": "number", "max": 100,
                    "title": say("How many workers may run at once?", "작업자를 동시에 몇까지 쓸까요?"),
                    "detail": now("A worker is another AI session that does a part of a large task at the same time. More is faster and uses your limits sooner.", "작업자는 큰 일을 나눠 동시에 맡는 다른 AI 세션입니다. 많을수록 빠르지만 사용 한도도 빨리 닳습니다.", &settings.slots(crate::now()).to_string()),
                    "suggest_value": "3"}),
            ]},
            {"title": say("Limits of your subscriptions", "구독 사용 한도"), "items": [
                json!({"id": "usage-notice", "input": "number", "max": 100,
                    "title": say("From what percent should agents tell you that a limit is near?", "한도를 몇 % 썼을 때 알릴까요?"),
                    "detail": now("You can always use all of it. Your agent can set another level for one app or one limit.", "알려만 드리고, 100%까지 다 쓰실 수 있습니다. 앱이나 한도마다 다르게 하려면 에이전트에게 말하세요.", &settings.usage.notice.to_string()),
                    "suggest_value": "80"}),
                json!({"id": "usage-hold", "input": "number", "max": 100,
                    "title": say("From what percent should no extra worker start?", "몇 %부터 추가 작업자를 시작하지 않을까요?"),
                    "detail": now("Work that runs goes on.", "하던 일은 계속합니다.", &settings.usage.hold.to_string()),
                    "suggest_value": "90"}),
            ]},
            {"title": say("What Hive remembers", "Hive가 기억하는 것"), "items": keeping},
            {"title": say("Safety", "안전"), "items": safety},
        ],
    })
}

/// Changes what was answered. What does not fit is left out and named.
fn apply(answers: &Answers, settings: &mut Settings, hive: &Path) -> Vec<String> {
    let value = |id: &str| answers.get(id).and_then(|answer| answer.value.as_deref());
    let folder = |text: &str| PathBuf::from(text.trim().trim_matches('"'));
    let mut problems = Vec::new();
    match value("language") {
        Some("en") => settings.language = Some(Language::En),
        Some("ko") => settings.language = Some(Language::Ko),
        _ => {}
    }
    if let Some(style) = value("work-style") {
        settings.work_style = WorkStyle::ALL.into_iter().find(|one| one.name() == style);
    }
    if let Some(persona) = value("persona") {
        settings.persona = Some(persona.trim().to_owned());
    }
    // The questions only take numbers that fit.
    if let Some(slots) = value("slots").and_then(|text| text.parse().ok()) {
        problems.extend(settings.set_slots(slots).err());
    }
    let percent = |id: &str| value(id).and_then(|text| text.parse().ok());
    settings.usage.notice = percent("usage-notice").unwrap_or(settings.usage.notice);
    settings.usage.hold = percent("usage-hold").unwrap_or(settings.usage.hold);
    let limit = value("backup-limit").and_then(|text| text.parse().ok());
    settings.backup_limit_mb = limit.unwrap_or(settings.backup_limit_mb);
    let folders = value("folders").unwrap_or_default();
    for one in folders.split(['\n', ';']).filter(|line| !line.trim().is_empty()) {
        problems.extend(settings.connect(&folder(one), hive).err());
    }
    if let Some(place) = value("backup-place") {
        problems.extend(settings.set_backup_place(&folder(place), hive).err());
    }
    settings.backup_confidential =
        said(answers, "backup-confidential").unwrap_or(settings.backup_confidential);
    settings.ai_attribution =
        said(answers, "ai-credit").map_or(settings.ai_attribution, |block| !block);
    settings.sync_confidential =
        said(answers, "sync-confidential").unwrap_or(settings.sync_confidential);
    settings.update_check = said(answers, "update-check").unwrap_or(settings.update_check);
    settings.own_browser = said(answers, "own-browser").unwrap_or(settings.own_browser);
    problems
}

fn said(answers: &Answers, id: &str) -> Option<bool> {
    match answers.get(id)?.choice {
        Choice::Yes => Some(true),
        Choice::No => Some(false),
        Choice::Postponed => None,
    }
}

/// What the user agreed to and only an agent can do.
fn for_the_agent(answers: &Answers, hosts: &[Host]) -> Vec<String> {
    let mut after = Vec::new();
    if said(answers, "sync") == Some(true) && !crate::sync::connected().unwrap_or(false) {
        after.push("Set up the sync as the user-setup skill says.".to_owned());
    }
    if said(answers, "discord") == Some(true) {
        after.push(
            "Tell the user to run `hive discord connect` in their own terminal. Never ask for the \
             keys."
                .to_owned(),
        );
    }
    for host in hosts {
        if let Some(memory) = &host.memory
            && said(answers, &format!("memory-{}", host.name)) == Some(true)
        {
            after.push(format!(
                "Move {}'s own memory into Hive as the user-setup skill says. It is in {}. Then {}.",
                host.title, memory.place, memory.off
            ));
        }
        if let Some(off) = &host.credit_off
            && said(answers, "ai-credit") == Some(true)
        {
            after.push(format!("So that {} does not even try to add a credit, {off}.", host.title));
        }
    }
    after
}

fn click_them(list: &Value, hive: &Path, language: Language) -> Result<Answers, String> {
    let file = hive.join("checklists").join("setup.json");
    let at = |error: io::Error| format!("{}: {error}", file.display());
    fs::create_dir_all(hive.join("checklists")).map_err(at)?;
    fs::write(&file, list.to_string()).map_err(at)?;
    // Answers from a page that was closed halfway come back. Finished ones were applied already.
    let answers = file.with_extension("answers.json");
    let finished =
        fs::read_to_string(&answers).is_ok_and(|text| text.contains("\"finished\": true"));
    if finished {
        fs::remove_file(&answers).map_err(at)?;
    }
    println!("No browser here? Run `hive setup --terminal` instead.");
    let sheet = checklist::show(&file, true, language)?;
    // They may hold paths and names, and nobody needs them any more.
    fs::remove_file(&file).and_then(|()| fs::remove_file(&answers)).map_err(at)?;
    Ok(sheet.answers.answers)
}

/// The same questions for a computer without a browser. An empty line skips one.
fn type_them(list: &Value, language: Language) -> Result<Answers, String> {
    let check: Checklist = serde_json::from_value(list.clone()).map_err(|e| e.to_string())?;
    let mut answers = Answers::new();
    let mut lines = io::stdin().lock().lines();
    let empty = Vec::new();
    println!("{}\n{}", text(list, "title"), text(list, "intro"));
    let groups = list["groups"].as_array().unwrap_or(&empty);
    for item in groups.iter().flat_map(|group| group["items"].as_array().unwrap_or(&empty)) {
        println!("\n{}\n  {}", text(item, "title"), text(item, "detail"));
        let options = item["options"].as_array().unwrap_or(&empty);
        for (index, option) in options.iter().enumerate() {
            println!("  {}. {}", index + 1, text(option, "title"));
        }
        let suggested = match (text(item, "suggest"), text(item, "suggest_value")) {
            ("yes", _) => "y".to_owned(),
            ("no", _) => "n".to_owned(),
            (_, value) => options
                .iter()
                .position(|option| option["value"] == value)
                .map_or(value.to_owned(), |index| (index + 1).to_string()),
        };
        if !suggested.is_empty() {
            let why = text(item, "why");
            let why = if why.is_empty() { String::new() } else { format!(". {why}") };
            println!("  {}: {suggested}{why}", language.pick("Suggested", "추천"));
        }
        let hint = match (options.is_empty(), item["input"].is_null()) {
            (false, _) => language.pick("number, or Enter to skip", "번호, 건너뛰려면 Enter"),
            (true, true) => language.pick("y or n, or Enter to skip", "y 또는 n, 건너뛰려면 Enter"),
            (true, false) => language.pick("Enter to skip", "건너뛰려면 Enter"),
        };
        loop {
            print!("  ({hint}) > ");
            io::stdout().flush().map_err(|e| e.to_string())?;
            let Some(line) = lines.next().transpose().map_err(|e| e.to_string())? else {
                return Ok(answers);
            };
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            let chosen = line.parse::<usize>().ok().and_then(|n| options.get(n.wrapping_sub(1)));
            let plain = options.is_empty() && item["input"].is_null();
            let answer = match line {
                "y" | "Y" if plain => Answer { choice: Choice::Yes, ..Answer::default() },
                "n" | "N" if plain => Answer { choice: Choice::No, ..Answer::default() },
                _ => {
                    let value = chosen.map_or(line, |option| text(option, "value")).to_owned();
                    Answer { choice: Choice::Yes, value: Some(value), ..Answer::default() }
                }
            };
            let id = text(item, "id");
            if check.takes(id, &answer) {
                answers.insert(id.to_owned(), answer);
                break;
            }
            println!(
                "  {}",
                language.pick("That does not fit here.", "여기에는 맞지 않는 답입니다.")
            );
        }
    }
    Ok(answers)
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or("")
}
