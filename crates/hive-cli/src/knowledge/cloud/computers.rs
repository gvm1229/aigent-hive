//! `hive knowledge cloud add-computer|remove-computer`: the computers that share one cloud copy
//! (OV170-281).
//!
//! Adding shows what to do on the other computer and holds nothing secret, so it can travel in
//! any message. Removing ends the access of exactly one computer: Neon and MongoDB know each
//! computer by its own database user. In Supabase every computer has the same key, because the
//! official CLI can only list keys, so there the user replaces the key.

use super::connect::{neon_owner, supabase_keys};
use super::cost::{atlas_user_removal_command, CloudProvider};
use super::credential::{role_name, Secret};
use super::job::{question, Choice, Job, Stop};
use super::official_cli;
use super::record::Connection;
use super::store::{CloudError, Computer};
use super::sync_run::{open, SyncOptions};
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use std::fmt::Write as _;

const REMOVE: &str = "remove-computer";

/// The system name the list of computers keeps. The name of the computer is never sent.
pub(super) const fn this_system() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

/// The name people see, such as "Windows computer 1".
pub(super) fn label(computer: &Computer, language: InterfaceLanguage) -> String {
    let system = match computer.os.as_str() {
        "windows" => "Windows ",
        "macos" => "macOS ",
        "linux" => "Linux ",
        _ => "",
    };
    let number = computer.number;
    match language {
        InterfaceLanguage::Ko => format!("{system}컴퓨터 {number}"),
        InterfaceLanguage::En if system.is_empty() => format!("Computer {number}"),
        InterfaceLanguage::En => format!("{system}computer {number}"),
    }
}

fn line(job: &Job<'_>, computer: &Computer, own: &str) -> String {
    let mut text = label(computer, job.language);
    if computer.computer_id == own {
        text.push_str(job.say("(이 컴퓨터)", " (this computer)"));
    }
    text.push_str(job.say(" · 마지막 동기화 ", " · last sync "));
    text.push_str(&computer.last_sync_on);
    text
}

/// The list for `status`: name, system and last sync of every computer.
pub(super) fn lines(job: &Job<'_>, computers: &[Computer], own: &str) -> Vec<String> {
    computers
        .iter()
        .map(|computer| format!("- {}", line(job, computer, own)))
        .collect()
}

/// The two commands for the other computer. They name the service and nothing else.
pub(super) fn guide(job: &Job<'_>, provider: CloudProvider) -> (String, [String; 2]) {
    let commands = [
        "npm install -g aigent-hive".to_owned(),
        format!("hive setup --join {}", provider.as_str()),
    ];
    let name = provider.name();
    let [install, join] = &commands;
    let text = if job.language == InterfaceLanguage::Ko {
        format!("다른 컴퓨터에서 할 일\n1. Hive 설치(이미 있으면 건너뜀): `{install}`\n2. 연결: `{join}`\n3. 안내가 나오면 이 컴퓨터와 같은 {name} 계정으로 로그인\n비밀번호나 key가 들어 있지 않으니 메모나 메신저로 보내도 됩니다.")
    } else {
        format!("On the other computer\n1. Install Hive, unless it is there already: `{install}`\n2. Connect: `{join}`\n3. When it asks, sign in to the same {name} account as on this computer\nThis holds no password or key, so you can send it in a note or message.")
    };
    (text, commands)
}

pub(super) struct Removal<'a> {
    pub(super) computer: Option<&'a str>,
    pub(super) confirm: Option<&'a str>,
    /// Supabase only: the user says that the old key is deleted.
    pub(super) key_replaced: bool,
}

pub(super) enum Removed {
    /// No other computer uses the copy.
    Nobody,
    Done {
        computer: Computer,
        left: Vec<Computer>,
    },
}

pub(super) fn remove(
    job: &mut Job<'_>,
    mut connection: Connection,
    cloud: &CloudWikiPreferences,
    wanted: &Removal<'_>,
) -> Result<Removed, Stop> {
    let provider = cloud.provider;
    let shared_key = provider == CloudProvider::Supabase;
    if wanted.computer == Some(connection.computer_id.as_str()) {
        return Err(Stop::Failed {
            code: "hive.cloud-computer-is-this-one",
            text: job
                .say(
                    "지금 쓰는 이 컴퓨터입니다. 이 컴퓨터의 연결은 `hive knowledge cloud disconnect`로 끊으세요.",
                    "This is the computer you are using. Disconnect it with `hive knowledge cloud disconnect`.",
                )
                .to_owned(),
        });
    }
    if let (true, true, Some(id)) = (shared_key, wanted.key_replaced, wanted.computer) {
        use_new_key(job, &mut connection, cloud, id)?;
    }
    let computers = present(job, &connection, cloud)?;
    let others: Vec<_> = computers
        .iter()
        .filter(|computer| computer.computer_id != connection.computer_id)
        .collect();
    let Some(id) = wanted.computer else {
        if others.is_empty() {
            return Ok(Removed::Nobody);
        }
        return Err(ask_which(job, &others, &connection.computer_id));
    };
    let Some(computer) = others.into_iter().find(|one| one.computer_id == id) else {
        return Err(Stop::Failed {
            code: "hive.cloud-computer-unknown",
            text: job
                .say(
                    "그 번호의 컴퓨터가 목록에 없습니다. 이미 뺐을 수 있습니다. `hive knowledge cloud remove-computer`로 목록을 다시 확인하세요.",
                    "No computer with that identifier is on the list. It may be removed already. See the list with `hive knowledge cloud remove-computer`.",
                )
                .to_owned(),
        });
    };
    if shared_key {
        if !wanted.key_replaced {
            return Err(ask_new_key(job, cloud, computer, false));
        }
    } else {
        let shown = format!("{}:{}:{id}", provider.as_str(), cloud.target);
        let digest = hive_core::sha256_digest(shown.as_bytes());
        let code = &digest.trim_start_matches("sha256:")[..12];
        if wanted.confirm != Some(code) {
            return Err(ask_removal(job, computer, code));
        }
    }
    match provider {
        CloudProvider::Neon => {
            // The owner drops the role and the list entry together and checks the result.
            let owner = neon_owner(job, &cloud.target)?;
            let done = job.world.neon_remove(&owner, id);
            done.map_err(|error| job.cloud_problem(provider, error))?;
        }
        CloudProvider::Mongodb => {
            remove_atlas_user(job, &cloud.target, id)?;
            forget(job, &connection, cloud, id)?;
        }
        CloudProvider::Supabase => {
            forget(job, &connection, cloud, id)?;
            // A later removal needs another new key.
            connection.key_replaced_for = None;
            job.records.save_connection(&connection)?;
        }
    }
    let computer = computer.clone();
    let mut left = computers;
    left.retain(|one| one.computer_id != id);
    job.records.save_computers(cloud, left.clone())?;
    Ok(Removed::Done { computer, left })
}

/// Ask the database, so a computer that joined a minute ago is on the list too.
fn present(
    job: &mut Job<'_>,
    connection: &Connection,
    cloud: &CloudWikiPreferences,
) -> Result<Vec<Computer>, Stop> {
    let (mut store, _) = open(job, connection, cloud, &SyncOptions::default())?;
    match store.seen(this_system(), &job.today) {
        Ok(computers) => {
            job.records.save_computers(cloud, computers.clone())?;
            Ok(computers)
        }
        // Tables from before the list: nobody can be on it.
        Err(CloudError::NotInstalled) => Ok(Vec::new()),
        Err(error) => Err(job.cloud_problem(cloud.provider, error)),
    }
}

fn forget(
    job: &mut Job<'_>,
    connection: &Connection,
    cloud: &CloudWikiPreferences,
    id: &str,
) -> Result<(), Stop> {
    let (mut store, _) = open(job, connection, cloud, &SyncOptions::default())?;
    let done = store.forget(id);
    done.map_err(|error| job.cloud_problem(cloud.provider, error))
}

fn ask_which(job: &Job<'_>, others: &[&Computer], own: &str) -> Stop {
    let command =
        |computer: &Computer| job.command(REMOVE, &[("--computer", computer.computer_id.as_str())]);
    // The one used longest ago is most likely the lost one. Four choices at most.
    let mut oldest = others.to_vec();
    oldest.sort_by(|left, right| left.last_sync_on.cmp(&right.last_sync_on));
    let mut choices: Vec<_> = oldest
        .iter()
        .take(3)
        .map(|computer| Choice {
            label: line(job, computer, own),
            command: Some(command(computer)),
        })
        .collect();
    choices.push(job.cancel());
    let mut text = job
        .say(
            "어느 컴퓨터의 접속을 막을까요? 고른 뒤 한 번 더 확인합니다. 지식은 지워지지 않습니다.",
            "Which computer should lose its access? Hive asks once more after your choice. No knowledge is deleted.",
        )
        .to_owned();
    for computer in oldest.iter().skip(3) {
        let _ = write!(
            text,
            "\n- {}: `{}`",
            line(job, computer, own),
            command(computer)
        );
    }
    question("hive.cloud-computer-question", text, choices)
}

fn ask_removal(job: &Job<'_>, computer: &Computer, code: &str) -> Stop {
    let name = label(computer, job.language);
    let last = &computer.last_sync_on;
    let text = if job.language == InterfaceLanguage::Ko {
        format!("{name}(마지막 동기화 {last})의 접속을 막을까요? 그 컴퓨터는 더는 지식을 받거나 올리지 못합니다. 이미 받아 둔 지식은 그 컴퓨터에 남고 Hive가 지울 수 없습니다. 클라우드의 지식과 다른 컴퓨터는 그대로입니다.")
    } else {
        format!("Block {name} (last sync {last})? It can no longer receive or send knowledge. What it received already stays on it; Hive cannot delete that. The knowledge in the cloud and every other computer stay as they are.")
    };
    let options = [
        ("--computer", computer.computer_id.as_str()),
        ("--confirm", code),
    ];
    let choices = vec![
        Choice {
            label: job.say("접속 막기", "Block it").to_owned(),
            command: Some(job.command(REMOVE, &options)),
        },
        job.cancel(),
    ];
    question("hive.cloud-removal-confirmation-needed", text, choices)
}

/// `still_works`: the user said the old key is gone, but Supabase accepts it.
fn ask_new_key(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    computer: &Computer,
    still_works: bool,
) -> Stop {
    let name = label(computer, job.language);
    let page = format!(
        "https://supabase.com/dashboard/project/{}/settings/api-keys",
        cloud.target
    );
    let mut text = String::new();
    if still_works {
        text.push_str(job.say(
            "옛 key가 아직 작동해서 아무 컴퓨터도 막지 않았습니다. 방금 삭제했다면 1분 뒤에 다시 확인하세요.\n",
            "The old key still works, so no computer is blocked yet. If you just deleted it, check again in a minute.\n",
        ));
    }
    let more = if job.language == InterfaceLanguage::Ko {
        format!("Supabase에서는 모든 컴퓨터가 같은 key를 써서 {name}만 막을 수 없습니다. key를 바꾸면 막을 수 있고, 그 일은 사용자만 할 수 있습니다.\n1. {page} 열기\n2. 새 secret key 만들기\n3. 옛 secret key 삭제\nkey는 Hive가 직접 읽으니 대화나 터미널에 붙여 넣지 마세요. 그 뒤 계속 쓸 다른 컴퓨터마다 `hive setup --join supabase`를 한 번 실행하세요. 지식은 그대로입니다.")
    } else {
        format!("In Supabase every computer has the same key, so {name} cannot be blocked alone. Replacing the key blocks it, and only you can do that.\n1. Open {page}\n2. Create a new secret key\n3. Delete the old secret key\nHive reads the key itself, so never paste it into the chat or a terminal. Then run `hive setup --join supabase` once on every other computer you keep. The knowledge stays.")
    };
    text.push_str(&more);
    let options = [
        ("--computer", computer.computer_id.as_str()),
        ("--key-replaced", "yes"),
    ];
    let choices = vec![
        Choice {
            label: job
                .say(
                    "새 key를 만들고 옛 key를 삭제함",
                    "I created a new key and deleted the old one",
                )
                .to_owned(),
            command: Some(job.command(REMOVE, &options)),
        },
        job.cancel(),
    ];
    let code = if still_works {
        "hive.cloud-old-key-still-works"
    } else {
        "hive.cloud-key-replacement-needed"
    };
    question(code, text, choices)
}

/// Check that the old key is really refused, then keep the new one. Only the answer of the
/// service counts, so a key that was not deleted never passes as a removed computer.
fn use_new_key(
    job: &mut Job<'_>,
    connection: &mut Connection,
    cloud: &CloudWikiPreferences,
    id: &str,
) -> Result<(), Stop> {
    let provider = cloud.provider;
    if connection.key_replaced_for.as_deref() == Some(id) {
        // An earlier run got this far; only the list entry is left.
        return Ok(());
    }
    let name = job.key_name(provider, &cloud.target);
    let stored = job.world.keys(connection.key_file).load(&name);
    if let Some(old) = stored.map_err(|error| job.key_problem(provider, error))? {
        if accepted(job, connection, cloud, &old)? {
            let list = job.records.computers(cloud);
            return match list.iter().find(|one| one.computer_id == id) {
                // This computer took the new key by connecting again, and the other one was
                // not seen since.
                Some(computer)
                    if connection
                        .key_changed_on
                        .as_ref()
                        .is_some_and(|day| computer.last_sync_on < *day) =>
                {
                    Ok(())
                }
                Some(computer) => Err(ask_new_key(job, cloud, computer, true)),
                None => Err(job.cloud_problem(provider, CloudError::InvalidResponse)),
            };
        }
    }
    let output = supabase_keys(job, &cloud.target)?;
    for key in official_cli::words(&output, "sb_secret_") {
        if accepted(job, connection, cloud, &key)? {
            // Written first: without the new key the next run asks to connect again, which
            // brings it here, and then goes on.
            connection.key_replaced_for = Some(id.to_owned());
            job.records.save_connection(connection)?;
            let kept = job.world.keys(connection.key_file).save(&name, &key);
            return kept.map_err(|error| job.key_problem(provider, error));
        }
    }
    Err(job.cloud_problem(provider, CloudError::Unauthorized))
}

fn accepted(
    job: &mut Job<'_>,
    connection: &Connection,
    cloud: &CloudWikiPreferences,
    key: &Secret,
) -> Result<bool, Stop> {
    let key = Secret::new(key.expose().to_owned());
    let opened = job
        .world
        .open(cloud.provider, &cloud.target, key, &connection.computer_id);
    match opened.and_then(|mut store| store.probe()) {
        Ok(_) => Ok(true),
        Err(CloudError::Unauthorized) => Ok(false),
        Err(error) => Err(job.cloud_problem(cloud.provider, error)),
    }
}

/// Delete the database user of one computer and read the list again: only a user that is gone
/// counts as removed.
pub(super) fn remove_atlas_user(job: &mut Job<'_>, project: &str, id: &str) -> Result<(), Stop> {
    let provider = CloudProvider::Mongodb;
    let user = role_name(id).map_err(|error| job.cloud_problem(provider, error))?;
    if !atlas_user_exists(job, project, &user)? {
        return Ok(());
    }
    // The list below tells whether it worked.
    let _ = job.run(provider, atlas_user_removal_command(project, &user, true))?;
    if atlas_user_exists(job, project, &user)? {
        return Err(Stop::Failed {
            code: "hive.cloud-removal-failed",
            text: job
                .say(
                    "그 컴퓨터의 접속을 막지 못했습니다. MongoDB 프로젝트의 주인 계정으로 로그인했는지 확인하고 다시 실행하세요. 바뀐 것은 없습니다.",
                    "Hive could not block that computer. Check that you signed in as an owner of the MongoDB project, then try again. Nothing changed.",
                )
                .to_owned(),
        });
    }
    Ok(())
}

fn atlas_user_exists(job: &mut Job<'_>, project: &str, user: &str) -> Result<bool, Stop> {
    let provider = CloudProvider::Mongodb;
    let output = job.read(
        provider,
        &[
            "dbusers",
            "list",
            "--projectId",
            project,
            "--limit",
            "500",
            "--output",
            "json",
        ],
    )?;
    official_cli::database_users(&output)
        .map(|users| users.iter().any(|one| one == user))
        .ok_or_else(|| job.cloud_problem(provider, CloudError::InvalidResponse))
}
