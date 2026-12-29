//! `hive knowledge cloud connect|status|sync|disconnect` (OV170-274), `add-computer`,
//! `remove-computer` and `hive setup --join` (OV170-281), and `auto|conflicts|resolve`
//! (OV170-275), and `settings` (OV170-283).

use super::auto;
use super::computers::{self, Removal, Removed};
use super::connect::{connect, ConnectOptions, Connected};
use super::cost::{CloudProvider, PROJECT_NAME};
use super::job::{Job, Stop};
use super::questions;
use super::record::{AddressAnswer, Auto, Connection, JoinAnswer, MergeAnswer, PlanPage, Records};
use super::settings::{self, Request};
use super::sync_run::{preview, sync, unsent, LocalOnly, SyncOptions, SyncReport};
use super::world::{RealWorld, World};
use super::{join, local_only};
use crate::knowledge::{
    failure, lifetime, optional, parse_options, required, resolve_transfer_root, KnowledgeResult,
};
use crate::user_setup::{set_cloud_wiki, CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_apply::{cloud_held_along, HeldLine};
use hive_wiki::bundle_store::cloud_questions::CloudAnswer;
use hive_wiki::cloud_sync::{is_held_mark, is_shared_collection, is_shared_path, CloudState};
use hive_wiki::rag::{is_kept_here, is_retired};
use hive_wiki::store::{KeptHere, RagStore};
use hive_wiki::WikiError;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CONNECT: &str = "ConnectCloudKnowledge";
const STATUS: &str = "ShowCloudKnowledge";
const SYNC: &str = "SyncCloudKnowledge";
const DISCONNECT: &str = "DisconnectCloudKnowledge";
const COMPUTERS: &str = "ManageCloudComputers";
const CONFLICTS: &str = "ShowCloudConflicts";
const RESOLVE: &str = "ResolveCloudConflict";
const AUTO: &str = "SetCloudAutoSync";
const SETTINGS: &str = "SyncCloudSettings";
const KEEP_HERE: &str = "KeepKnowledgeHere";
/// How long a command of the user waits for another one. A sync in the background mostly ends
/// within seconds. Tests hold the lock on purpose and need not wait that long.
const LOCK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

/// What the arguments ask for. Joining reports as connecting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Command {
    Connect,
    Join(Option<JoinAnswer>),
    Status,
    Sync,
    Disconnect,
    AddComputer,
    RemoveComputer,
    Conflicts,
    Resolve,
    Settings,
    KeepHere,
    /// `on` or `off` follows.
    Auto,
    /// The separate process of the automatic sync.
    Worker,
}

impl Command {
    pub(super) fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "connect" => Self::Connect,
            "status" => Self::Status,
            "sync" => Self::Sync,
            "disconnect" => Self::Disconnect,
            "add-computer" => Self::AddComputer,
            "remove-computer" => Self::RemoveComputer,
            "conflicts" => Self::Conflicts,
            "resolve" => Self::Resolve,
            "settings" => Self::Settings,
            "keep-here" => Self::KeepHere,
            "auto" => Self::Auto,
            auto::WORKER => Self::Worker,
            _ => return None,
        })
    }

    const fn action(self) -> &'static str {
        match self {
            Self::Connect | Self::Join(_) => CONNECT,
            Self::Status => STATUS,
            Self::Sync => SYNC,
            Self::Disconnect => DISCONNECT,
            Self::AddComputer | Self::RemoveComputer => COMPUTERS,
            Self::Conflicts => CONFLICTS,
            Self::Resolve => RESOLVE,
            Self::Settings => SETTINGS,
            Self::KeepHere => KEEP_HERE,
            Self::Auto => AUTO,
            Self::Worker => auto::WORKER,
        }
    }

    const fn options(self) -> &'static [&'static str] {
        match self {
            Self::Connect => &[
                "--user-root",
                "--provider",
                "--organization",
                "--project",
                "--region",
                "--plan",
                "--address",
                "--key-file",
                "--password-changed",
                "--merge",
                "--confirm",
            ],
            Self::Join(_) => &[
                "--user-root",
                "--project",
                "--plan",
                "--address",
                "--key-file",
                "--merge",
                "--confirm",
            ],
            Self::Sync => &[
                "--user-root",
                "--address",
                "--allow-mass-delete",
                "--local-only",
            ],
            Self::RemoveComputer => &["--user-root", "--computer", "--confirm", "--key-replaced"],
            Self::Resolve => &["--user-root", "--id", "--answer"],
            Self::KeepHere => &["--user-root", "--claim", "--answer"],
            Self::Settings => &[
                "--user-root",
                "--apply",
                "--except",
                "--keep",
                "--share",
                "--undo",
            ],
            Self::Status
            | Self::Disconnect
            | Self::AddComputer
            | Self::Conflicts
            | Self::Auto
            | Self::Worker => &["--user-root"],
        }
    }
}

pub(crate) fn run(arguments: &[String]) -> KnowledgeResult {
    let Some(command) = arguments.first().and_then(|word| Command::parse(word)) else {
        return failure(
            STATUS,
            &WikiError::InvalidInput(
                "knowledge cloud takes connect, status, sync, disconnect, add-computer, remove-computer, settings, auto, conflicts, resolve or keep-here"
                    .to_owned(),
            ),
        );
    };
    // `on` or `off` stands before the options.
    let skipped = if command == Command::Auto { 2 } else { 1 };
    let root = parse_options(
        &arguments[skipped.min(arguments.len())..],
        command.options(),
    )
    .and_then(|options| resolve_transfer_root(&options));
    start(command, &arguments[1..], root)
}

/// `hive setup --join [<answer>] [<options of connect>]`.
pub(crate) fn run_join(arguments: &[String]) -> KnowledgeResult {
    let parsed = split_join(arguments).and_then(|(answer, rest)| {
        let command = Command::Join(answer);
        let options = parse_options(&rest, command.options())?;
        // Before the first setup there is no wiki setting yet, and the command says so itself.
        let root = if optional(&options, "--user-root").is_some() {
            resolve_transfer_root(&options)?
        } else {
            let root =
                crate::user_install::resolve_user_root_path().map_err(WikiError::InvalidInput)?;
            hive_core::ensure_consumer_target(&root)
                .map_err(|error| WikiError::InvalidInput(error.to_string()))?;
            root
        };
        Ok((command, rest, root))
    });
    match parsed {
        Ok((command, rest, root)) => start(command, &rest, Ok(root)),
        Err(error) => failure(CONNECT, &error),
    }
}

/// Take `--join` and the answer behind it out of the arguments.
pub(super) fn split_join(
    arguments: &[String],
) -> Result<(Option<JoinAnswer>, Vec<String>), WikiError> {
    let mut rest = arguments.to_vec();
    let at = rest.iter().position(|word| word == "--join");
    let at = at.ok_or_else(|| WikiError::InvalidInput("missing --join".to_owned()))?;
    rest.remove(at);
    if rest.get(at).is_none_or(|word| word.starts_with("--")) {
        return Ok((None, rest));
    }
    let word = rest.remove(at);
    let answer = JoinAnswer::parse(&word).ok_or_else(|| {
        WikiError::InvalidInput(
            "--join takes neon, mongodb, supabase, unsure, separate or first".to_owned(),
        )
    })?;
    Ok((Some(answer), rest))
}

fn start(
    command: Command,
    arguments: &[String],
    root: Result<PathBuf, WikiError>,
) -> KnowledgeResult {
    let user_root = match root {
        Ok(root) => root,
        Err(error) => return failure(command.action(), &error),
    };
    let language = crate::user_setup::output_language(arguments);
    let mut world = RealWorld {
        user_root: user_root.clone(),
    };
    let result = run_in(
        command,
        arguments,
        &user_root,
        language,
        lifetime::today(),
        &mut world,
    );
    if result.exit_code == 0 && matches!(command, Command::Resolve | Command::Auto) {
        auto::start(&user_root);
    }
    result
}

/// The whole command with a replaceable outside world.
pub(super) fn run_in(
    command: Command,
    arguments: &[String],
    user_root: &Path,
    language: InterfaceLanguage,
    today: String,
    world: &mut dyn World,
) -> KnowledgeResult {
    let action = command.action();
    let (switch, arguments) = match (command, arguments.split_first()) {
        (Command::Auto, Some((switch, rest))) => (switch.as_str(), rest),
        _ => ("", arguments),
    };
    let options = match parse_options(arguments, command.options()) {
        Ok(options) => options,
        Err(error) => return failure(action, &error),
    };
    let mut job = Job {
        user_root,
        root_option: optional(&options, "--user-root"),
        language,
        today,
        records: Records::new(user_root),
        join: matches!(command, Command::Join(_)),
        world,
    };
    let done = match command {
        Command::Connect => required(&options, "--provider")
            .map_err(Stop::from)
            .and_then(|name| {
                let provider = CloudProvider::parse(name).ok_or_else(|| {
                    WikiError::InvalidInput("--provider takes neon, mongodb or supabase".to_owned())
                })?;
                run_connect(&mut job, provider, &options)
            }),
        Command::Join(answer) => run_join_in(&mut job, answer, &options),
        Command::Sync => run_sync(&mut job, &options),
        Command::Disconnect => run_disconnect(&mut job),
        Command::Status => run_status(&job),
        Command::AddComputer => run_add_computer(&job),
        Command::RemoveComputer => run_remove_computer(&mut job, &options),
        Command::Conflicts => run_conflicts(&job),
        Command::Resolve => run_resolve(&mut job, &options),
        Command::Settings => run_settings(&mut job, &options),
        Command::KeepHere => run_keep_here(&mut job, &options),
        Command::Auto => run_auto(&job, switch),
        Command::Worker => {
            auto::work(&mut job);
            run_status(&job)
        }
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
    let Some(_lock) = job.records.lock_within(LOCK_WAIT)? else {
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

/// The first question about other computers, or its answer.
fn run_join_in(
    job: &mut Job<'_>,
    answer: Option<JoinAnswer>,
    options: &Options<'_>,
) -> Result<KnowledgeResult, Stop> {
    let Some(answer) = answer else {
        return Err(join::ask_service(job));
    };
    let provider = CloudProvider::parse(answer.as_str());
    // A connection that works needs no answer about other computers any more.
    let connected = job.records.connection().is_some();
    if answer.joins() || !connected {
        job.records.save_join_answer(answer)?;
    }
    if let Some(provider) = provider {
        if !crate::user_setup::is_set_up(job.user_root).map_err(WikiError::InvalidInput)? {
            return Err(setup_first(job, provider));
        }
        return run_connect(job, provider, options);
    }
    if answer == JoinAnswer::Unsure {
        return Err(join::ask_account(job));
    }
    locked(job, |job| {
        // Only an unfinished attempt ends here; a finished connection stays.
        job.records.end_connecting()?;
        let text = job.say(
            "답을 저장했습니다. 이 컴퓨터의 지식과 설정은 그대로이고 다시 묻지 않습니다. 나중에 다른 컴퓨터의 지식을 쓰려면 `hive setup --join`을 실행하세요.",
            "Your answer is saved. The knowledge and settings of this computer stay as they are, and Hive does not ask again. To use the knowledge of another computer later, run `hive setup --join`.",
        );
        Ok(done(
            CONNECT,
            "hive.cloud-join-answer-saved",
            text,
            Vec::new(),
            json!({ "other_computer": answer.as_str(), "items": [] }),
        ))
    })
}

/// The knowledge needs a finished first setup to live in. The answer is saved already, so
/// setup does not ask about other computers again.
fn setup_first(job: &Job<'_>, provider: CloudProvider) -> Stop {
    let command = job.join_command(provider.as_str(), &[]);
    let text = if job.language == InterfaceLanguage::Ko {
        format!("이 컴퓨터의 Hive 첫 설정을 먼저 끝내야 합니다. `hive setup`을 실행한 뒤 `{command}`를 다시 실행하세요. 어느 서비스에 연결할지는 저장해 두었습니다.")
    } else {
        format!("Hive needs its first setup on this computer before it can connect. Run `hive setup`, then `{command}` again. The service you chose is saved.")
    };
    Stop::Next {
        code: "hive.cloud-setup-first",
        text,
        next: format!("Finish the global Hive setup of this computer with the user-setup Skill without asking about other computers again, then run `{command}`."),
        choices: Vec::new(),
    }
}

fn run_connect(
    job: &mut Job<'_>,
    provider: CloudProvider,
    options: &Options<'_>,
) -> Result<KnowledgeResult, Stop> {
    let text = |name| optional(options, name).map(str::to_owned);
    let wanted = ConnectOptions {
        provider,
        join: job.join,
        merge: choice::<MergeAnswer>(options, "--merge", "cloud or one-by-one")?,
        organization: text("--organization"),
        project: text("--project"),
        region: text("--region"),
        plan: choice::<PlanPage>(options, "--plan", "free, pro-spend-cap, team or unknown")?,
        address: address(options)?,
        key_file: yes(options, "--key-file")?,
        password_changed: yes(options, "--password-changed")?,
        confirm: text("--confirm"),
    };
    ensure_converted(job)?;
    locked(job, |job| {
        let Connected {
            mut connection,
            cloud,
            changed_paths,
            new,
        } = connect(job, &wanted)?;
        if new && job.records.join_answer().is_some_and(JoinAnswer::joins) {
            // The service that works counts, whatever was answered before.
            job.records.save_join_answer(provider.into())?;
        }
        let name = cloud.provider.name();
        let ko = job.language == InterfaceLanguage::Ko;
        let head = if ko {
            format!("{name}에 연결했습니다. 지식은 이 컴퓨터와 {name}에 함께 보관합니다. 원본은 이 컴퓨터의 파일이라 인터넷 없이도 씁니다.")
        } else {
            format!("Connected to {name}. Your knowledge is kept on this computer and in {name} together. The files here stay the original and work offline.")
        };
        let password_was_visible = connection.password_was_visible;
        let first = sync(job, &mut connection, &cloud, &SyncOptions::default());
        auto::told(job);
        match first {
            Ok(mut report) => {
                if connection.local_only_open {
                    // One question at a time; the next sync leads to the others.
                    report.questions = 0;
                    report.settings_waiting = 0;
                }
                let mut result = synced(
                    job,
                    CONNECT,
                    "hive.cloud-connected",
                    &head,
                    &report,
                    changed_paths,
                    &cloud,
                );
                if connection.local_only_open {
                    let entries = local_only::entries(job, &report.held)?;
                    return Err(local_only::ask(job, &with_items(&result), &entries));
                }
                if password_was_visible {
                    let (text, next) = visible_password(job, &cloud.target);
                    result.message = format!("{}\n{text}", result.message);
                    result.next_action = result.next_action.or(Some(next));
                }
                if new && !job.join {
                    let (guide, commands) = computers::guide(job, cloud.provider);
                    result.message = format!("{}\n\n{guide}", result.message);
                    if let Some(data) = result.data.as_mut() {
                        data["other_computer"] = json!({ "commands": commands });
                    }
                }
                Ok(result)
            }
            // An older connection that does not answer now is no new success.
            Err(Stop::Failed { code, text }) if !new => Err(Stop::Failed {
                code,
                text: if ko {
                    format!("{name} 연결 설정은 이 컴퓨터에 있지만 지금은 맞추지 못했습니다.\n{text}")
                } else {
                    format!("This computer is set up for {name}, but it could not sync now.\n{text}")
                },
            }),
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
        local_only: choice::<LocalOnly>(options, "--local-only", "upload, keep or delete")?,
    };
    locked(job, |job| {
        let Some((cloud, mut connection)) = connected(job)? else {
            return Ok(off(job, SYNC));
        };
        ensure_converted(job)?;
        let report = sync(job, &mut connection, &cloud, &wanted);
        auto::told(job);
        let mut report = report?;
        if connection.local_only_open {
            report.questions = 0;
            report.settings_waiting = 0;
        }
        let head = job
            .say("클라우드와 맞췄습니다.", "Synced with the cloud.")
            .to_owned();
        let result = synced(
            job,
            SYNC,
            "hive.cloud-synced",
            &head,
            &report,
            Vec::new(),
            &cloud,
        );
        // Also after a first sync that `connect` could not finish.
        if connection.local_only_open {
            let entries = local_only::entries(job, &report.held)?;
            return Err(local_only::ask(job, &with_items(&result), &entries));
        }
        Ok(result)
    })
}

/// While an upgrade still converts something, nothing is created, sent or received
/// (OV170-284). Every ordinary command goes on with the conversion first.
fn ensure_converted(job: &Job<'_>) -> Result<(), Stop> {
    if !crate::upgrade::first_run::unfinished(job.user_root) {
        return Ok(());
    }
    Err(Stop::Failed {
        code: "hive.cloud-update-unfinished",
        text: job
            .say(
                "Hive 업데이트가 옛 자료를 새 형식으로 바꾸는 일을 아직 끝내지 못해 클라우드와 맞추지 않았습니다. 이 컴퓨터의 지식은 그대로 쓸 수 있습니다. `hive update`를 실행해 남은 일을 확인하세요.",
                "The Hive update has not finished converting older data, so nothing was synced. The knowledge on this computer keeps working. Run `hive update` to see what is left.",
            )
            .to_owned(),
    })
}

/// The database of the settings and the record that belongs to it. `None`: sync is off.
fn connected(job: &Job<'_>) -> Result<Option<(CloudWikiPreferences, Connection)>, Stop> {
    let Some(cloud) = job.saved()? else {
        return Ok(None);
    };
    let known = job.records.connection();
    if let Some(connection) = known.filter(|known| known.is_for(&cloud)) {
        return Ok(Some((cloud, connection)));
    }
    let command = job.connect_command(cloud.provider, &[]);
    Err(Stop::Next {
        code: "hive.cloud-connection-unfinished",
        text: if job.language == InterfaceLanguage::Ko {
            format!("이 컴퓨터의 연결 기록이 없거나 연결이 끝나지 않았습니다. `{command}`를 다시 실행하세요.")
        } else {
            format!("The connection record of this computer is missing or unfinished. Run `{command}` again.")
        },
        next: format!("Run `{command}` and follow its next step."),
        choices: Vec::new(),
    })
}

fn off(job: &Job<'_>, action: &'static str) -> KnowledgeResult {
    done(
        action,
        "hive.cloud-off",
        job.say(
            "클라우드 동기화를 쓰지 않습니다. 지식은 이 컴퓨터에만 있습니다. 켜려면 `hive knowledge cloud connect --provider neon`을 실행하세요. 다른 컴퓨터가 이미 쓰는 클라우드에는 `hive setup --join`으로 연결합니다.",
            "Cloud sync is off. Your knowledge is only on this computer. To turn it on, run `hive knowledge cloud connect --provider neon`. To use the cloud copy of another computer, run `hive setup --join`.",
        ),
        Vec::new(),
        json!({ "connected": false, "items": [] }),
    )
}

/// Reads only this computer. The text holds nothing secret.
fn run_add_computer(job: &Job<'_>) -> Result<KnowledgeResult, Stop> {
    let Some((cloud, _)) = connected(job)? else {
        return Ok(off(job, COMPUTERS));
    };
    let (guide, commands) = computers::guide(job, cloud.provider);
    Ok(done(
        COMPUTERS,
        "hive.cloud-computer-guide",
        &guide,
        Vec::new(),
        json!({
            "provider": cloud.provider.as_str(),
            "commands": commands,
            "items": [],
        }),
    ))
}

fn run_remove_computer(job: &mut Job<'_>, options: &Options<'_>) -> Result<KnowledgeResult, Stop> {
    let wanted = Removal {
        computer: optional(options, "--computer"),
        confirm: optional(options, "--confirm"),
        key_replaced: yes(options, "--key-replaced")?,
    };
    locked(job, |job| {
        let Some((cloud, connection)) = connected(job)? else {
            return Ok(off(job, COMPUTERS));
        };
        let own = connection.computer_id.clone();
        let (computer, left) = match computers::remove(job, connection, &cloud, &wanted)? {
            Removed::Done { computer, left } => (computer, left),
            Removed::Nobody => {
                let text = job.say(
                    "이 클라우드를 쓰는 다른 컴퓨터가 없습니다. 바뀐 것은 없습니다.",
                    "No other computer uses this cloud copy. Nothing changed.",
                );
                let data = json!({ "removed": null, "items": [] });
                return Ok(done(
                    COMPUTERS,
                    "hive.cloud-computer-none",
                    text,
                    Vec::new(),
                    data,
                ));
            }
        };
        let label = computers::label(&computer, job.language);
        let name = cloud.provider.name();
        let ko = job.language == InterfaceLanguage::Ko;
        let mut lines = vec![if ko {
            format!("{label}의 접속을 막았습니다. 클라우드의 지식과 이 컴퓨터는 그대로입니다.")
        } else {
            format!("{label} is blocked. The knowledge in the cloud and this computer stay as they are.")
        }];
        lines.push(if ko {
            format!("잃어버린 컴퓨터라면 {name} 웹 화면에서 비밀번호를 바꾸고 모든 기기에서 로그아웃하세요. {name} 로그인이 그 컴퓨터에 남아 있으면 다시 연결할 수 있습니다.")
        } else {
            format!("If the computer is lost, change your {name} password on its website and sign out everywhere. A {name} sign-in that is still on that computer could connect it again.")
        });
        if cloud.provider == CloudProvider::Supabase {
            lines.push(job.say(
                "계속 쓸 다른 컴퓨터마다 `hive setup --join supabase`를 한 번 실행하세요. 새 key를 받을 때까지 동기화만 멈춥니다.",
                "Run `hive setup --join supabase` once on every other computer you keep. Until it has the new key, only its sync stops.",
            ).to_owned());
        }
        lines.extend(computers::lines(job, &left, &own));
        let item = if ko {
            format!("{label} 접속 차단")
        } else {
            format!("{label} blocked")
        };
        Ok(done(
            COMPUTERS,
            "hive.cloud-computer-removed",
            &lines.join("\n"),
            Vec::new(),
            json!({
                "removed": computer.computer_id,
                "computers": left,
                "items": [{ "target": item, "outcome": "done" }],
            }),
        ))
    })
}

fn run_disconnect(job: &mut Job<'_>) -> Result<KnowledgeResult, Stop> {
    let done = disconnect(job)?;
    if done.code == "hive.cloud-disconnected" {
        // Not under the lock of the cloud work: this one waits for the setup lock.
        crate::user_setup::cloud_copy_ended(job.user_root);
    }
    Ok(done)
}

fn disconnect(job: &mut Job<'_>) -> Result<KnowledgeResult, Stop> {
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
            removed.map_err(|error| job.key_problem(*provider, error))?;
        }
        job.world
            .remove_mongodb_program()
            .map_err(|error| job.cloud_problem(CloudProvider::Mongodb, error))?;
        let changed = set_cloud_wiki(job.user_root, None).map_err(WikiError::Conflict)?;
        job.records.clear()?;
        if job.records.join_answer().is_some_and(JoinAnswer::joins) {
            // Setup must not start the connection the user just ended.
            job.records.save_join_answer(JoinAnswer::Separate)?;
        }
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
                "고를 것이 없습니다. 두 컴퓨터에서 서로 다르게 바뀐 지식이나 설정이 없습니다.",
                "Nothing to choose. No knowledge or setting was changed differently on two computers.",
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
    // The answer may change the settings, which the conversion is still working on.
    ensure_converted(job)?;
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
        if let Some(settled) = settings::settle(job, &cloud, id, answer)? {
            return setting_settled(job, &cloud, settled);
        }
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
        let stays = asked.here.stays_here || asked.cloud.stays_here;
        let mut text = if stays {
            job.say(
                "고른 대로 이 컴퓨터의 지식을 정리했습니다. 이 컴퓨터에만 두는 글은 보내지 않으며 다른 컴퓨터의 글은 그대로입니다.",
                "The knowledge on this computer now follows your answer. The text that stays only here is not sent, and the text of your other computers does not change.",
            )
        } else {
            job.say(
                "고른 대로 이 컴퓨터의 지식을 정리했습니다. 다음 동기화 때 다른 컴퓨터에도 적용됩니다.",
                "The knowledge on this computer now follows your answer. The next sync brings it to the other computers.",
            )
        }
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

/// The result of a question about a setting; the other questions go on after it.
fn setting_settled(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    settled: settings::Done,
) -> Result<KnowledgeResult, Stop> {
    let left = settings::note_again(job, cloud)?;
    let text = job.say(
        "고른 대로 설정을 정리했습니다. 다음 동기화 때 다른 컴퓨터에도 알립니다.",
        "The setting now follows your answer. The next sync tells the other computers.",
    );
    let mut result = settings_result(job, RESOLVE, "hive.cloud-conflict-settled", text, settled);
    if let Some(data) = result.data.as_mut() {
        data["open"] = json!(left);
    }
    result.next_action = (left > 0).then(|| {
        format!(
            "Run `{}` and ask the next question.",
            job.command("conflicts", &[])
        )
    });
    Ok(result)
}

fn settings_result(
    job: &Job<'_>,
    action: &'static str,
    code: &'static str,
    text: &str,
    settled: settings::Done,
) -> KnowledgeResult {
    let mut lines = vec![text.to_owned()];
    lines.extend(settled.notices.iter().cloned());
    let items: Vec<_> = settled
        .names
        .iter()
        .map(|name| {
            let label = job.say("설정", "Setting");
            json!({ "target": format!("{label}: {name}"), "outcome": "done" })
        })
        .collect();
    let mut paths = settled.changed_paths;
    paths.extend(settled.backup.iter().cloned());
    let data = json!({
        "backup": settled.backup,
        "notices": settled.notices,
        "items": items,
    });
    done(action, code, &lines.join("\n"), paths, data)
}

/// Settings of another computer: show the differences, or carry one answer out.
fn run_settings(job: &mut Job<'_>, options: &Options<'_>) -> Result<KnowledgeResult, Stop> {
    let list = |name| {
        optional(options, name).map(|names| {
            let names = names.split(',').map(str::trim);
            names.filter(|name| !name.is_empty()).collect::<Vec<_>>()
        })
    };
    let except = list("--except");
    let request = match (
        optional(options, "--apply"),
        list("--keep"),
        list("--share"),
        yes(options, "--undo")?,
    ) {
        (Some(id), None, None, false) => Request::Apply {
            id,
            except: except.unwrap_or_default(),
        },
        (None, Some(names), None, false) if except.is_none() => Request::Keep(names),
        (None, None, Some(names), false) if except.is_none() => Request::Share(names),
        (None, None, None, true) if except.is_none() => Request::Undo,
        (None, None, None, false) if except.is_none() => Request::Show,
        _ => return Err(WikiError::InvalidInput(
            "settings takes one of --apply, --keep, --share and --undo; --except goes with --apply"
                .to_owned(),
        )
        .into()),
    };
    // The lock is a write; without a connection there is nothing to protect (OV170-396).
    if connected(job)?.is_none() {
        return Ok(off(job, SETTINGS));
    }
    locked(job, |job| {
        let Some((cloud, _)) = connected(job)? else {
            return Ok(off(job, SETTINGS));
        };
        ensure_converted(job)?;
        let answer = settings::run(job, &cloud, request)?;
        let left = settings::note_again(job, &cloud)?;
        let mut result = settings_result(job, SETTINGS, answer.code, &answer.text, answer.done);
        let news = job.records.auto().settings;
        result.next_action = if news.is_some() {
            Some(settings_next(job))
        } else {
            (left > 0).then(|| conflicts_next(job))
        };
        Ok(result)
    })
}

fn settings_next(job: &Job<'_>) -> String {
    let command = job.command("settings", &[]);
    format!("Run `{command}`, ask the user its question, then run the command of the answer.")
}

fn conflicts_next(job: &Job<'_>) -> String {
    let command = job.command("conflicts", &[]);
    format!("Run `{command}`, ask the user its question, then run the command of the answer.")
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
#[allow(clippy::too_many_lines)] // One screen, line by line.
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
    let settings = notes.settings.as_ref().map_or(0, |news| news.count);
    let automatic = connection.is_some() && !job.records.auto_off();
    let waiting = waiting(job, cloud.as_ref(), connection.as_ref());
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
            lines.push(if ko { format!("{name}에 연결됨. 프로젝트: {}", cloud.target) } else { format!("Connected to {name}. Project: {}", cloud.target) });
            lines.push(if ko { format!("- 마지막 동기화: {last}") } else { format!("- Last sync: {last}") });
            lines.push(if ko { format!("- 올리지 못하고 기다리는 변경: {waiting}개") } else { format!("- Changes waiting to be sent: {waiting}") });
            lines.push(if ko { format!("- 두 곳에서 다르게 바뀌어 고를 것: {conflicts}개") } else { format!("- Changed differently in two places, to choose: {conflicts}") });
            if conflicts > 0 {
                let command = job.command("conflicts", &[]);
                lines.push(if ko { format!("  고르기: `{command}`") } else { format!("  To choose: `{command}`") });
            }
            lines.extend(settings_line(job, settings));
            lines.push(match (automatic, ko) {
                (true, true) => "- 자동 동기화: 켜짐(끄기: `hive knowledge cloud auto off`)",
                (true, false) => "- Automatic sync: on (turn off: `hive knowledge cloud auto off`)",
                (false, true) => "- 자동 동기화: 꺼짐(켜기: `hive knowledge cloud auto on`)",
                (false, false) => "- Automatic sync: off (turn on: `hive knowledge cloud auto on`)",
            }.to_owned());
            lines.push(if ko { format!("- 요금제를 마지막으로 확인한 날짜: {plan}") } else { format!("- Plan last checked: {plan}") });
            lines.push(if ko { format!("- 마지막 동기화 때 쓴 저장 공간: {used}MB") } else { format!("- Storage used at the last sync: {used} MB") });
            if known.password_was_visible {
                lines.push(visible_password(job, &cloud.target).0);
            }
        }
    }
    let own = connection.as_ref().map(|known| known.computer_id.as_str());
    let list = cloud
        .as_ref()
        .filter(|_| own.is_some())
        .map_or_else(Vec::new, |cloud| job.records.computers(cloud));
    let held = cloud.as_ref().map_or(0, |cloud| held(job, cloud));
    lines.extend(sharing(job, &list, own.unwrap_or_default(), held));
    lines.extend(marked_line(job));
    let along = held_along(job, cloud.as_ref());
    lines.extend(along_lines(job, &along));
    let (information, marks_to_send, marks_received, held_lines) =
        kept_here_lines(job, cloud.as_ref(), connection.as_ref(), &notes, &mut lines);
    let problems = problem_lines(job, &notes, started, &mut lines);
    let data = json!({
        "connected": connection.is_some(),
        "provider": cloud.as_ref().map(|cloud| cloud.provider.as_str()),
        "target": cloud.as_ref().map(|cloud| &cloud.target),
        "connecting": connecting.as_ref().map(|draft| draft.provider.as_str()),
        "last_sync_on": connection.as_ref().and_then(|known| known.last_sync_on.as_ref()),
        "waiting": waiting,
        "conflicts": conflicts,
        "settings": settings,
        "settings_kept": cloud.as_ref().map(|cloud| kept_settings(job, cloud)),
        "automatic": automatic,
        "problems": problems,
        "information": information,
        "moved_marks_kept_from_cloud": marks_to_send,
        "held_lines": held_lines_data(&held_lines),
        "moved_marks_waiting_here": marks_received,
        "plan_allowed_on": connection.as_ref().and_then(|known| known.plan_allowed_on.as_ref()),
        "used_bytes": connection.as_ref().and_then(|known| known.used_bytes),
        "computer_id": own,
        "computers": list,
        "held": held,
        "kept_here": marked(job),
        "held_with_mark": along
            .iter()
            .map(|(id, by)| json!({ "claim_id": id, "held_by": by }))
            .collect::<Vec<_>>(),
    });
    Ok(done(
        STATUS,
        "hive.cloud-status",
        &lines.join("\n"),
        Vec::new(),
        data,
    ))
}

/// For `status`: the changes to send, counted now. The last sync does not know what was written
/// after it, which matters while the automatic sync is off (OV170-358).
fn waiting(
    job: &Job<'_>,
    cloud: Option<&CloudWikiPreferences>,
    known: Option<&Connection>,
) -> usize {
    let (Some(cloud), Some(known)) = (cloud, known) else {
        return 0;
    };
    if crate::upgrade::first_run::unfinished(job.user_root) {
        return known.waiting;
    }
    unsent(job, cloud).unwrap_or(known.waiting)
}

/// For `status`: what went wrong in the last sync, then an unfinished connection. Adds the
/// lines and returns the problem texts.
fn problem_lines(
    job: &Job<'_>,
    notes: &Auto,
    started: Option<String>,
    lines: &mut Vec<String>,
) -> Vec<String> {
    let label = job.say("마지막 동기화의 문제", "Problem of the last sync");
    let problems: Vec<_> = notes
        .problems
        .iter()
        .filter(|(code, problem)| !problem.over && code.as_str() != auto::PROJECTS_STAY_HERE)
        .map(|(_, problem)| problem.text.clone())
        .collect();
    lines.extend(problems.iter().map(|text| format!("- {label}: {text}")));
    lines.extend(started);
    problems
}

/// For `status`: what stays here by design. Adds the lines and returns what the data names:
/// the information texts, the two counts of held marks and the held lines.
fn kept_here_lines(
    job: &Job<'_>,
    cloud: Option<&CloudWikiPreferences>,
    connection: Option<&Connection>,
    notes: &Auto,
    lines: &mut Vec<String>,
) -> (Vec<String>, usize, usize, Vec<HeldLine>) {
    let information: Vec<_> = notes
        .problems
        .iter()
        .filter(|(code, note)| !note.over && code.as_str() == auto::PROJECTS_STAY_HERE)
        .map(|(_, note)| note.text.clone())
        .collect();
    lines.extend(information.iter().map(|text| format!("- {text}")));
    let (to_send, received, held) = cloud
        .filter(|_| connection.is_some())
        .map_or((0, 0, Vec::new()), |cloud| held_marks(job, cloud));
    lines.extend(marks_lines(job, to_send, received, &held));
    (information, to_send, received, held)
}

/// For `status`: marks of moved facts held back from sending, and received ones that wait.
fn held_marks(job: &Job<'_>, cloud: &CloudWikiPreferences) -> (usize, usize, Vec<HeldLine>) {
    let waiting = job.records.state(cloud);
    let received = waiting
        .conflicts
        .iter()
        .filter(|(path, conflict)| is_shared_path(path) && is_held_mark(path, conflict))
        .count();
    let (to_send, held) = if crate::upgrade::first_run::unfinished(job.user_root) {
        (0, Vec::new())
    } else {
        preview(job, cloud).map_or((0, Vec::new()), |outcome| {
            (outcome.marks_held_back, outcome.held_lines)
        })
    };
    (to_send, received, held)
}

fn held_lines_data(held: &[HeldLine]) -> Value {
    held.iter()
        .map(|line| {
            json!({
                "claim_id": line.claim_id,
                "held_by": line.held_by,
                "cannot_be_sent": line.cannot_be_sent,
            })
        })
        .collect()
}

/// One line per held record: which old knowledge it is, what keeps it and the way out.
fn held_line_texts(job: &Job<'_>, held: &[HeldLine]) -> Vec<String> {
    let ko = job.language == InterfaceLanguage::Ko;
    let mut lines = Vec::new();
    for line in held {
        let id = &line.claim_id;
        if !line.held_by.is_empty() {
            let marks = line.held_by.join(", ");
            lines.push(if ko {
                format!("  - {id}: 이력에 표시한 지식이 있음 ({marks}). `hive knowledge cloud keep-here --claim <번호> --answer no`로 표시를 풀면 그 글도 클라우드로 보냄")
            } else {
                format!("  - {id}: its history holds marked knowledge ({marks}). Removing the mark with `hive knowledge cloud keep-here --claim <id> --answer no` also sends that text")
            });
        }
        if line.cannot_be_sent {
            lines.push(if ko {
                format!("  - {id}: 이력에 비밀번호, 폴더 경로, 기밀 표시 때문에 보낼 수 없는 글이 있음. 다른 컴퓨터에서도 그만 쓰려면 그 컴퓨터에서 이 지식을 잊기로 표시")
            } else {
                format!("  - {id}: its history holds text that cannot be sent (a password, a folder of a computer or a confidential mark). To stop using it on your other computers, forget it there")
            });
        }
        if line.held_by.is_empty() && !line.cannot_be_sent {
            lines.push(if ko {
                format!("  - {id}: 새 내용이 아직 클라우드에 없어 기다리는 중")
            } else {
                format!("  - {id}: waiting, its new text is not in the cloud yet")
            });
        }
    }
    lines
}

fn marks_lines(job: &Job<'_>, to_send: usize, received: usize, held: &[HeldLine]) -> Vec<String> {
    let ko = job.language == InterfaceLanguage::Ko;
    let mut lines = Vec::new();
    if to_send > 0 {
        lines.push(if ko {
            format!("- 이 컴퓨터에서 바꾸거나 잊었지만 그 기록을 올리지 않은 지식: {to_send}개. 다른 컴퓨터는 아직 쓰고 있을 수 있음")
        } else {
            format!("- Changed or forgotten here, but that record is not sent: {to_send}. Your other computers may still use it")
        });
        lines.extend(held_line_texts(job, held));
    }
    if received > 0 {
        lines.push(if ko {
            format!("- 옮겼다는 표시를 받고 기다리는 지식: {received}개. 새 지식이 도착해야 적용되며, 오지 않으면 그대로 남음")
        } else {
            format!("- Marks of moved knowledge waiting here: {received}. They apply only if the new knowledge arrives, which may never happen")
        });
    }
    lines
}

/// For `status`: the current knowledge marked "keep only on this computer".
fn marked(job: &Job<'_>) -> usize {
    RagStore::open(job.user_root)
        .and_then(|store| store.load_canonical_snapshot(1))
        .map_or(0, |snapshot| {
            snapshot
                .claims
                .iter()
                .filter(|claim| is_kept_here(claim) && !is_retired(claim))
                .count()
        })
}

/// For `status`: the current claims without a mark that a mark keeps here.
fn held_along(job: &Job<'_>, cloud: Option<&CloudWikiPreferences>) -> Vec<(String, Vec<String>)> {
    let state = cloud.map_or_else(CloudState::default, |cloud| job.records.state(cloud));
    cloud_held_along(job.user_root, &state).unwrap_or_default()
}

/// The lines of `status` about that knowledge, with the marks its release takes.
fn along_lines(job: &Job<'_>, along: &[(String, Vec<String>)]) -> Vec<String> {
    const SHOWN: usize = 10;
    if along.is_empty() {
        return Vec::new();
    }
    let count = along.len();
    let mut lines = vec![if job.language == InterfaceLanguage::Ko {
        format!("- 표시는 없지만 표시 때문에 이 컴퓨터에 남는 지식: {count}개. 풀려면 그 지식을 남기는 번호마다 `hive knowledge cloud keep-here --claim <번호> --answer no`")
    } else {
        format!("- Knowledge without a mark that stays here because of a mark: {count}. To release one, run `hive knowledge cloud keep-here --claim <id> --answer no` for each ID that holds it")
    }];
    let held_by = job.say("남기는 표시", "held by");
    lines.extend(
        along
            .iter()
            .take(SHOWN)
            .map(|(id, by)| format!("  - {id}: {held_by} {}", by.join(", "))),
    );
    lines
}

/// The line of `status` about the marked knowledge, when there is some.
fn marked_line(job: &Job<'_>) -> Option<String> {
    let marked = marked(job);
    let text = if job.language == InterfaceLanguage::Ko {
        format!("- 이 컴퓨터에만 두기로 표시한 지식: {marked}개. 하나씩 풀려면 `hive knowledge cloud keep-here --claim <번호> --answer no`")
    } else {
        format!("- Knowledge marked to stay only here: {marked}. To remove one mark, run `hive knowledge cloud keep-here --claim <id> --answer no`")
    };
    (marked > 0).then_some(text)
}

/// For `status`: the knowledge that stays only here.
fn held(job: &Job<'_>, cloud: &CloudWikiPreferences) -> usize {
    let state = job.records.state(cloud);
    local_only::kept(job.user_root, &state).map_or_else(
        |_| {
            state
                .held
                .iter()
                .filter(|path| is_shared_path(path))
                .count()
        },
        |kept| kept.len(),
    )
}

/// Said until the user reset the password that was visible while the project was created, with
/// the next step for the agent. No program may do it: Supabase lets the role Hive has change no
/// password (`42501`), its official program has no command for it, and the web address for it
/// needs the account sign-in, which Hive never reads (ADR-0033).
fn visible_password(job: &Job<'_>, project: &str) -> (String, String) {
    let page = format!("https://supabase.com/dashboard/project/{project}/database/settings");
    let provider = CloudProvider::Supabase.as_str();
    let command = job.command(
        "connect",
        &[("--provider", provider), ("--password-changed", "yes")],
    );
    let text = if job.language == InterfaceLanguage::Ko {
        format!("직접 할 일 하나: 새 Supabase 프로젝트의 데이터베이스 비밀번호를 바꿔 주세요. 프로젝트를 만드는 동안 이 컴퓨터의 다른 프로그램이 볼 수 있던 값인데, Supabase는 이 비밀번호를 웹 화면에서만 바꾸게 합니다.\n- 바꾸는 곳: {page} 의 데이터베이스 비밀번호(Database password) 항목\n- Hive는 이 비밀번호를 쓰지 않습니다. 바꿔도 연결은 그대로이고, 새 비밀번호를 Hive나 대화에 알려 줄 필요가 없습니다\n- 바꾼 뒤: `{command}`를 실행하면 이 안내를 끝냅니다")
    } else {
        format!("One thing only you can do: reset the database password of the new Supabase project. Other programs on this computer could see it while the project was created, and Supabase lets you change it only on its website.\n- Where: the Database password section of {page}\n- Hive does not use this password. The connection keeps working after the change, and nobody needs the new one: never paste it into Hive or a chat\n- After that: run `{command}`, and Hive stops telling you")
    };
    let next = format!("Show the user the whole message. Only the user resets this password, on the website; never ask for it. Run `{command}` only after the user said that it is done.");
    (text, next)
}

/// For `status`: the settings that follow only this computer.
fn kept_settings(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
) -> std::collections::BTreeSet<String> {
    let known = job.records.settings(cloud);
    known.unwrap_or_default().kept
}

/// For `status`: settings of another computer that wait for the user.
fn settings_line(job: &Job<'_>, count: usize) -> Option<String> {
    let command = job.command("settings", &[]);
    (count > 0).then(|| {
        if job.language == InterfaceLanguage::Ko {
            format!("- 이 컴퓨터에 적용할 수 있는 다른 컴퓨터의 설정: {count}개. 보기: `{command}`")
        } else {
            format!("- Settings of another computer you can use here: {count}. To see them: `{command}`")
        }
    })
}

fn from_now_on(job: &Job<'_>) -> &'static str {
    if job.records.auto_off() {
        return job.say(
            "자동 동기화는 꺼져 있어 `hive knowledge cloud sync`를 실행할 때만 맞춥니다. 켜기: `hive knowledge cloud auto on`",
            "Automatic sync is off, so only `hive knowledge cloud sync` syncs. Turn it on with `hive knowledge cloud auto on`.",
        );
    }
    job.say(
        "앞으로는 세션을 시작할 때와 지식을 기록한 뒤에 Hive가 뒤에서 알아서 맞춥니다. 끄기: `hive knowledge cloud auto off`",
        "From now on Hive syncs by itself in the background when a session starts and after knowledge is recorded. Turn it off with `hive knowledge cloud auto off`.",
    )
}

/// The computers of the cloud copy, and what only this one keeps, for `status`.
fn sharing(job: &Job<'_>, list: &[super::store::Computer], own: &str, held: usize) -> Vec<String> {
    let ko = job.language == InterfaceLanguage::Ko;
    let mut lines = Vec::new();
    if !list.is_empty() {
        lines.push(
            job.say(
                "연결한 컴퓨터(마지막 동기화 때 기준)",
                "Connected computers, as of the last sync",
            )
            .to_owned(),
        );
        lines.extend(computers::lines(job, list, own));
    }
    if held > 0 {
        lines.push(if ko {
            format!("- 이 컴퓨터에만 둔 지식: {held}개. 올리려면 `hive knowledge cloud sync --local-only upload`")
        } else {
            format!("- Knowledge kept only here: {held}. To send it, run `hive knowledge cloud sync --local-only upload`")
        });
    }
    lines
}

#[allow(clippy::too_many_lines)] // One line of the result per kind of change.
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
    count(
        report.marked,
        "이 컴퓨터에만 두기로 표시한 지식",
        "Knowledge marked to stay only here",
        "skipped",
    );
    count(
        report.held.len(),
        "이 컴퓨터에만 두고 올리지 않은 파일",
        "Files only this computer has, not sent",
        "skipped",
    );
    count(
        report.settings_sent,
        "클라우드에 올린 설정",
        "Settings sent to the cloud",
        "done",
    );
    if items.is_empty() {
        lines.push(
            job.say("바뀐 지식이 없습니다.", "Nothing had changed.")
                .to_owned(),
        );
    }
    if !report.withheld.is_empty() {
        lines.push(withheld_line(job, &report.withheld));
    }
    if !report.backups.is_empty() {
        let places = report.backups.join(", ");
        lines.push(if ko {
            format!("바꾸거나 지우기 전의 파일을 백업했습니다: {places}")
        } else {
            format!("Files were backed up before they changed or went away: {places}")
        });
    }
    lines.extend(marks_lines(
        job,
        report.marks_held_back,
        0,
        &report.held_lines,
    ));
    lines.extend(report.notices.iter().cloned());
    let next = (report.questions > 0).then(|| {
        let command = job.command("conflicts", &[]);
        let count = report.questions;
        lines.push(if ko {
            format!("고를 것이 {count}개 있습니다. `{command}`로 하나씩 고르세요. 그때까지 두 내용 모두 남아 있습니다.")
        } else {
            format!("{count} to choose. Go through them with `{command}`. Both versions stay until then.")
        });
        conflicts_next(job)
    });
    let next = next.or_else(|| {
        let count = report.settings_waiting;
        (count > 0).then(|| {
            let command = job.command("settings", &[]);
            lines.push(if ko {
                format!("다른 컴퓨터의 설정 {count}개를 이 컴퓨터에도 적용할 수 있습니다. `{command}`로 보고 고르세요. 아직 바뀐 것은 없습니다.")
            } else {
                format!("{count} settings of your other computer can be used here too. See and choose with `{command}`. Nothing changed yet.")
            });
            settings_next(job)
        })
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
        "held": report.held,
        "kept_here": report.marked,
        "moved_marks_kept_from_cloud": report.marks_held_back,
        "held_lines": held_lines_data(&report.held_lines),
        "questions": report.questions,
        "settings_sent": report.settings_sent,
        "settings_waiting": report.settings_waiting,
        "notices": report.notices,
        "items": items,
    });
    KnowledgeResult {
        next_action: next,
        ..done(action, code, &lines.join("\n"), changed_paths, data)
    }
}

/// Which files stay here, and what lets them go up. Only the user changes their own text.
fn withheld_line(job: &Job<'_>, paths: &[String]) -> String {
    const SHOWN: usize = 3;
    let names = paths.iter().take(SHOWN);
    let names = names.map(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        // A recorded fact has a file name of 70 random letters.
        match name.char_indices().nth(40) {
            Some(_) => format!("{}…", name.chars().take(16).collect::<String>()),
            None => name.to_owned(),
        }
    });
    let names = names.collect::<Vec<_>>().join(", ");
    let more = paths.len().saturating_sub(SHOWN);
    if job.language == InterfaceLanguage::Ko {
        let more = if more > 0 {
            format!(" 외 {more}개")
        } else {
            String::new()
        };
        format!("올리지 않은 파일: {names}{more}. 비밀번호처럼 보이는 글이나 컴퓨터의 폴더 위치가 적혀 있어 이 컴퓨터에만 둡니다. Hive는 이 글을 고치지 않습니다. 그 부분을 지우면 다음 동기화 때 올립니다.")
    } else {
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        format!("Files not sent: {names}{more}. They hold text that looks like a password, or a folder of a computer, so they stay only here. Hive does not change that text. Remove that part, and the next sync sends them.")
    }
}

/// The message with what moved, for a screen that no notice goes with.
fn with_items(result: &KnowledgeResult) -> String {
    let mut text = result.message.clone();
    let items = result
        .data
        .as_ref()
        .and_then(|data| data["items"].as_array());
    for item in items.into_iter().flatten() {
        let _ = write!(text, "\n- {}", item["target"].as_str().unwrap_or_default());
    }
    text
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
        Some(
            CONNECT
                | STATUS
                | SYNC
                | DISCONNECT
                | COMPUTERS
                | CONFLICTS
                | RESOLVE
                | AUTO
                | SETTINGS
                | KEEP_HERE
        )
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
    let other = join_answer(user_root);
    let mut choices = vec![json!({
        "id": "off",
        "recommended": false,
        "command": connected.map(|_| "hive knowledge cloud disconnect --user-root <home>"),
        "effect": "default; knowledge is kept on this computer only and everything keeps working",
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
                CloudProvider::Neon => "kept on this computer and in Neon together, free; the local files stay the original and work offline; sign in once through a link, nothing to install by hand",
                CloudProvider::Mongodb => "kept on this computer and in MongoDB Atlas together, free; the local files stay the original and work offline; needs its program, and each new internet address must be allowed",
                CloudProvider::Supabase => "kept on this computer and in Supabase together, free; the local files stay the original and work offline; sign in from a terminal, and an unused project pauses after a week",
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
                "other_computer": {
                    "question_pending": connected.is_none() && other.is_none(),
                    "answer": other.map(JoinAnswer::as_str),
                    "command": "hive setup --join --user-root <home>",
                    "effect": "kept on this computer and in the cloud another computer already uses, together; the local files stay the original and work offline; creates no new project",
                },
            }),
        );
    }
    connected.is_none().then_some(match language {
        InterfaceLanguage::Ko => "지식을 이 컴퓨터와 무료 클라우드에 함께 보관해 여러 컴퓨터에서 쓰려면 `hive knowledge cloud connect --provider neon`을 실행하세요. 원본은 이 컴퓨터의 파일입니다. 선택 사항입니다.",
        InterfaceLanguage::En => "To keep your knowledge on this computer and in a free cloud together, for several computers, run `hive knowledge cloud connect --provider neon`. The files here stay the original. This is optional.",
    })
}

/// The saved answer to the first setup question about other computers.
pub(crate) fn join_answer(user_root: &Path) -> Option<JoinAnswer> {
    Records::new(user_root).join_answer()
}

pub(crate) fn save_join_answer(user_root: &Path, answer: JoinAnswer) -> Result<(), String> {
    Records::new(user_root)
        .save_join_answer(answer)
        .map_err(|error| error.to_string())
}

/// The claims the cloud holds now, as of the last sync: the ones with an agreed content. Empty
/// without a connection or a readable state, so a successor of a marked claim is marked then
/// (OV170-428).
pub(crate) fn published_claims(user_root: &Path) -> BTreeSet<String> {
    let records = Records::new(user_root);
    crate::user_setup::operational_wiki_preferences(user_root)
        .ok()
        .and_then(|wiki| wiki.cloud)
        .filter(|cloud| {
            records
                .connection()
                .is_some_and(|known| known.is_for(cloud))
        })
        .map(|cloud| records.state(&cloud))
        .into_iter()
        .flat_map(|state| state.base)
        .filter(|(path, base)| is_shared_path(path) && base.sha256.is_some())
        .filter_map(|(path, _)| {
            let (_, name) = path.split_once("/Claims/")?;
            name.strip_suffix(".md").map(str::to_owned)
        })
        .collect()
}

/// `keep-here`: mark one claim, or remove its mark, which nothing else does (OV170-428).
#[allow(clippy::too_many_lines)] // One command: every refusal and every text.
fn run_keep_here(job: &mut Job<'_>, options: &Options<'_>) -> Result<KnowledgeResult, Stop> {
    let id = required(options, "--claim")?.to_owned();
    let kept = match required(options, "--answer")? {
        "yes" => true,
        "no" => false,
        _ => return Err(WikiError::InvalidInput("--answer takes yes or no".to_owned()).into()),
    };
    ensure_converted(job)?;
    locked(job, |job| {
        let store = RagStore::open(job.user_root)?;
        let claims = store.load_canonical_snapshot(1)?.claims;
        let found = claims
            .iter()
            .filter(|claim| claim.claim_id == id)
            .collect::<Vec<_>>();
        if found.is_empty() {
            return Err(Stop::Failed {
                code: "hive.cloud-keep-here-unknown",
                text: job
                    .say(
                        "이 번호의 지식이 없습니다. 바뀐 것은 없습니다.",
                        "No knowledge has this ID. Nothing changed.",
                    )
                    .to_owned(),
            });
        }
        let global = found
            .iter()
            .any(|claim| is_shared_collection(&claim.collection_id));
        if !kept {
            return Ok(unmark(job, &store, &id, global)?);
        }
        let published = published_claims(job.user_root);
        if published.contains(&id) {
            return Err(Stop::Failed {
                code: "hive.cloud-keep-here-shared",
                text: job
                    .say(
                        "이 지식은 이미 다른 컴퓨터와 함께 쓰고 있어 이 컴퓨터에만 둘 수 없습니다. 어디에서도 쓰지 않으려면 잊기로 표시하세요.",
                        "Your other computers already use this knowledge, so it cannot stay only here. To stop using it everywhere, forget it.",
                    )
                    .to_owned(),
            });
        }
        let report = store.keep_here_with_history(&BTreeSet::from([id.clone()]), &published)?;
        if report.changed_paths.is_empty() {
            let text = job.say(
                "이 지식은 이미 이 컴퓨터에만 둡니다. 바뀐 것은 없습니다.",
                "This knowledge already stays only on this computer. Nothing changed.",
            );
            return Ok(keep_result(&id, true, text, Vec::new(), &[]));
        }
        let text = if job.records.connection().is_some() {
            job.say(
                "이 지식은 이제 이 컴퓨터에만 둡니다. 나중에 고쳐도 클라우드로 보내지 않고, 내보내기 파일에도 넣지 않습니다.",
                "This knowledge now stays only on this computer. Hive does not send it to the cloud, also after you change it, and leaves it out of export files.",
            )
        } else {
            job.say(
                "이 지식은 이제부터 Hive가 클라우드로 보내지 않고 내보내기 파일에도 넣지 않습니다. 지금은 클라우드에 연결되어 있지 않아, 전에 보낸 사본은 클라우드에 남아 있을 수 있습니다.",
                "Hive does not send this knowledge to the cloud from now on and leaves it out of export files. No cloud is connected now, so a copy sent earlier may still be in the cloud.",
            )
        };
        let text = with_cloud_rest(job, text, &report);
        Ok(keep_result(&id, true, &text, report.changed_paths, &[]))
    })
}

fn keep_result(
    id: &str,
    kept: bool,
    text: &str,
    changed: Vec<String>,
    more: &[(&str, Value)],
) -> KnowledgeResult {
    let items = if changed.is_empty() {
        json!([])
    } else {
        json!([{ "target": id, "outcome": "done" }])
    };
    let mut data = json!({ "claim_id": id, "keep_here": kept, "items": items });
    for (name, value) in more {
        data[*name] = value.clone();
    }
    done(KEEP_HERE, "hive.cloud-keep-here", text, changed, data)
}

/// `--answer no`: what went, what still holds the claim and what may leave now.
fn unmark(
    job: &Job<'_>,
    store: &RagStore,
    id: &str,
    global: bool,
) -> Result<KnowledgeResult, WikiError> {
    let report = store.remove_keep_here(id)?;
    let ko = job.language == InterfaceLanguage::Ko;
    let holders = report.held_by.join(", ");
    let more = [
        ("held_by", json!(report.held_by)),
        ("older_marks_left", json!(report.left)),
        ("released", json!(report.freed)),
    ];
    if report.removed.is_empty() {
        let text = if holders.is_empty() {
            job.say(
                "이 지식에는 표시가 없고, 표시 때문에 남는 것도 아닙니다. 바뀐 것은 없습니다.",
                "This knowledge has no mark, and no mark keeps it here. Nothing changed.",
            )
            .to_owned()
        } else if ko {
            format!("이 지식에는 표시가 없습니다. 다음 지식의 표시가 이 컴퓨터에 남깁니다: {holders}. 바뀐 것은 없습니다.")
        } else {
            format!("This knowledge has no mark of its own. The marks of these keep it here: {holders}. Nothing changed.")
        };
        return Ok(keep_result(id, false, &text, Vec::new(), &more));
    }
    for removed in &report.removed {
        job.records.send_after_unmarking(removed)?;
    }
    let mut text = if !holders.is_empty() {
        if ko {
            format!("표시를 풀었지만 이 지식은 계속 이 컴퓨터에 남습니다. 다음 지식의 표시가 남깁니다: {holders}.")
        } else {
            format!("The mark is removed, but this knowledge still stays here. The marks of these keep it: {holders}.")
        }
    } else if !global {
        job.say(
            "표시를 풀었습니다. 이 시험판은 아직 프로젝트 지식을 클라우드로 보내지 않습니다.",
            "The mark is removed. This test version does not send project knowledge to the cloud yet.",
        )
        .to_owned()
    } else if job.records.connection().is_some() && stays_after_unmarking(job, store, id)? {
        job.say(
            "표시를 풀었습니다. 바뀌었거나 잊은 옛 지식이라 동기화 때 보낼 것이 없습니다.",
            "The mark is removed. This is old knowledge, changed or forgotten, and a sync has nothing of it to send.",
        )
        .to_owned()
    } else if job.records.connection().is_some() {
        job.say(
            "이 지식을 다음 동기화 때 클라우드로 보냅니다. 연결된 다른 컴퓨터에서도 보입니다.",
            "Hive sends this knowledge to the cloud with the next sync. Your other connected computers will see it.",
        )
        .to_owned()
    } else {
        job.say(
            "표시를 풀었습니다. 지금은 클라우드에 연결되어 있지 않아 보내지 않습니다.",
            "The mark is removed. No cloud is connected, so Hive sends nothing now.",
        )
        .to_owned()
    };
    let mut also = |korean: String, english: String| {
        text.push(' ');
        text.push_str(&if ko { korean } else { english });
    };
    let older = report.removed.len() - 1;
    if older > 0 {
        also(
            format!("이전 글의 표시도 풀었습니다: {older}개. 그 옛 글은 내보내기 파일에 들어갈 수 있고, 클라우드에도 올라갈 수 있습니다."),
            format!("Marks on earlier versions removed too: {older}. That old text can now go into export files and also to the cloud."),
        );
    }
    if !report.left.is_empty() {
        let left = report.left.join(", ");
        also(
            format!("다음 이전 글의 표시는 다른 지식을 남기고 있어 그대로 두었습니다: {left}."),
            format!(
                "Marks on earlier versions stay, because they keep other knowledge here: {left}."
            ),
        );
    }
    if !report.freed.is_empty() {
        let (count, freed) = (report.freed.len(), report.freed.join(", "));
        also(
            format!("이 표시가 함께 남기던 지식도 이제 이 컴퓨터 밖으로 나갈 수 있습니다: {count}개 ({freed})."),
            format!("Other knowledge this mark held can leave this computer now: {count} ({freed})."),
        );
    }
    let retired = report.freed_retired;
    if retired > 0 {
        also(
            format!("함께 남기던 옛 지식은 이제 내보내기 파일에 들어갈 수 있고, 클라우드에도 올라갈 수 있습니다: {retired}개."),
            format!("Old knowledge it held can now go into export files and also to the cloud: {retired}."),
        );
    }
    Ok(keep_result(id, false, &text, report.changed_paths, &more))
}

/// Whether the claim is old knowledge that the last gate of a sync does not let out.
fn stays_after_unmarking(job: &Job<'_>, store: &RagStore, id: &str) -> Result<bool, WikiError> {
    let claims = store.load_canonical_snapshot(1)?.claims;
    if !claims
        .iter()
        .any(|claim| claim.claim_id == id && is_retired(claim))
    {
        return Ok(false);
    }
    let name = format!("/Claims/{id}.md");
    Ok(
        crate::user_setup::operational_wiki_preferences(job.user_root)
            .ok()
            .and_then(|wiki| wiki.cloud)
            .and_then(|cloud| super::sync_run::preview(job, &cloud).ok())
            .is_some_and(|next| {
                !next
                    .uploads
                    .iter()
                    .any(|upload| upload.path.ends_with(&name))
            }),
    )
}

/// Add what of a marked claim's past the cloud has already.
fn with_cloud_rest(job: &Job<'_>, text: &str, report: &KeptHere) -> String {
    let mut text = text.to_owned();
    let count = report.older_in_cloud;
    if count > 0 {
        let rest = if job.language == InterfaceLanguage::Ko {
            format!("이전 글 {count}개는 이미 클라우드에 있어 거기에 남습니다.")
        } else {
            format!("Earlier versions already in the cloud stay there: {count}.")
        };
        text = format!("{text} {rest}");
    }
    if report.same_in_cloud {
        text.push(' ');
        text.push_str(job.say(
            "같은 글의 지식이 이미 클라우드에 있습니다.",
            "Knowledge with the same text is already in the cloud.",
        ));
    }
    text
}

/// The knowledge here was put back to an older state, so the last sync says nothing about it.
pub(crate) fn compare_again(user_root: &Path) {
    Records::new(user_root).compare_again();
}

/// Whether a cloud copy could be offered here (OV170-284): Hive keeps Markdown knowledge,
/// nothing is connected or being connected, and the user did not already say what the first
/// setup asks: a connection to another computer, or staying apart from it.
pub(crate) fn copy_possible(user_root: &Path) -> bool {
    let records = Records::new(user_root);
    !records.connected()
        && records.connecting().is_none()
        && matches!(records.join_answer(), None | Some(JoinAnswer::First))
        && crate::user_setup::operational_wiki_preferences(user_root).is_ok_and(|wiki| {
            wiki.enabled
                && wiki.backend == crate::user_setup::WikiBackend::Markdown
                && wiki.cloud.is_none()
        })
}

/// Whether the cloud copy this computer is connected to holds a value of the setting `key`, as
/// of the last sync. The user chose it on some computer (OV170-437). Reads only.
pub(crate) fn setting_shared(user_root: &Path, key: &str) -> bool {
    let records = Records::new(user_root);
    records.connected()
        && crate::user_setup::operational_wiki_preferences(user_root)
            .ok()
            .and_then(|wiki| wiki.cloud)
            .and_then(|cloud| records.settings(&cloud))
            .is_some_and(|state| state.holds(key))
}

/// The answer that setup still has to act on: the user wants the knowledge of another computer
/// and this one is not connected yet.
pub(crate) fn pending_join(user_root: &Path) -> Option<JoinAnswer> {
    let answer = join_answer(user_root).filter(|answer| answer.joins())?;
    let wiki = crate::user_setup::operational_wiki_preferences(user_root).ok()?;
    let usable = wiki.enabled && wiki.backend == crate::user_setup::WikiBackend::Markdown;
    (usable && wiki.cloud.is_none()).then_some(answer)
}
