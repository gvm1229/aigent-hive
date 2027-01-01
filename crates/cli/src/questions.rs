//! `hive setup`: the user's choices, asked by this program and not by an agent. An agent could
//! forget to ask, or ask in plain text and stop.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use hive_core::{Language, Settings, WorkStyle};
use hive_hosts::Host;
use serde_json::{Value, json};

use crate::{checklist, hive_home, home};

type Answers = BTreeMap<String, Value>;

pub fn run(language: Option<Language>, terminal: bool) -> Result<(), String> {
    let hive = hive_home()?;
    let mut settings = Settings::read(&hive)?;
    let language = language.or(settings.language).unwrap_or(Language::En);
    let hosts = hosts()?;
    let list = questions(&settings, language, &hosts);
    let answers =
        if terminal { type_them(&list, language)? } else { click_them(&list, &hive, language)? };
    let after = apply(&answers, &mut settings, &hosts)?;
    settings.write(&hive)?;
    println!("{}", language.pick("Your settings are saved.", "설정을 저장했습니다."));
    if !after.is_empty() {
        println!("\nFor the agent, because the user said yes to this:");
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
    let place = settings.backup_place.as_ref().map(|place| place.display().to_string());
    let mut keeping = vec![json!({"id": "folders", "input": "text",
            "title": say("Should Hive also look into folders with notes of your own?", "직접 정리한 노트 폴더도 Hive가 찾아보게 할까요?"),
            "detail": say("Optional. Write the full path of a folder with Markdown files, one per line. Hive only reads it, and you can change this at any time. Leave it empty to skip.", "선택 사항입니다. Markdown 파일이 있는 폴더의 전체 경로를 한 줄에 하나씩 적으세요. Hive는 읽기만 하고, 언제든 바꿀 수 있습니다. 건너뛰려면 비워 두세요.")})];
    for host in hosts {
        if let Some(memory) = &host.memory {
            let title = &host.title;
            keeping.push(json!({"id": format!("memory-{}", host.name), "suggest": "yes",
                "title": format!("{title}: {}", say("move its own memory into Hive and turn it off?", "앱 자체 기억을 Hive로 옮기고 끌까요?")),
                "detail": say("Your agent compares both, keeps the newer fact and asks you where it cannot tell. The old files stay where they are.", "에이전트가 둘을 비교해 더 새로운 쪽을 남기고, 판단할 수 없는 것만 여쭙니다. 원래 파일은 그대로 둡니다."),
                "why": format!("{} ({})", say("Two memories drift apart, and one of them is lost when you change apps", "기억이 두 곳에 있으면 서로 어긋나고, 앱을 바꾸면 한쪽을 잃습니다"), memory.off)}));
        }
    }
    let mut safety = vec![
        json!({"id": "ai-credit", "suggest": "yes",
        "title": say("Keep AI credits out of your commits and pull requests?", "커밋과 PR에 AI 표시가 들어가지 않게 할까요?"),
        "detail": now("Lines such as \"Co-Authored-By: Claude\" are refused.", "\"Co-Authored-By: Claude\" 같은 줄을 막습니다.", if settings.ai_attribution {
                language.pick("allowed", "허용")
            } else {
                language.pick("refused", "막음")
            })}),
        json!({"id": "backup-place", "input": "text",
            "title": say("Where should backups go?", "백업을 어디에 둘까요?"),
            "detail": now("Write the full path of a folder, such as one on another drive. Empty keeps the present place.", "다른 드라이브처럼 원하는 폴더의 전체 경로를 적으세요. 비워 두면 지금 위치를 유지합니다.", place.as_deref().unwrap_or("hive-backups"))}),
        json!({"id": "backup-confidential", "suggest": "yes",
            "title": say("Put confidential facts, such as your address, into backups?", "주소 같은 기밀 지식도 백업에 넣을까요?"),
            "detail": say("Yes: they survive when this computer breaks, if the backups are on another drive. Whoever can open that place can read them. No: they cannot leak from there, and are lost with this computer.", "예: 백업이 다른 드라이브에 있으면 이 컴퓨터가 고장 나도 남습니다. 대신 그곳을 열 수 있는 사람은 읽을 수 있습니다. 아니요: 백업에서 새지 않지만, 이 컴퓨터와 함께 사라집니다.")}),
    ];
    if hosts.iter().any(|host| host.has_preview()) {
        safety.push(json!({"id": "own-browser",
            "title": say("Open web pages in your own browser instead of the one in Claude's app?", "Claude 앱의 내장 브라우저 대신 평소 쓰는 브라우저로 웹 페이지를 열까요?"),
            "detail": say("Works only in Claude's desktop app.", "Claude 데스크톱 앱에서만 작동합니다.")}));
    }
    json!({
        "schema": 1,
        "notes": false,
        "title": say("Set up Hive", "Hive 설정"),
        "intro": say("These choices hold in every app. What you leave open stays as it is. To change something later, tell your agent or open this page again.", "여기서 고른 것은 모든 앱에서 똑같이 적용됩니다. 답하지 않은 것은 지금 그대로 둡니다. 나중에 바꾸려면 에이전트에게 말하거나 이 페이지를 다시 여세요."),
        "groups": [
            {"title": say("How agents work with you", "에이전트와 일하는 방식"), "items": [
                json!({"id": "language", "title": say("Which language should agents speak with you?", "에이전트가 어떤 언어로 말할까요?"),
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
                json!({"id": "slots", "input": "number",
                    "title": say("How many workers may run at once?", "작업자를 동시에 몇까지 쓸까요?"),
                    "detail": now("More is faster and uses your limits sooner.", "많을수록 빠르지만 사용 한도도 빨리 닳습니다.", &settings.slots.to_string()),
                    "suggest_value": "3"}),
            ]},
            {"title": say("Limits of your subscriptions", "구독 사용 한도"), "items": [
                json!({"id": "usage-notice", "input": "number",
                    "title": say("From what percent should agents tell you that a limit is near?", "한도를 몇 % 썼을 때 알릴까요?"),
                    "detail": now("You can always use all of it.", "알려만 드리고, 100%까지 다 쓰실 수 있습니다.", &settings.usage.notice.to_string()),
                    "suggest_value": "80"}),
                json!({"id": "usage-hold", "input": "number",
                    "title": say("From what percent should no extra worker start?", "몇 %부터 추가 작업자를 시작하지 않을까요?"),
                    "detail": now("Work that runs goes on.", "하던 일은 계속합니다.", &settings.usage.hold.to_string()),
                    "suggest_value": "90"}),
            ]},
            {"title": say("What Hive remembers", "Hive가 기억하는 것"), "items": keeping},
            {"title": say("Safety", "안전"), "items": safety},
        ],
    })
}

fn apply(
    answers: &Answers,
    settings: &mut Settings,
    hosts: &[Host],
) -> Result<Vec<String>, String> {
    let value = |id: &str| answers.get(id).and_then(|answer| answer["value"].as_str());
    let yes = |id: &str| match answers.get(id).and_then(|answer| answer["choice"].as_str()) {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    };
    let percent = |id: &str| -> Result<Option<u8>, String> {
        let Some(text) = value(id) else { return Ok(None) };
        let number = text.parse().ok().filter(|number| (1..=100).contains(number));
        number.map(Some).ok_or_else(|| format!("{text} is no percent between 1 and 100"))
    };
    let folder = |text: &str| -> Result<PathBuf, String> {
        let folder = PathBuf::from(text.trim().trim_matches('"'));
        let fits = folder.is_absolute() && folder.is_dir();
        fits.then_some(folder).ok_or_else(|| format!("{text} is not the full path of a folder"))
    };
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
    if let Some(slots) = value("slots") {
        let number = slots.parse().ok().filter(|number| (1..=100).contains(number));
        settings.slots = number.ok_or_else(|| format!("{slots} is no number of workers"))?;
    }
    settings.usage.notice = percent("usage-notice")?.unwrap_or(settings.usage.notice);
    settings.usage.hold = percent("usage-hold")?.unwrap_or(settings.usage.hold);
    if let Some(folders) = value("folders") {
        for line in folders.lines().filter(|line| !line.trim().is_empty()) {
            let folder = folder(line)?;
            if !settings.knowledge_folders.contains(&folder) {
                settings.knowledge_folders.push(folder);
            }
        }
    }
    if let Some(place) = value("backup-place") {
        settings.backup_place = Some(folder(place)?);
    }
    settings.backup_confidential =
        yes("backup-confidential").unwrap_or(settings.backup_confidential);
    settings.ai_attribution = yes("ai-credit").map_or(settings.ai_attribution, |block| !block);
    settings.own_browser = yes("own-browser").unwrap_or(settings.own_browser);
    let moved = hosts.iter().filter(|host| yes(&format!("memory-{}", host.name)) == Some(true));
    Ok(moved
        .filter_map(|host| {
            let memory = host.memory.as_ref()?;
            Some(format!(
                "Move {}'s own memory into Hive as the user-setup skill says. It is in {}. Then {}.",
                host.title, memory.place, memory.off
            ))
        })
        .collect())
}

fn click_them(list: &Value, hive: &Path, language: Language) -> Result<Answers, String> {
    let file = hive.join("checklists").join("setup.json");
    let at = |error: io::Error| format!("{}: {error}", file.display());
    fs::create_dir_all(hive.join("checklists")).map_err(at)?;
    fs::write(&file, list.to_string()).map_err(at)?;
    // Old answers would look like new ones.
    let answers = file.with_extension("answers.json");
    match fs::remove_file(&answers) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(at(error)),
        _ => {}
    }
    println!("No browser here? Run `hive setup --terminal` instead.");
    checklist::show(&file, true, language)?;
    let text = fs::read_to_string(&answers).map_err(at)?;
    let all: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    serde_json::from_value(all["answers"].clone()).map_err(|e| e.to_string())
}

/// The same questions for a computer without a browser. An empty line skips one.
fn type_them(list: &Value, language: Language) -> Result<Answers, String> {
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
            let answer = match (options.is_empty(), item["input"].as_str(), line) {
                (false, _, _) => {
                    chosen.map(|option| json!({"choice": "yes", "value": option["value"]}))
                }
                (true, Some("number"), _) => {
                    line.parse::<u32>().ok().map(|_| json!({"choice": "yes", "value": line}))
                }
                (true, Some(_), _) => Some(json!({"choice": "yes", "value": line})),
                (true, None, "y" | "Y") => Some(json!({"choice": "yes"})),
                (true, None, "n" | "N") => Some(json!({"choice": "no"})),
                (true, None, _) => None,
            };
            if let Some(answer) = answer {
                answers.insert(text(item, "id").to_owned(), answer);
                break;
            }
        }
    }
    Ok(answers)
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or("")
}
