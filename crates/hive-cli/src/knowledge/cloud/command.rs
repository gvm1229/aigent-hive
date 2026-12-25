//! `hive knowledge cloud connect|status|sync|disconnect` (OV170-274) and
//! `auto|conflicts|resolve` (OV170-275).

use super::auto;
use super::connect::{connect, ConnectOptions, Connected};
use super::cost::{CloudProvider, PROJECT_NAME};
use super::job::{Job, Stop};
use super::questions;
use super::record::{AddressAnswer, PlanPage, Records};
use super::sync_run::{sync, SyncOptions, SyncReport};
use super::world::{RealWorld, World};
use crate::knowledge::{
    failure, lifetime, optional, parse_options, required, resolve_transfer_root, KnowledgeResult,
};
use crate::user_setup::{set_cloud_wiki, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_questions::CloudAnswer;
use hive_wiki::WikiError;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

const CONNECT: &str = "ConnectCloudKnowledge";
const STATUS: &str = "ShowCloudKnowledge";
const SYNC: &str = "SyncCloudKnowledge";
const DISCONNECT: &str = "DisconnectCloudKnowledge";
const CONFLICTS: &str = "ShowCloudConflicts";
const RESOLVE: &str = "ResolveCloudConflict";
const AUTO: &str = "SetCloudAutoSync";
/// A running sync mostly ends within seconds; a command of the user waits that long for it.
const LOCK_TRIES: usize = 20;
const LOCK_PAUSE: Duration = Duration::from_millis(500);

pub(crate) fn run(arguments: &[String]) -> KnowledgeResult {
    let action = match arguments.first().map(String::as_str) {
        Some("connect") => CONNECT,
        Some("status") => STATUS,
        Some("sync") => SYNC,
        Some("disconnect") => DISCONNECT,
        Some("conflicts") => CONFLICTS,
        Some("resolve") => RESOLVE,
        Some("auto") => AUTO,
        Some(auto::WORKER) => auto::WORKER,
        _ => {
            return failure(
                STATUS,
                &WikiError::InvalidInput(
                    "knowledge cloud takes connect, status, sync, auto, conflicts, resolve or disconnect"
                        .to_owned(),
                ),
            )
        }
    };
    let root = parse_options(
        &arguments[if action == AUTO { 2 } else { 1 }.min(arguments.len())..],
        &[
            "--user-root",
            "--provider",
            "--organization",
            "--project",
            "--region",
            "--plan",
            "--address",
            "--key-file",
            "--confirm",
            "--allow-mass-delete",
            "--id",
            "--answer",
        ],
    )
    .and_then(|options| resolve_transfer_root(&options));
    let user_root = match root {
        Ok(root) => root,
        Err(error) => return failure(action, &error),
    };
    let language = crate::user_setup::output_language(arguments);
    let mut world = RealWorld {
        user_root: user_root.clone(),
    };
    let result = run_in(
        action,
        &arguments[1..],
        &user_root,
        language,
        lifetime::today(),
        &mut world,
    );
    if result.exit_code == 0 && matches!(action, RESOLVE | AUTO) {
        auto::start(&user_root);
    }
    result
}

/// The whole command with a replaceable outside world.
pub(super) fn run_in(
    action: &'static str,
    arguments: &[String],
    user_root: &Path,
    language: InterfaceLanguage,
    today: String,
    world: &mut dyn World,
) -> KnowledgeResult {
    let allowed: &[&str] = match action {
        CONNECT => &[
            "--user-root",
            "--provider",
            "--organization",
            "--project",
            "--region",
            "--plan",
            "--address",
            "--key-file",
            "--confirm",
        ],
        SYNC => &["--user-root", "--address", "--allow-mass-delete"],
        RESOLVE => &["--user-root", "--id", "--answer"],
        _ => &["--user-root"],
    };
    let (switch, arguments) = match (action, arguments.split_first()) {
        (AUTO, Some((switch, rest))) => (switch.as_str(), rest),
        _ => ("", arguments),
    };
    let options = match parse_options(arguments, allowed) {
        Ok(options) => options,
        Err(error) => return failure(action, &error),
    };
    let mut job = Job {
        user_root,
        root_option: optional(&options, "--user-root"),
        language,
        today,
        records: Records::new(user_root),
        world,
    };
    let done = match action {
        CONNECT => run_connect(&mut job, &options),
        SYNC => run_sync(&mut job, &options),
        DISCONNECT => run_disconnect(&mut job),
        CONFLICTS => run_conflicts(&job),
        RESOLVE => run_resolve(&mut job, &options),
        AUTO => run_auto(&job, switch),
        auto::WORKER => {
            auto::work(&mut job);
            run_status(&job)
        }
        _ => run_status(&job),
    };
    match done {
        Ok(done) => done,
        Err(stop) => stopped(action, stop),
    }
}

type Options<'a> = [(&'a str, &'a str)];

fn choice<T: serde::de::DeserializeOwned>(
    options: &Options<'_>,
    name: &str,
    values: &str,
) -> Result<Option<T>, WikiError> {
    optional(options, name)
        .map(|value| {
            serde_json::from_value(json!(value))
                .map_err(|_| WikiError::InvalidInput(format!("{name} takes {values}")))
        })
        .transpose()
}

fn yes(options: &Options<'_>, name: &str) -> Result<bool, WikiError> {
    match optional(options, name) {
        None => Ok(false),
        Some("yes") => Ok(true),
        Some(_) => Err(WikiError::InvalidInput(format!("{name} takes yes"))),
    }
}

fn address(options: &Options<'_>) -> Result<Option<AddressAnswer>, WikiError> {
    choice(options, "--address", "always, this-place or seven-days")
}

fn locked<T>(
    job: &mut Job<'_>,
    work: impl FnOnce(&mut Job<'_>) -> Result<T, Stop>,
) -> Result<T, Stop> {
    let mut lock = job.records.lock()?;
    for _ in 0..LOCK_TRIES {
        if lock.is_some() {
            break;
        }
        job.world.wait(LOCK_PAUSE);
        lock = job.records.lock()?;
    }
    let Some(_lock) = lock else {
        return Err(Stop::Failed {
            code: "hive.cloud-busy",
            text: job
                .say(
                    "다른 세션이 지금 클라우드와 맞추는 중입니다. 끝난 뒤 다시 실행하세요.",
                    "Another session is working with the cloud right now. Try again when it is done.",
                )
                .to_owned(),
        });
    };
    work(job)
}

fn run_connect(job: &mut Job<'_>, options: &Options<'_>) -> Result<KnowledgeResult, Stop> {
    let text = |name| optional(options, name).map(str::to_owned);
    let provider = required(options, "--provider")?;
    let wanted = ConnectOptions {
        provider: CloudProvider::parse(provider).ok_or_else(|| {
            WikiError::InvalidInput("--provider takes neon, mongodb or supabase".to_owned())
        })?,
        organization: text("--organization"),
        project: text("--project"),
        region: text("--region"),
        plan: choice::<PlanPage>(options, "--plan", "free, pro-spend-cap, team or unknown")?,
        address: address(options)?,
        key_file: yes(options, "--key-file")?,
        confirm: text("--confirm"),
    };
    locked(job, |job| {
        let Connected {
            mut connection,
            cloud,
            changed_paths,
        } = connect(job, &wanted)?;
        let name = cloud.provider.name();
        let ko = job.language == InterfaceLanguage::Ko;
        let head = if ko {
            format!("{name}에 연결했습니다.")
        } else {
            format!("Connected to {name}.")
        };
        let first = sync(job, &mut connection, &cloud, &SyncOptions::default());
        auto::told(job);
        match first {
            Ok(report) => Ok(synced(
                job,
                CONNECT,
                "hive.cloud-connected",
                &head,
                &report,
                changed_paths,
                &cloud,
            )),
            // The connection itself is finished; only the first sync has to run again.
            Err(Stop::Failed { code, text }) => Err(Stop::Failed {
                code,
                text: format!(
                    "{head} {}\n{text}",
                    job.say(
                        "첫 동기화는 아직 끝나지 않았습니다. `hive knowledge cloud sync`로 다시 시도하세요.",
                        "The first sync is not done yet. Try again with `hive knowledge cloud sync`.",
                    )
                ),
            }),
            Err(stop) => Err(stop),
        }
    })
}

fn run_sync(job: &mut Job<'_>, options: &Options<'_>) -> Result<KnowledgeResult, Stop> {
    let wanted = SyncOptions {
        address: address(options)?,
        allow_mass_delete: yes(options, "--allow-mass-delete")?,
    };
    locked(job, |job| {
        let Some(cloud) = job.saved()? else {
            return Ok(done(
                SYNC,
                "hive.cloud-off",
                job.say(
                    "클라우드 동기화를 쓰지 않습니다. 지식은 이 컴퓨터에만 있습니다. 켜려면 `hive knowledge cloud connect --provider neon`을 실행하세요.",
                    "Cloud sync is off. Your knowledge is only on this computer. To turn it on, run `hive knowledge cloud connect --provider neon`.",
                ),
                Vec::new(),
                json!({ "connected": false, "items": [] }),
            ));
        };
        let known = job
            .records
            .connection()
            .filter(|known| known.is_for(&cloud));
        let Some(mut connection) = known else {
            let command = job.connect_command(cloud.provider, &[]);
            return Err(Stop::Next {
                code: "hive.cloud-connection-unfinished",
                text: if job.language == InterfaceLanguage::Ko {
                    format!("이 컴퓨터의 연결 기록이 없거나 연결이 끝나지 않았습니다. `{command}`를 다시 실행하세요.")
                } else {
                    format!("The connection record of this computer is missing or unfinished. Run `{command}` again.")
                },
                next: format!("Run `{command}` and follow its next step."),
                choices: Vec::new(),
            });
        };
        let report = sync(job, &mut connection, &cloud, &wanted);
        auto::told(job);
        let report = report?;
        let head = job
            .say("클라우드와 맞췄습니다.", "Synced with the cloud.")
            .to_owned();
        Ok(synced(
            job,
            SYNC,
            "hive.cloud-synced",
            &head,
            &report,
            Vec::new(),
            &cloud,
        ))
    })
}

fn run_disconnect(job: &mut Job<'_>) -> Result<KnowledgeResult, Stop> {
    locked(job, |job| {
        // Works also while knowledge is turned off, so the setting is read without that check.
        let cloud = crate::user_setup::operational_wiki_preferences(job.user_root)
            .map_err(WikiError::InvalidInput)?
            .cloud;
        let connection = job.records.connection();
        let connecting = job.records.connecting();
        if cloud.is_none() && connection.is_none() && connecting.is_none() {
            return Ok(done(
                DISCONNECT,
                "hive.cloud-off",
                job.say(
                    "연결된 클라우드가 없습니다. 바뀐 것은 없습니다.",
                    "No cloud is connected. Nothing changed.",
                ),
                Vec::new(),
                json!({ "connected": false, "items": [] }),
            ));
        }
        let key_file = connection
            .iter()
            .chain(&connecting)
            .any(|known| known.key_file);
        let mut places: Vec<(CloudProvider, String)> = connection
            .iter()
            .chain(&connecting)
            .filter_map(|known| Some((known.provider, known.project.clone()?)))
            .collect();
        places.extend(
            cloud
                .iter()
                .map(|cloud| (cloud.provider, cloud.target.clone())),
        );
        // The key goes first: when that fails everything stays, and the command can run again.
        for (provider, target) in &places {
            let name = job.key_name(*provider, target);
            let removed = job.world.keys(key_file).remove(&name);
            removed.map_err(|error| job.key_problem(error))?;
        }
        job.world
            .remove_mongodb_program()
            .map_err(|error| job.cloud_problem(CloudProvider::Mongodb, error))?;
        let changed = set_cloud_wiki(job.user_root, None).map_err(WikiError::Conflict)?;
        job.records.clear()?;
        let provider = places.first().map(|(provider, _)| *provider);
        let name = provider.map_or("", CloudProvider::name);
        let ko = job.language == InterfaceLanguage::Ko;
        let text = match (provider.is_some(), ko) {
            (true, true) => format!("이 컴퓨터의 클라우드 연결을 끊었습니다. 이 컴퓨터의 지식과 {name}에 있는 사본은 그대로입니다. 사본까지 지우려면 {name} 웹 화면에서 프로젝트 `{PROJECT_NAME}`을 직접 삭제하세요. 다른 컴퓨터도 쓰고 있다면 삭제하지 마세요."),
            (true, false) => format!("This computer is disconnected from the cloud. Your knowledge here and the copy in {name} stay as they are. To delete the copy too, delete the project `{PROJECT_NAME}` yourself on the {name} website. Do not delete it while another computer uses it."),
            (false, true) => "시작했던 연결을 취소했습니다. 이 컴퓨터의 지식은 그대로입니다.".to_owned(),
            (false, false) => "The connection you had started is cancelled. Your knowledge here stays as it is.".to_owned(),
        };
        let item = job.say("이 컴퓨터의 접속 정보 삭제", "Key on this computer removed");
        Ok(done(
            DISCONNECT,
            "hive.cloud-disconnected",
            &text,
            changed,
            json!({
                "connected": false,
                "provider": provider.map(CloudProvider::as_str),
                "items": [{ "target": item, "outcome": "done" }],
            }),
        ))
    })
}

/// One question at a time, so an agent can pass it on as it is.
fn run_conflicts(job: &Job<'_>) -> Result<KnowledgeResult, Stop> {
    let questions = match job.saved()? {
        Some(cloud) => questions::open(job, &cloud)?,
        None => Vec::new(),
    };
    match questions.first() {
        Some(first) => Err(questions::screen(job, first, questions.len())),
        None => Ok(done(
            CONFLICTS,
            "hive.cloud-no-conflicts",
            job.say(
                "고를 것이 없습니다. 두 컴퓨터에서 서로 다르게 바뀐 지식이 없습니다.",
                "Nothing to choose. No knowledge was changed differently on two computers.",
            ),
            Vec::new(),
            json!({ "open": 0 }),
        )),
    }
}

fn run_resolve(job: &mut Job<'_>, options: &Options<'_>) -> Result<KnowledgeResult, Stop> {
    let id = required(options, "--id")?;
    let answer = choice::<CloudAnswer>(options, "--answer", "this-computer, cloud or both")?
        .ok_or_else(|| WikiError::InvalidInput("--answer is required".to_owned()))?;
    locked(job, |job| {
        let changed = |job: &Job<'_>| {
            Stop::Failed {
            code: "hive.cloud-conflict-changed",
            text: job
                .say(
                    "이 질문은 이미 풀렸거나 그 사이에 내용이 바뀌었습니다. 바뀐 것은 없습니다. `hive knowledge cloud conflicts`로 남은 질문을 확인하세요.",
                    "This question is settled already, or the content changed since. Nothing was changed now. See what is left with `hive knowledge cloud conflicts`.",
                )
                .to_owned(),
        }
        };
        let Some(cloud) = job.saved()? else {
            return Err(changed(job));
        };
        let open = questions::open(job, &cloud)?;
        let Some(asked) = open.iter().find(|question| question.id == id) else {
            return Err(changed(job));
        };
        if !asked.answers.contains(&answer) {
            return Err(WikiError::InvalidInput(
                "this question does not offer that --answer".to_owned(),
            )
            .into());
        }
        let report = questions::settle(job, &cloud, asked, answer)?;
        let mut notes = job.records.auto();
        auto::note_questions(job, &cloud, &mut notes, &[])?;
        job.records.save_auto(&notes)?;
        let left = notes.questions.len();
        let ko = job.language == InterfaceLanguage::Ko;
        let mut text = job
            .say(
                "고른 대로 이 컴퓨터의 지식을 정리했습니다. 다음 동기화 때 다른 컴퓨터에도 적용됩니다.",
                "The knowledge on this computer now follows your answer. The next sync brings it to the other computers.",
            )
            .to_owned();
        if job.records.auto_off() {
            text.push_str(job.say(
                " 자동 동기화가 꺼져 있으니 `hive knowledge cloud sync`를 실행하세요.",
                " Automatic sync is off, so run `hive knowledge cloud sync`.",
            ));
        }
        let next = (left > 0).then(|| {
            let _ = if ko {
                write!(text, " 남은 질문: {left}개.")
            } else {
                write!(text, " Questions left: {left}.")
            };
            format!(
                "Run `{}` and ask the next question.",
                job.command("conflicts", &[])
            )
        });
        let mut paths = report.written.clone();
        paths.extend(report.deleted.iter().cloned());
        paths.extend(report.backups.iter().cloned());
        Ok(KnowledgeResult {
            next_action: next,
            ..done(
                RESOLVE,
                "hive.cloud-conflict-settled",
                &text,
                paths,
                json!({
                    "open": left,
                    "backups": report.backups,
                    "items": [{ "target": asked.name, "outcome": "done" }],
                }),
            )
        })
    })
}

fn run_auto(job: &Job<'_>, switch: &str) -> Result<KnowledgeResult, Stop> {
    let on = match switch {
        "on" => true,
        "off" => false,
        _ => {
            return Err(
                WikiError::InvalidInput("knowledge cloud auto takes on or off".to_owned()).into(),
            )
        }
    };
    if !job.records.connected() {
        return Ok(done(
            AUTO,
            "hive.cloud-off",
            job.say(
                "연결된 클라우드가 없어 자동 동기화도 없습니다. 바뀐 것은 없습니다.",
                "No cloud is connected, so nothing syncs by itself. Nothing changed.",
            ),
            Vec::new(),
            json!({ "connected": false, "items": [] }),
        ));
    }
    job.records.set_auto(on)?;
    let (code, text, item) = if on {
        (
            "hive.cloud-auto-on",
            job.say(
                "자동 동기화를 켰습니다. 세션을 시작할 때와 지식을 기록한 뒤에 Hive가 뒤에서 알아서 맞춥니다.",
                "Automatic sync is on. Hive syncs in the background when a session starts and after knowledge is recorded.",
            ),
            job.say("자동 동기화 켜기", "Automatic sync turned on"),
        )
    } else {
        (
            "hive.cloud-auto-off",
            job.say(
                "자동 동기화를 껐습니다. 연결은 그대로이고, `hive knowledge cloud sync`를 실행할 때만 맞춥니다. 다시 켜기: `hive knowledge cloud auto on`",
                "Automatic sync is off. The connection stays, and only `hive knowledge cloud sync` syncs. Turn it on again with `hive knowledge cloud auto on`.",
            ),
            job.say("자동 동기화 끄기", "Automatic sync turned off"),
        )
    };
    Ok(done(
        AUTO,
        code,
        text,
        Vec::new(),
        json!({ "connected": true, "automatic": on, "items": [{ "target": item, "outcome": "done" }] }),
    ))
}

/// Reads only this computer: no program starts and nothing goes over the network.
fn run_status(job: &Job<'_>) -> Result<KnowledgeResult, Stop> {
    let cloud = job.saved()?;
    let ko = job.language == InterfaceLanguage::Ko;
    let connecting = job.records.connecting();
    let started = connecting.as_ref().map(|draft| {
        let command = job.connect_command(draft.provider, &[]);
        let name = draft.provider.name();
        if ko {
            format!("{name} 연결이 도중에 멈춰 있습니다. 이어 하려면 `{command}`를 실행하세요.")
        } else {
            format!("Connecting to {name} is unfinished. To go on, run `{command}`.")
        }
    });
    let connection = cloud
        .as_ref()
        .and_then(|cloud| job.records.connection().filter(|known| known.is_for(cloud)));
    let notes = job.records.auto();
    let conflicts = notes.questions.len();
    let automatic = connection.is_some() && !job.records.auto_off();
    let mut lines = Vec::new();
    match (&cloud, &connection) {
        (None, _) => lines.push(
            job.say(
                "클라우드 동기화를 쓰지 않습니다. 지식은 이 컴퓨터에만 있습니다.",
                "Cloud sync is off. Your knowledge is only on this computer.",
            )
            .to_owned(),
        ),
        (Some(cloud), None) => lines.push(if ko {
            format!("{} 연결 설정은 있지만 이 컴퓨터의 연결 기록이 없습니다. `{}`로 다시 연결하세요.", cloud.provider.name(), job.connect_command(cloud.provider, &[]))
        } else {
            format!("The settings name {}, but the connection record of this computer is missing. Connect again with `{}`.", cloud.provider.name(), job.connect_command(cloud.provider, &[]))
        }),
        (Some(cloud), Some(known)) => {
            let name = cloud.provider.name();
            let never = job.say("없음", "never");
            let last = known.last_sync_on.as_deref().unwrap_or(never);
            let plan = known.plan_allowed_on.as_deref().unwrap_or(never);
            let used = known.used_bytes.unwrap_or(0) / 1_000_000;
            let waiting = known.waiting;
            lines.push(if ko { format!("{name}에 연결됨. 프로젝트: {}", cloud.target) } else { format!("Connected to {name}. Project: {}", cloud.target) });
            lines.push(if ko { format!("- 마지막 동기화: {last}") } else { format!("- Last sync: {last}") });
            lines.push(if ko { format!("- 올리지 못하고 기다리는 변경: {waiting}개") } else { format!("- Changes waiting to be sent: {waiting}") });
            lines.push(if ko { format!("- 두 곳에서 다르게 바뀌어 고를 것: {conflicts}개") } else { format!("- Changed differently in two places, to choose: {conflicts}") });
            if conflicts > 0 {
                let command = job.command("conflicts", &[]);
                lines.push(if ko { format!("  고르기: `{command}`") } else { format!("  To choose: `{command}`") });
            }
            lines.push(match (automatic, ko) {
                (true, true) => "- 자동 동기화: 켜짐(끄기: `hive knowledge cloud auto off`)",
                (true, false) => "- Automatic sync: on (turn off: `hive knowledge cloud auto off`)",
                (false, true) => "- 자동 동기화: 꺼짐(켜기: `hive knowledge cloud auto on`)",
                (false, false) => "- Automatic sync: off (turn on: `hive knowledge cloud auto on`)",
            }.to_owned());
            lines.push(if ko { format!("- 요금제를 마지막으로 확인한 날짜: {plan}") } else { format!("- Plan last checked: {plan}") });
            lines.push(if ko { format!("- 마지막 동기화 때 쓴 저장 공간: {used}MB") } else { format!("- Storage used at the last sync: {used} MB") });
        }
    }
    let problems = notes.problems.values().filter(|problem| !problem.over);
    lines.extend(problems.clone().map(|problem| {
        let head = job.say("마지막 동기화의 문제", "Problem of the last sync");
        format!("- {head}: {}", problem.text)
    }));
    lines.extend(started);
    let data = json!({
        "connected": connection.is_some(),
        "provider": cloud.as_ref().map(|cloud| cloud.provider.as_str()),
        "target": cloud.as_ref().map(|cloud| &cloud.target),
        "connecting": connecting.as_ref().map(|draft| draft.provider.as_str()),
        "last_sync_on": connection.as_ref().and_then(|known| known.last_sync_on.as_ref()),
        "waiting": connection.as_ref().map_or(0, |known| known.waiting),
        "conflicts": conflicts,
        "automatic": automatic,
        "problems": problems.map(|problem| &problem.text).collect::<Vec<_>>(),
        "plan_allowed_on": connection.as_ref().and_then(|known| known.plan_allowed_on.as_ref()),
        "used_bytes": connection.as_ref().and_then(|known| known.used_bytes),
    });
    Ok(done(
        STATUS,
        "hive.cloud-status",
        &lines.join("\n"),
        Vec::new(),
        data,
    ))
}

fn from_now_on(job: &Job<'_>) -> &'static str {
    job.say(
        "앞으로는 세션을 시작할 때와 지식을 기록한 뒤에 Hive가 뒤에서 알아서 맞춥니다. 끄기: `hive knowledge cloud auto off`",
        "From now on Hive syncs by itself in the background when a session starts and after knowledge is recorded. Turn it off with `hive knowledge cloud auto off`.",
    )
}

fn synced(
    job: &Job<'_>,
    action: &'static str,
    code: &'static str,
    head: &str,
    report: &SyncReport,
    mut changed_paths: Vec<String>,
    cloud: &crate::user_setup::CloudWikiPreferences,
) -> KnowledgeResult {
    let ko = job.language == InterfaceLanguage::Ko;
    let mut lines = vec![head.to_owned()];
    let mut items = Vec::new();
    let mut count = |number: usize, korean: &str, english: &str, outcome: &str| {
        if number > 0 {
            let text = if ko {
                format!("{korean} {number}개")
            } else {
                format!("{english}: {number}")
            };
            items.push(json!({ "target": text, "outcome": outcome }));
        }
    };
    count(
        report.sent,
        "클라우드에 올린 파일",
        "Files sent to the cloud",
        "done",
    );
    count(
        report.written.len(),
        "이 컴퓨터에 받은 파일",
        "Files received here",
        "done",
    );
    count(
        report.deleted.len(),
        "백업한 뒤 지운 파일",
        "Files backed up and deleted here",
        "done",
    );
    count(
        report.waiting,
        "올리지 못하고 기다리는 파일",
        "Files waiting to be sent",
        "skipped",
    );
    count(
        report.conflicts.len(),
        "두 곳에서 다르게 바뀌어 이 컴퓨터 내용을 유지한 파일",
        "Files changed in two places; this computer keeps its own",
        "skipped",
    );
    count(
        report.withheld.len(),
        "비밀번호나 폴더 위치가 있어 올리지 않은 파일",
        "Files kept here because of a password or folder",
        "skipped",
    );
    count(
        report.without_folder,
        "이 컴퓨터에 프로젝트 폴더가 없어 받지 않은 문서",
        "Pages skipped because their project folder is not here",
        "skipped",
    );
    if items.is_empty() {
        lines.push(
            job.say("바뀐 지식이 없습니다.", "Nothing had changed.")
                .to_owned(),
        );
    }
    lines.extend(report.notices.iter().cloned());
    let next = (report.questions > 0).then(|| {
        let command = job.command("conflicts", &[]);
        let count = report.questions;
        lines.push(if ko {
            format!("고를 것이 {count}개 있습니다. `{command}`로 하나씩 고르세요. 그때까지 두 내용 모두 남아 있습니다.")
        } else {
            format!("{count} to choose. Go through them with `{command}`. Both versions stay until then.")
        });
        format!("Run `{command}`, ask the user its question, then run the command of the answer.")
    });
    if action == CONNECT {
        lines.push(from_now_on(job).to_owned());
    }
    changed_paths.extend(report.backups.iter().cloned());
    let data = json!({
        "connected": true,
        "provider": cloud.provider.as_str(),
        "target": cloud.target,
        "sent": report.sent,
        "received": report.written,
        "deleted": report.deleted,
        "backups": report.backups,
        "waiting": report.waiting,
        "conflicts": report.conflicts,
        "withheld": report.withheld,
        "without_folder": report.without_folder,
        "questions": report.questions,
        "notices": report.notices,
        "items": items,
    });
    KnowledgeResult {
        next_action: next,
        ..done(action, code, &lines.join("\n"), changed_paths, data)
    }
}

fn done(
    action: &'static str,
    code: &'static str,
    text: &str,
    changed_paths: Vec<String>,
    data: Value,
) -> KnowledgeResult {
    KnowledgeResult {
        schema_version: 1,
        action,
        status: "success",
        exit_code: 0,
        code,
        message: text.to_owned(),
        changed_paths,
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

fn stopped(action: &'static str, stop: Stop) -> KnowledgeResult {
    match stop {
        Stop::Local(error) => failure(action, &error),
        Stop::Failed { code, text } => KnowledgeResult {
            status: "blocked",
            exit_code: 3,
            data: Some(json!({ "screen": text })),
            ..done(action, code, &text, Vec::new(), Value::Null)
        },
        Stop::Next {
            code,
            text,
            next,
            choices,
        } => {
            let choices: Vec<_> = choices
                .iter()
                .map(|choice| json!({ "label": choice.label, "command": choice.command }))
                .collect();
            KnowledgeResult {
                status: "needs-input",
                exit_code: 2,
                next_action: Some(next),
                data: Some(json!({ "screen": text, "choices": choices })),
                ..done(action, code, &text, Vec::new(), Value::Null)
            }
        }
    }
}

/// The screen for a person at a terminal: what stopped the command, then the numbered choices
/// with the command of each. `None` for other results.
pub(crate) fn human(value: &Value, korean: bool) -> Option<String> {
    if !matches!(
        value["action"].as_str(),
        Some(CONNECT | STATUS | SYNC | DISCONNECT | CONFLICTS | RESOLVE | AUTO)
    ) {
        return None;
    }
    if value["exit_code"] == 0 {
        // The notice counts what moved; the message says what it means and what comes next.
        let message = value["message"].as_str()?;
        let language = if korean {
            InterfaceLanguage::Ko
        } else {
            InterfaceLanguage::En
        };
        return Some(match crate::notice::render(value, language) {
            Some(notice) => format!("{notice}\n\n{message}"),
            None => message.to_owned(),
        });
    }
    let mut text = value["data"]["screen"].as_str()?.to_owned();
    for (index, choice) in value["data"]["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let label = choice["label"].as_str().unwrap_or("");
        let _ = write!(text, "\n{}. {label}", index + 1);
        if let Some(command) = choice["command"].as_str() {
            let _ = write!(text, "\n   {command}");
        }
    }
    if value["data"]["choices"]
        .as_array()
        .is_some_and(|choices| !choices.is_empty())
    {
        text.push_str(if korean {
            "\n고른 항목 아래의 명령을 실행하세요."
        } else {
            "\nRun the command below your choice."
        });
    }
    Some(text)
}

/// The choice of services in the result of `hive setup --section wiki`. Never connects.
/// Returns one line for a person at a terminal while nothing is connected.
pub(crate) fn setup_offer(
    user_root: &Path,
    language: InterfaceLanguage,
    data: &mut Option<Value>,
) -> Option<&'static str> {
    let wiki = crate::user_setup::operational_wiki_preferences(user_root).ok()?;
    if !wiki.enabled || wiki.backend != crate::user_setup::WikiBackend::Markdown {
        return None;
    }
    let connected = wiki.cloud.as_ref().map(|cloud| cloud.provider);
    let mut choices = vec![json!({
        "id": "off",
        "recommended": false,
        "command": connected.map(|_| "hive knowledge cloud disconnect --user-root <home>"),
        "effect": "default; knowledge stays on this computer only and everything keeps working",
    })];
    choices.extend(CloudProvider::ALL.iter().map(|provider| {
        json!({
            "id": provider.as_str(),
            "recommended": *provider == CloudProvider::Neon,
            "command": format!(
                "hive knowledge cloud connect --provider {} --user-root <home>",
                provider.as_str()
            ),
            "effect": match provider {
                CloudProvider::Neon => "free copy in Neon; sign in once through a link, nothing to install by hand",
                CloudProvider::Mongodb => "free copy in MongoDB Atlas; needs its program, and each new internet address must be allowed",
                CloudProvider::Supabase => "free copy in Supabase; sign in from a terminal, and an unused project pauses after a week",
            },
        })
    }));
    if let Some(data) = data.get_or_insert_with(|| json!({})).as_object_mut() {
        data.insert(
            "cloud_sync".to_owned(),
            json!({
                "question_pending": connected.is_none(),
                "connected": connected.map(CloudProvider::as_str),
                "choices": choices,
            }),
        );
    }
    connected.is_none().then_some(match language {
        InterfaceLanguage::Ko => "지식을 무료 클라우드에도 보관해 여러 컴퓨터에서 쓰려면 `hive knowledge cloud connect --provider neon`을 실행하세요. 선택 사항입니다.",
        InterfaceLanguage::En => "To keep a free cloud copy of your knowledge for several computers, run `hive knowledge cloud connect --provider neon`. This is optional.",
    })
}
