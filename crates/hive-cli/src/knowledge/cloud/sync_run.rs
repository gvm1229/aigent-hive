//! One synchronization: check the plan, receive, compare, write here, send (OV170-274).
//!
//! Every step can be repeated. A failure in the middle keeps what is done, and the next run
//! compares again.

use super::computers::this_system;
use super::cost::{
    capacity, capacity_notice, judge_atlas_cluster, judge_neon_organization,
    judge_supabase_organization, read_command, sync_decision, sync_notice, CloudProvider,
    PlanJudgement, SupabasePage, SyncDecision, PROJECT_NAME,
};
use super::job::{question, AddressFor, Choice, Job, Stop};
use super::local_only::{kept, replaced_by_cloud};
use super::record::{cloud_mark, AddressAnswer, Connection, MergeAnswer, PlanPage};
use super::same_project;
use super::settings;
use super::store::{pull_all, push_all, CloudError, CloudProbe, CloudStore};
use crate::user_install::backup::location;
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_apply::{
    cloud_local_files, cloud_pull_from, cloud_waiting_ended, sync_cloud_local, CloudSyncMode,
    CloudSyncOutcome, CloudSyncRequest, CloudUpload,
};
use hive_wiki::cloud_sync::{CloudDecision, CloudItem, CloudPolicy, CloudState};
use hive_wiki::collection::USER_ROOT_COLLECTION_ID;
use hive_wiki::project_link::CloudProjects;
use hive_wiki::WikiError;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::time::Duration;

/// Another computer can send between this one's receiving and sending; then it starts over.
const ROUNDS: usize = 3;
const PAUSE: Duration = Duration::from_secs(5);
/// A new entry on Atlas' list can need a minute until it works.
const ADDRESS_TRIES: usize = 13;

/// The user's answer for knowledge that only this computer has.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum LocalOnly {
    Upload,
    /// It stays here and is not sent later either.
    Keep,
    /// Back it up, then delete it here.
    Delete,
}

#[derive(Default)]
pub(super) struct SyncOptions {
    pub(super) local_only: Option<LocalOnly>,
    pub(super) address: Option<AddressAnswer>,
    pub(super) allow_mass_delete: bool,
}

#[derive(Debug, Default)]
pub(super) struct SyncReport {
    pub(super) sent: usize,
    pub(super) written: Vec<String>,
    pub(super) deleted: Vec<String>,
    /// Paths only this computer has, kept back for the user's answer or because of it.
    pub(super) held: Vec<String>,
    /// Where the deleted and replaced files were copied first.
    pub(super) backups: Vec<String>,
    /// Paths changed on both sides; this computer keeps its own content.
    pub(super) conflicts: Vec<String>,
    pub(super) waiting: usize,
    pub(super) withheld: Vec<String>,
    /// Projects whose record in the cloud cannot be read.
    pub(super) damaged: BTreeSet<String>,
    pub(super) without_folder: usize,
    pub(super) notices: Vec<String>,
    /// The notices the automatic sync passes on, with a name that stays the same while the
    /// numbers in the text change.
    pub(super) problems: Vec<(&'static str, String)>,
    /// Open questions for the user.
    pub(super) questions: usize,
    /// Settings that went up (OV170-283).
    pub(super) settings_sent: usize,
    /// Settings another computer changed, which wait for the user.
    pub(super) settings_waiting: usize,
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
        projects: &CloudProjects::default(),
        complete: false,
    };
    sync_cloud_local(job.user_root, &request, CloudSyncMode::Preview)
        .map(|outcome| outcome.uploads.len())
}

#[allow(clippy::too_many_lines)] // One run from the plan check to the list of computers.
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

    let problem = |job: &Job<'_>, error| job.cloud_problem(provider, error);
    let mut state = job.records.state(cloud);
    if probe.last_version == 0 {
        connection.merge = None;
    } else if connection.merge.is_none()
        && connection.last_sync_on.is_none()
        && state.base.is_empty()
    {
        // This computer meets knowledge it never saw. What only it has may be deleted
        // elsewhere already, so nothing goes up before the user looked at it.
        connection.merge = Some(MergeAnswer::OneByOne);
    }
    // Saved first: a run that ends early must not forget the answer.
    job.records.save_connection(connection)?;
    let policy = CloudPolicy {
        prefer_cloud: connection.merge == Some(MergeAnswer::Cloud),
        hold_local_only: connection.merge.is_some(),
        // Deleting these is the user's own answer.
        allow_mass_delete: options.allow_mass_delete
            || options.local_only == Some(LocalOnly::Delete),
    };
    let decision = match options.local_only {
        Some(LocalOnly::Upload) => Some(CloudDecision::KeepLocal),
        Some(LocalOnly::Delete) => Some(CloudDecision::UseCloud),
        Some(LocalOnly::Keep) | None => None,
    };
    let mut decisions = BTreeMap::new();
    if let Some(decision) = decision {
        let answered: Vec<_> = if decision == CloudDecision::UseCloud {
            // Deleting is the answer only for what the question showed.
            kept(job.user_root, &state)?
        } else {
            let topics = replaced_by_cloud(job.user_root, &state)?;
            let held = state.held.iter().filter(|path| !topics.contains(path));
            held.cloned().collect()
        };
        decisions.extend(answered.into_iter().map(|path| (path, decision)));
    }
    // A connection from before the settings were shared, or a lost record: look at everything once.
    let known = job.records.settings(cloud);
    let mut reread = known.as_ref().is_none_or(|known| known.reread);
    let mut shared = known.unwrap_or_default();
    let mut here = same_project::prepare(job, cloud, &connection.computer_id, &state)?;
    // Connecting projects changes what there is to compare, so it adds one round.
    // So does a project that became certain.
    let mut connected = false;
    for _ in 0..ROUNDS + 3 {
        let since = if reread {
            0
        } else {
            cloud_pull_from(job.user_root, &state)?
        };
        let mut pulled = pull_all(store.as_mut(), since).map_err(|error| problem(job, error))?;
        reread = false;
        let settings_version = shared.receive(&mut pulled);
        job.records.save_settings(cloud, &shared)?;
        let changes = Pulled {
            items: &pulled,
            complete: since == 0,
            projects: &here.projects,
        };
        let mut outcome = apply(
            job,
            cloud,
            &state,
            &changes,
            policy,
            &decisions,
            &mut report,
        )?;
        let mut received = std::mem::take(&mut outcome.received);
        if policy.prefer_cloud {
            let old = replaced_by_cloud(job.user_root, &outcome.state)?;
            if !old.is_empty() {
                let use_cloud = old.into_iter().map(|path| (path, CloudDecision::UseCloud));
                let use_cloud = use_cloud.collect();
                let answered = CloudPolicy {
                    allow_mass_delete: true,
                    ..policy
                };
                let state = outcome.state;
                let nothing = Pulled {
                    items: &[],
                    complete: false,
                    projects: &here.projects,
                };
                outcome = apply(
                    job,
                    cloud,
                    &state,
                    &nothing,
                    answered,
                    &use_cloud,
                    &mut report,
                )?;
                received.append(&mut outcome.received);
            }
        }
        state = outcome.state;
        state.last_version = state.last_version.max(settings_version.unwrap_or(0));
        job.records.save_state(cloud, &state)?;
        here.note_seen(job, cloud, &state)?;
        if here.merge_twins(job, &received)? {
            continue;
        }
        let moved = !connected && {
            connected = true;
            same_project::connect(job, cloud, &mut state, &mut here, &mut report)?
        };
        if moved || cloud_waiting_ended(job.user_root, &state)? {
            state.compare_all();
            job.records.save_state(cloud, &state)?;
            continue;
        }
        report.damaged = outcome.damaged;
        report.withheld = outcome.withheld;
        report.without_folder = outcome.without_folder;
        report.waiting = outcome.uploads.len();
        if outcome.uploads.is_empty() || !room.uploads_allowed() {
            break;
        }
        let records = job.records.clone();
        let mut push = |uploads: &[CloudUpload]| {
            let sent = push_all::<Sending>(store.as_mut(), uploads, &mut state, |state| {
                records.save_state(cloud, state).map_err(Sending::Local)
            });
            sent.map_err(|error| match error {
                Sending::Local(error) => Stop::from(error),
                Sending::Cloud(error) => problem(job, error),
            })
        };
        // Knowledge follows only after the cloud agreed on whose project it is.
        let (records_first, files): (Vec<_>, Vec<_>) = outcome
            .uploads
            .into_iter()
            .partition(CloudUpload::is_record);
        let first = push(&records_first)?;
        let open = |upload: &CloudUpload| {
            let same = |other: &&CloudUpload| other.collection_id == upload.collection_id;
            records_first
                .iter()
                .find(same)
                .is_some_and(|record| first.conflicts.contains(&record.path))
        };
        let (held_back, files): (Vec<_>, Vec<_>) = files.into_iter().partition(open);
        let sent = push(&files)?;
        report.sent += first.stored + sent.stored;
        report.waiting = first.conflicts.len() + sent.conflicts.len() + held_back.len();
        if report.waiting == 0 {
            break;
        }
        if pulled.is_empty() {
            // Nothing new explains the refusal, so the saved state is wrong.
            state.compare_all();
            job.records.save_state(cloud, &state)?;
        }
    }
    same_project::note_damaged(job, &mut report)?;
    let may_send = room.uploads_allowed();
    settings::exchange(job, store.as_mut(), cloud, shared, may_send, &mut report)?;
    report.conflicts = state.conflicts.keys().cloned().collect();
    note_local_only(job, connection, &state, options, &mut report)?;
    connection.waiting = report.waiting;
    connection.last_sync_on = Some(job.today.clone());
    connection.merge = None;
    job.records.save_connection(connection)?;
    // The knowledge is safe already, so a list that cannot be read now is no failure.
    if let Ok(computers) = store.seen(this_system(), &job.today) {
        job.records.save_computers(cloud, computers)?;
    }
    Ok(report)
}

/// Name what only this computer has, and whether the user still has to decide about it.
fn note_local_only(
    job: &Job<'_>,
    connection: &mut Connection,
    state: &CloudState,
    options: &SyncOptions,
    report: &mut SyncReport,
) -> Result<(), WikiError> {
    report.held = kept(job.user_root, state)?;
    if options.local_only.is_some() {
        connection.local_only_open = false;
    } else if connection.merge.is_some() {
        connection.local_only_open = true;
    }
    connection.local_only_open &= !report.held.is_empty();
    if connection.local_only_open {
        // A sync in the background cannot ask, so the next session passes this on.
        let command = job.command("sync", &[]);
        let count = report.held.len();
        let text = if job.language == InterfaceLanguage::Ko {
            format!("이 컴퓨터에만 있는 Hive 지식 {count}개를 올릴지 아직 정하지 않았습니다. `{command}`를 실행해 고르세요.")
        } else {
            format!("Whether to send {count} pieces of Hive knowledge only this computer has is still open. Run `{command}` to choose.")
        };
        report
            .problems
            .push(("hive.cloud-local-only-question", text));
    }
    Ok(())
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
pub(super) fn open(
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
        let Some(key) = key.map_err(|error| job.key_problem(provider, error))? else {
            return Err(key_missing(job, provider));
        };
        let mut store = job
            .world
            .open(provider, &cloud.target, key, &connection.computer_id)
            .map_err(|error| match error {
                // Nothing was sent yet, so this is about the form of the stored key.
                CloudError::InvalidTarget | CloudError::Unauthorized => job.key_damaged(provider),
                error => job.cloud_problem(provider, error),
            })?;
        match store.probe().and_then(CloudProbe::ensure_supported) {
            Ok(probe) => return Ok((store, probe)),
            Err(CloudError::AddressNotAllowed) if !registered => {
                let answer = options.address.or_else(|| {
                    // "Only this place" was the answer for another place.
                    connection
                        .address
                        .filter(|answer| *answer == AddressAnswer::Always)
                });
                if !job.allow_address(&cloud.target, answer, AddressFor::Sync)? {
                    return Err(job.cloud_problem(provider, CloudError::AddressNotAllowed));
                }
                registered = true;
            }
            Err(CloudError::AddressNotAllowed) => {}
            Err(error) => {
                let error = job.named(connection, &cloud.target, error);
                return Err(job.cloud_problem(provider, error));
            }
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

/// Cloud changes, and what this computer knows about its own projects.
pub(super) struct Pulled<'a> {
    pub(super) items: &'a [CloudItem],
    /// Everything the cloud has, not only the latest changes.
    pub(super) complete: bool,
    pub(super) projects: &'a CloudProjects,
}

/// Write the received changes here. Files that will go away, and files that differ and follow
/// the cloud in a first sync, are copied to the backup folder between the preview and the real
/// run.
pub(super) fn apply(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    state: &CloudState,
    pulled: &Pulled<'_>,
    policy: CloudPolicy,
    decisions: &BTreeMap<String, CloudDecision>,
    report: &mut SyncReport,
) -> Result<CloudSyncOutcome, Stop> {
    let request = CloudSyncRequest {
        state,
        pulled: pulled.items,
        decisions,
        policy,
        projects: pulled.projects,
        complete: pulled.complete,
    };
    let preview = sync_cloud_local(job.user_root, &request, CloudSyncMode::Preview)?;
    let mut leaving = preview.deleted.clone();
    if policy.prefer_cloud {
        let replaced = cloud_local_files(job.user_root, &preview.written)?;
        leaving.extend(replaced.into_keys());
    }
    if !preview.mass_delete && !leaving.is_empty() {
        report.backups.push(back_up(job, &leaving)?);
    }
    if !preview.mass_delete {
        // Before the files: a run that ends in between must not leave a claim of another computer
        // that looks like one of this computer. That holds also for a claim both changed.
        let claims = preview
            .written
            .iter()
            .filter_map(|path| project_claim(path));
        let claims = claims.map(|(_, claim)| claim);
        job.records.note_received(&cloud_mark(cloud), claims)?;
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

/// Collection and identifier of a project's claim in a portable path.
pub(super) fn project_claim(path: &str) -> Option<(&str, &str)> {
    let (folder, file) = path.split_once("/Claims/")?;
    let collection = folder.rsplit('/').next()?;
    let claim = file.strip_suffix(".md")?;
    (collection != USER_ROOT_COLLECTION_ID).then_some((collection, claim))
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
