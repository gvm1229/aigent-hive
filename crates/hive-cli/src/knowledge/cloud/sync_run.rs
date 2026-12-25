//! One synchronization: check the plan, receive, compare, write here, send (OV170-274).
//!
//! Every step can be repeated. A failure in the middle keeps what is done, and the next run
//! compares again.

use super::cost::{
    capacity, capacity_notice, judge_atlas_cluster, judge_neon_organization,
    judge_supabase_organization, read_command, sync_decision, sync_notice, CloudProvider,
    PlanJudgement, SupabasePage, SyncDecision, PROJECT_NAME,
};
use super::job::{question, Choice, Job, Stop};
use super::record::{AddressAnswer, Connection, PlanPage};
use super::store::{pull_all, push_all, CloudError, CloudProbe, CloudStore};
use crate::user_install::backup::location;
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_apply::{
    cloud_local_files, cloud_pull_from, sync_cloud_local, CloudSyncMode, CloudSyncOutcome,
    CloudSyncRequest,
};
use hive_wiki::cloud_sync::{CloudDecision, CloudItem, CloudPolicy, CloudState};
use hive_wiki::WikiError;
use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

/// Another computer can send between this one's receiving and sending; then it starts over.
const ROUNDS: usize = 3;
const PAUSE: Duration = Duration::from_secs(5);
/// A new entry on Atlas' list can need a minute until it works.
const ADDRESS_TRIES: usize = 13;

#[derive(Default)]
pub(super) struct SyncOptions {
    pub(super) address: Option<AddressAnswer>,
    pub(super) allow_mass_delete: bool,
}

#[derive(Debug, Default)]
pub(super) struct SyncReport {
    pub(super) sent: usize,
    pub(super) written: Vec<String>,
    pub(super) deleted: Vec<String>,
    /// Where the deleted files were copied first.
    pub(super) backups: Vec<String>,
    /// Paths changed on both sides; this computer keeps its own content.
    pub(super) conflicts: Vec<String>,
    pub(super) waiting: usize,
    pub(super) withheld: Vec<String>,
    pub(super) without_folder: usize,
    pub(super) notices: Vec<String>,
    /// The notices the automatic sync passes on, with a name that stays the same while the
    /// numbers in the text change.
    pub(super) problems: Vec<(&'static str, String)>,
    /// Open questions for the user.
    pub(super) questions: usize,
}

/// One synchronization, and what the user has to hear about it later.
pub(super) fn sync(
    job: &mut Job<'_>,
    connection: &mut Connection,
    cloud: &CloudWikiPreferences,
    options: &SyncOptions,
) -> Result<SyncReport, Stop> {
    let mut result = sync_once(job, connection, cloud, options);
    super::auto::remember(job, connection, cloud, &mut result);
    result
}

/// Changes here that the cloud does not have, compared without a connection.
pub(super) fn unsent(job: &Job<'_>, cloud: &CloudWikiPreferences) -> Result<usize, WikiError> {
    let state = job.records.state(cloud);
    let request = CloudSyncRequest {
        state: &state,
        pulled: &[],
        decisions: &BTreeMap::new(),
        policy: CloudPolicy {
            allow_mass_delete: true,
            ..CloudPolicy::default()
        },
    };
    sync_cloud_local(job.user_root, &request, CloudSyncMode::Preview)
        .map(|outcome| outcome.uploads.len())
}

fn sync_once(
    job: &mut Job<'_>,
    connection: &mut Connection,
    cloud: &CloudWikiPreferences,
    options: &SyncOptions,
) -> Result<SyncReport, Stop> {
    let provider = cloud.provider;
    let mut report = SyncReport::default();
    check_plan(job, connection, cloud, &mut report)?;
    if options.address == Some(AddressAnswer::Always) {
        connection.address = options.address;
        job.records.save_connection(connection)?;
    }
    let (mut store, probe) = open(job, connection, cloud, options)?;
    connection.used_bytes = Some(probe.database_bytes);
    let judgement = limit_judgement(connection);
    let room = capacity(&judgement, connection.used_bytes);
    if let Some(text) = capacity_notice(&judgement, &room, job.language) {
        let code = if room.uploads_allowed() {
            "hive.cloud-space-low"
        } else {
            "hive.cloud-space-used-up"
        };
        report.problems.push((code, text.clone()));
        report.notices.push(text);
    }

    let policy = CloudPolicy {
        allow_mass_delete: options.allow_mass_delete,
        ..CloudPolicy::default()
    };
    let problem = |job: &Job<'_>, error| job.cloud_problem(provider, error);
    let mut state = job.records.state(cloud);
    for _ in 0..ROUNDS {
        let since = cloud_pull_from(job.user_root, &state)?;
        let pulled = pull_all(store.as_mut(), since).map_err(|error| problem(job, error))?;
        let outcome = apply(job, &state, &pulled, policy, &BTreeMap::new(), &mut report)?;
        state = outcome.state;
        job.records.save_state(cloud, &state)?;
        report.withheld = outcome.withheld;
        report.without_folder = outcome.without_folder;
        report.waiting = outcome.uploads.len();
        if outcome.uploads.is_empty() || !room.uploads_allowed() {
            break;
        }
        let records = job.records.clone();
        let sent = push_all::<Sending>(store.as_mut(), &outcome.uploads, &mut state, |state| {
            records.save_state(cloud, state).map_err(Sending::Local)
        });
        let sent = match sent {
            Ok(sent) => sent,
            Err(Sending::Local(error)) => return Err(error.into()),
            Err(Sending::Cloud(error)) => {
                return Err(problem(job, error));
            }
        };
        report.sent += sent.stored;
        report.waiting = sent.conflicts.len();
        if sent.conflicts.is_empty() {
            break;
        }
        if pulled.is_empty() {
            // Nothing new explains the refusal, so the saved state is wrong.
            state.compare_all();
            job.records.save_state(cloud, &state)?;
        }
    }
    report.conflicts = state.conflicts.keys().cloned().collect();
    connection.waiting = report.waiting;
    connection.last_sync_on = Some(job.today.clone());
    job.records.save_connection(connection)?;
    Ok(report)
}

/// Sending fails in the cloud or while saving the progress here.
enum Sending {
    Cloud(CloudError),
    Local(WikiError),
}

impl From<CloudError> for Sending {
    fn from(error: CloudError) -> Self {
        Self::Cloud(error)
    }
}

/// Look the plan up once a day. A paid plan stops everything; a plan that cannot be read now
/// falls back to the last good check.
fn check_plan(
    job: &mut Job<'_>,
    connection: &mut Connection,
    cloud: &CloudWikiPreferences,
    report: &mut SyncReport,
) -> Result<(), Stop> {
    let today = job.today.clone();
    if connection.plan_allowed_on.as_deref() == Some(today.as_str()) {
        return Ok(());
    }
    // One lookup a day is enough while an earlier check still counts.
    let look_up = connection.plan_allowed_on.is_none()
        || connection.plan_checked_on.as_deref() != Some(today.as_str());
    let judgement = present_plan(job, connection, cloud, look_up)?;
    let decision = sync_decision(&judgement, connection.plan_allowed_on.as_deref(), &today);
    let notice = sync_notice(&judgement, &decision, job.language);
    connection.plan_checked_on = Some(today.clone());
    match decision {
        SyncDecision::Allowed => connection.plan_allowed_on = Some(today),
        SyncDecision::AllowedByEarlierCheck { .. } => {}
        // A paid answer also ends the time an earlier check would still allow.
        SyncDecision::Stopped(_) => connection.plan_allowed_on = None,
    }
    job.records.save_connection(connection)?;
    if !matches!(decision, SyncDecision::Stopped(_)) {
        if let Some(text) = notice {
            report
                .problems
                .push(("hive.cloud-plan-not-read", text.clone()));
            report.notices.push(text);
        }
        return Ok(());
    }
    let mut text = notice.unwrap_or_default();
    if cloud.provider == CloudProvider::Supabase {
        let command = job.connect_command(CloudProvider::Supabase, &[("--plan", "free")]);
        let hint = if job.language == InterfaceLanguage::Ko {
            format!("Supabase 조직 화면에서 Free Plan을 확인했다면 `{command}`를 실행하세요.")
        } else {
            format!("If the Supabase organization page shows Free Plan, run `{command}`.")
        };
        text = format!("{text}\n{hint}");
    }
    Err(Stop::Failed {
        code: "hive.cloud-sync-stopped",
        text,
    })
}

fn present_plan(
    job: &mut Job<'_>,
    connection: &Connection,
    cloud: &CloudWikiPreferences,
    look_up: bool,
) -> Result<PlanJudgement, Stop> {
    let provider = cloud.provider;
    let organization = connection.organization.clone().unwrap_or_default();
    let arguments: &[&str] = match provider {
        CloudProvider::Neon => &["orgs", "list", "--output", "json"],
        CloudProvider::Mongodb => &[
            "clusters",
            "describe",
            PROJECT_NAME,
            "--projectId",
            &cloud.target,
            "--output",
            "json",
        ],
        // Only the user can read this plan; the date of the last reading counts.
        CloudProvider::Supabase => {
            return Ok(judge_supabase_organization(
                SupabasePage::NotSeen,
                &organization,
            ))
        }
    };
    let output = if look_up {
        job.run(provider, read_command(provider, arguments))?.ok()
    } else {
        None
    };
    let text = output.as_ref().map_or("", |output| output.expose());
    Ok(if provider == CloudProvider::Neon {
        judge_neon_organization(text, &organization)
    } else {
        judge_atlas_cluster(text, &cloud.target)
    })
}

/// The plan whose size limit counts. An unread plan counts as the smallest one.
fn limit_judgement(connection: &Connection) -> PlanJudgement {
    match connection.provider {
        CloudProvider::Neon => judge_neon_organization("", ""),
        CloudProvider::Mongodb => judge_atlas_cluster("", ""),
        CloudProvider::Supabase => judge_supabase_organization(
            if connection.plan_page == Some(PlanPage::ProSpendCap) {
                SupabasePage::ProPlan { spend_cap_on: true }
            } else {
                SupabasePage::NotSeen
            },
            "",
        ),
    }
}

/// Connect and ask the database about itself. After an update the MongoDB program of the new
/// version is downloaded first; a changed internet address is added when the user agreed.
fn open(
    job: &mut Job<'_>,
    connection: &Connection,
    cloud: &CloudWikiPreferences,
    options: &SyncOptions,
) -> Result<(Box<dyn CloudStore>, CloudProbe), Stop> {
    let provider = cloud.provider;
    if provider == CloudProvider::Mongodb {
        job.world
            .mongodb_program()
            .map_err(|error| job.cloud_problem(provider, error))?;
    }
    let mut registered = false;
    for attempt in 0..ADDRESS_TRIES {
        if attempt > 0 {
            job.world.wait(PAUSE);
        }
        let name = job.key_name(provider, &cloud.target);
        let key = job.world.keys(connection.key_file).load(&name);
        let Some(key) = key.map_err(|error| job.key_problem(error))? else {
            return Err(key_missing(job, provider));
        };
        let mut store = job
            .world
            .open(provider, &cloud.target, key, &connection.computer_id)
            .map_err(|error| job.cloud_problem(provider, error))?;
        match store.probe().and_then(CloudProbe::ensure_supported) {
            Ok(probe) => return Ok((store, probe)),
            Err(CloudError::AddressNotAllowed) if !registered => {
                let answer = options.address.or_else(|| {
                    // "Only this place" was the answer for another place.
                    connection
                        .address
                        .filter(|answer| *answer == AddressAnswer::Always)
                });
                if !job.allow_address(&cloud.target, answer, "sync")? {
                    return Err(job.cloud_problem(provider, CloudError::AddressNotAllowed));
                }
                registered = true;
            }
            Err(CloudError::AddressNotAllowed) => {}
            Err(error) => return Err(job.cloud_problem(provider, error)),
        }
    }
    Err(job.cloud_problem(provider, CloudError::AddressNotAllowed))
}

fn key_missing(job: &Job<'_>, provider: CloudProvider) -> Stop {
    let command = job.connect_command(provider, &[]);
    let text = if job.language == InterfaceLanguage::Ko {
        format!("이 컴퓨터에 보관한 접속 정보가 없습니다. `{command}`로 다시 연결하세요. 이 컴퓨터의 지식은 그대로 쓸 수 있습니다.")
    } else {
        format!("The key is missing on this computer. Connect again with `{command}`. The knowledge on this computer keeps working.")
    };
    Stop::Next {
        code: "hive.cloud-key-missing",
        text,
        next: format!("Run `{command}` and follow its next step."),
        choices: Vec::new(),
    }
}

/// Write the received changes here. Files that will go away are copied to the backup folder
/// between the preview and the real run.
pub(super) fn apply(
    job: &Job<'_>,
    state: &CloudState,
    pulled: &[CloudItem],
    policy: CloudPolicy,
    decisions: &BTreeMap<String, CloudDecision>,
    report: &mut SyncReport,
) -> Result<CloudSyncOutcome, Stop> {
    let request = CloudSyncRequest {
        state,
        pulled,
        decisions,
        policy,
    };
    let preview = sync_cloud_local(job.user_root, &request, CloudSyncMode::Preview)?;
    if !preview.mass_delete && !preview.deleted.is_empty() {
        report.backups.push(back_up(job, &preview.deleted)?);
    }
    let outcome = if preview.mass_delete {
        preview
    } else {
        sync_cloud_local(job.user_root, &request, CloudSyncMode::Apply)?
    };
    if outcome.mass_delete {
        let text = job.say(
            "한꺼번에 많은 지식이 지워지게 되어 멈췄습니다. 지금까지 바뀐 것은 없습니다. 다른 컴퓨터에서 정말로 지식을 많이 지웠나요? 계속하면 지우기 전에 백업합니다.",
            "This would delete unusually much knowledge at once, so Hive stopped. Nothing changed. Did you really delete that much on another computer? If you go on, Hive makes a backup first.",
        );
        let choices = vec![
            Choice {
                label: job
                    .say(
                        "아니요, 그대로 두기(권장)",
                        "No, keep everything (recommended)",
                    )
                    .to_owned(),
                command: None,
            },
            Choice {
                label: job
                    .say("네, 백업한 뒤 지우기", "Yes, back up and delete")
                    .to_owned(),
                command: Some(job.command("sync", &[("--allow-mass-delete", "yes")])),
            },
        ];
        return Err(question(
            "hive.cloud-mass-delete-question",
            text.to_owned(),
            choices,
        ));
    }
    report.written.extend(outcome.written.iter().cloned());
    report.deleted.extend(outcome.deleted.iter().cloned());
    Ok(outcome)
}

pub(super) fn back_up(job: &Job<'_>, paths: &[String]) -> Result<String, WikiError> {
    let files = cloud_local_files(job.user_root, paths)?;
    if files.len() != paths.len() {
        return Err(WikiError::Conflict(
            "knowledge changed while the backup was prepared; run the command again".to_owned(),
        ));
    }
    let place = location::load_path(job.user_root).map_err(WikiError::Io)?;
    let folder = place.prepare(job.user_root).map_err(WikiError::Io)?;
    let day = hive_core::workspace::local_today();
    let mut number = 1;
    let name = loop {
        let name = format!("{day}-cloud-sync-{number}");
        if !folder.join(&name).exists() {
            break name;
        }
        number += 1;
    };
    let problem = |error: std::io::Error| WikiError::Io(format!("cannot back up: {error}"));
    for (path, bytes) in &files {
        let file = folder.join(&name).join(path);
        fs::create_dir_all(file.parent().unwrap_or(&folder)).map_err(problem)?;
        fs::write(&file, bytes).map_err(problem)?;
        if fs::read(&file).map_err(problem)? != *bytes {
            return Err(WikiError::Io(
                "the backup could not be verified; nothing was deleted".to_owned(),
            ));
        }
    }
    Ok(place.entry_text(&name))
}
