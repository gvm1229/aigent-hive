//! `hive knowledge cloud connect`: one call does everything that needs no one, then stops at
//! the next thing the user or agent must do (OV170-274). Running it again goes on from there.
//!
//! Before the user confirmed the screen this only reads. Everything it creates comes from the
//! commands of `cost`, which refuse a plan that is not free.

use super::computers::remove_atlas_user;
use super::cost::{
    atlas_project_command, atlas_user_command, creation_command, creation_notice,
    judge_atlas_cluster, judge_atlas_project, judge_neon_organization, judge_supabase_organization,
    read_command, supabase_install_command, sync_decision, sync_notice, CloudProvider,
    PlanJudgement, PlanVerdict, SupabasePage, SyncDecision, PROJECT_NAME,
};
use super::credential::{new_password, role_name, CredentialError, Secret};
use super::job::{project_list, question, AddressFor, Choice, Job, Stop};
use super::join;
use super::mongodb::computer_address;
use super::mongodb_access::address_service_notice;
use super::official_cli::{self, CliFailure, CliSource, Listed};
use super::record::{AddressAnswer, Connection, MergeAnswer, PlanPage};
use super::store::{CloudContents, CloudError, CLOUD_SCHEMA_VERSION};
use crate::user_setup::{set_cloud_wiki, CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_apply::{sync_cloud_local, CloudSyncMode, CloudSyncRequest};
use hive_wiki::cloud_sync::{CloudPolicy, CloudState};
use hive_wiki::WikiError;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::time::Duration;

const SUPABASE_ORGANIZATIONS: &str = "https://supabase.com/dashboard/organizations";
/// Supabase Free keeps at most two projects running.
const SUPABASE_FREE_PROJECTS: usize = 2;
const PAUSE: Duration = Duration::from_secs(5);
/// New projects were ready within 20 seconds in the real tests.
const READY_TRIES: usize = 18;

pub(super) struct ConnectOptions {
    pub(super) provider: CloudProvider,
    /// Use the copy of another computer. Nothing is created when there is none.
    pub(super) join: bool,
    pub(super) merge: Option<MergeAnswer>,
    pub(super) organization: Option<String>,
    pub(super) project: Option<String>,
    pub(super) region: Option<String>,
    pub(super) plan: Option<PlanPage>,
    pub(super) address: Option<AddressAnswer>,
    pub(super) key_file: bool,
    /// Supabase only: the user reset the database password on the website.
    pub(super) password_changed: bool,
    pub(super) confirm: Option<String>,
}

/// A finished connection, and the settings files that changed.
pub(super) struct Connected {
    pub(super) connection: Connection,
    pub(super) cloud: CloudWikiPreferences,
    pub(super) changed_paths: Vec<String>,
    /// This run made the connection; it was not there before.
    pub(super) new: bool,
}

pub(super) fn connect(job: &mut Job<'_>, options: &ConnectOptions) -> Result<Connected, Stop> {
    let saved = job.saved()?;
    if let Some(connected) = already_connected(job, options, saved.as_ref())? {
        return Ok(connected);
    }
    let provider = options.provider;
    let mut draft = match job.records.connecting() {
        Some(draft) if draft.provider == provider => draft,
        // The same computer comes back, for example after its key was refused: it keeps its
        // identifier and the user's answers, but the first-sync question is over.
        _ => match job.records.connection() {
            Some(known) if known.provider == provider => known,
            _ => Connection::new(provider)?,
        },
    };
    if options.organization.is_some() && options.organization != draft.organization {
        draft.organization.clone_from(&options.organization);
        forget_place(&mut draft);
    }
    if options.region.is_some() && options.region != draft.region {
        draft.region.clone_from(&options.region);
        draft.confirmed = false;
    }
    draft.key_file |= options.key_file;
    draft.password_was_visible &= !options.password_changed;
    draft.address = options.address.or(draft.address);
    draft.merge = options.merge.or(draft.merge);

    if job.world.cli(provider) == CliSource::Missing {
        return Err(job.install_cli(provider));
    }
    let mut contents = None;
    if options.join && !(draft.confirmed && draft.project.is_some()) {
        contents = join::locate(job, &mut draft, options)?;
    }
    let organization = choose_organization(job, &mut draft)?;
    choose_project(job, &mut draft, options)?;
    if options.join && draft.project.is_none() {
        return Err(join::not_found(job, provider, &[], 0));
    }
    job.records.save_connecting(&draft)?;
    let judgement = judge(job, &draft, &organization, options)?;
    if let Some(judgement) = &judgement {
        refuse_costs(job, &draft, judgement)?;
        draft.plan_page = options.plan.or(draft.plan_page);
    }
    confirm(
        job,
        &mut draft,
        &organization,
        options,
        saved.as_ref(),
        judgement.is_some(),
        contents.as_ref(),
    )?;
    let judgement = judgement.expect("the confirmation screen asks for a missing plan");
    if options.join && draft.merge.is_none() {
        let target = draft.project.clone().unwrap_or_default();
        let place = CloudWikiPreferences { provider, target };
        // Project knowledge stays here, so there is nothing to combine for it.
        let Counts { global, .. } = counts(job)?;
        if global > 0 && job.records.state(&place).base.is_empty() {
            return Err(join::ask_merge(job, provider, global));
        }
    }
    check_key_store(job, &mut draft)?;
    if provider == CloudProvider::Mongodb {
        // Before anything is created: without this program the database would be useless.
        job.world
            .mongodb_program()
            .map_err(|error| job.cloud_problem(provider, error))?;
    }
    if draft.project.is_none() {
        create_project(job, &mut draft, &judgement)?;
    }
    let target = draft.project.clone().expect("the project is known now");
    let key = match provider {
        CloudProvider::Neon => open_neon(job, &draft, &target, options.join)?,
        CloudProvider::Supabase => open_supabase(job, &mut draft, &target, options.join)?,
        CloudProvider::Mongodb => open_mongodb(job, &draft, &target, options.join)?,
    };
    finish(job, draft, target, &key, saved)
}

pub(super) fn forget_place(draft: &mut Connection) {
    draft.region = None;
    draft.project = None;
    draft.own_project = false;
    draft.confirmed = false;
    draft.plan_page = None;
}

/// Nothing to create when this service is connected and its key is here. A damaged key counts as
/// a missing one: connecting makes another. A new reading of the Supabase plan is saved, because
/// its CLI cannot tell the plan.
fn already_connected(
    job: &mut Job<'_>,
    options: &ConnectOptions,
    saved: Option<&CloudWikiPreferences>,
) -> Result<Option<Connected>, Stop> {
    let Some(cloud) = saved.filter(|cloud| cloud.provider == options.provider) else {
        return Ok(None);
    };
    let Some(mut connection) = job.records.connection().filter(|known| known.is_for(cloud)) else {
        return Ok(None);
    };
    let elsewhere =
        |wanted: &Option<String>, known: &Option<String>| wanted.is_some() && wanted != known;
    if elsewhere(&options.organization, &connection.organization)
        || elsewhere(&options.project, &connection.project)
    {
        return Ok(None);
    }
    let name = job.key_name(cloud.provider, &cloud.target);
    let key = job.world.keys(connection.key_file).load(&name);
    let key = match key {
        Ok(Some(key)) => key,
        Ok(None) | Err(CredentialError::Invalid) => return Ok(None),
        Err(error) => return Err(job.key_problem(cloud.provider, error)),
    };
    let computer = connection.computer_id.clone();
    let opened = job
        .world
        .open(cloud.provider, &cloud.target, key, &computer);
    let problem = match opened {
        // Refused before anything was sent: the stored key does not have the form of a key.
        Err(CloudError::InvalidTarget | CloudError::Unauthorized) => return Ok(None),
        opened => opened.and_then(|mut store| store.probe()).err(),
    };
    let problem = problem.map(|error| job.named(&connection, &cloud.target, error));
    if problem == Some(CloudError::ProjectGone) {
        // The user is here now, so go on as if nothing was connected: a new screen, a new project.
        return Ok(None);
    }
    if problem == Some(CloudError::Unauthorized) {
        // Another computer removed this one or replaced the shared key. The user is here now
        // and signs in to the account, so this computer may get access again. Every other
        // problem is for the sync that follows.
        if cloud.provider == CloudProvider::Supabase {
            connection.key_changed_on = Some(job.today.clone());
        }
        job.records.save_connection(&connection)?;
        return Ok(None);
    }
    if let (CloudProvider::Supabase, Some(page)) = (cloud.provider, options.plan) {
        let organization = connection.organization.clone().unwrap_or_default();
        let judgement = judge_supabase_organization(supabase_page(page), &organization);
        connection.plan_checked_on = Some(job.today.clone());
        let decision = sync_decision(&judgement, None, &job.today);
        connection.plan_allowed_on = (decision == SyncDecision::Allowed).then(|| job.today.clone());
        connection.plan_page = Some(page);
        job.records.save_connection(&connection)?;
        if let Some(text) = sync_notice(&judgement, &decision, job.language) {
            return Err(Stop::Failed {
                code: "hive.cloud-not-free",
                text,
            });
        }
    }
    connection.password_was_visible &= !options.password_changed;
    connection.address = options.address.or(connection.address);
    job.records.save_connection(&connection)?;
    Ok(Some(Connected {
        connection,
        cloud: cloud.clone(),
        changed_paths: Vec::new(),
        new: false,
    }))
}

/// What the lists of a service say about the chosen organization.
struct Organization {
    id: String,
    name: String,
    /// The whole list, from which `cost` reads the Neon plan.
    output: Secret,
}

/// Every organization of the signed-in account.
pub(super) fn organizations(
    job: &mut Job<'_>,
    provider: CloudProvider,
) -> Result<(Secret, Vec<Listed>), Stop> {
    let arguments: &[&str] = match provider {
        CloudProvider::Neon => &["orgs", "list", "--output", "json"],
        CloudProvider::Mongodb => &["organizations", "list", "--output", "json"],
        CloudProvider::Supabase => &["orgs", "list", "--output-format", "json"],
    };
    job.read_list(provider, arguments)
}

fn choose_organization(job: &mut Job<'_>, draft: &mut Connection) -> Result<Organization, Stop> {
    let provider = draft.provider;
    let (output, list) = organizations(job, provider)?;
    let chosen = match (&draft.organization, list.as_slice()) {
        (Some(id), _) if list.iter().any(|entry| entry.id == *id) => {
            list.iter().find(|entry| entry.id == *id)
        }
        (None, [only]) => Some(only),
        _ => None,
    };
    if let Some(entry) = chosen {
        draft.organization = Some(entry.id.clone());
        return Ok(Organization {
            id: entry.id.clone(),
            name: shown(entry),
            output,
        });
    }
    // The remembered organization is gone, for example after signing in to another account.
    draft.organization = None;
    forget_place(draft);
    job.records.save_connecting(draft)?;
    let name = provider.name();
    let ko = job.language == InterfaceLanguage::Ko;
    if list.is_empty() {
        return Err(Stop::Next {
            code: "hive.cloud-organization-missing",
            text: if ko {
                format!("{name} 계정에 조직이 없습니다. {name} 웹 화면에서 무료 조직을 하나 만든 뒤 다시 실행하세요.")
            } else {
                format!("Your {name} account has no organization. Create a free one on the {name} website, then try again.")
            },
            next: "Ask the user to create a free organization on the website of the service, then run the same hive command again.".to_owned(),
            choices: Vec::new(),
        });
    }
    let mut choices: Vec<_> = list
        .iter()
        .map(|entry| {
            let plan = (provider == CloudProvider::Neon)
                .then(|| judge_neon_organization(output.expose(), &entry.id).verdict())
                .map_or("", |verdict| match verdict {
                    PlanVerdict::Free => job.say(" · 무료", " · free"),
                    PlanVerdict::Paid => job.say(" · 유료, 사용 불가", " · paid, not usable"),
                    PlanVerdict::Unknown => job.say(" · 요금제 확인 불가", " · plan unknown"),
                });
            Choice {
                label: format!("{}{plan}", shown(entry)),
                command: Some(
                    job.connect_command(provider, &[("--organization", entry.id.as_str())]),
                ),
            }
        })
        .collect();
    choices.push(job.cancel());
    let text = if ko {
        format!("{name} 조직이 {}개입니다. Hive 지식을 어느 조직에 보관할까요? 무료 조직만 쓸 수 있습니다.", list.len())
    } else {
        format!("You have {} {name} organizations. Which one should keep your Hive knowledge? Only a free one works.", list.len())
    };
    Err(question("hive.cloud-organization-question", text, choices))
}

/// A name from the service, without characters that could change how the screen looks.
pub(super) fn shown(entry: &Listed) -> String {
    let name: String = entry
        .name
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_.&'()".contains(*c))
        .take(40)
        .collect();
    if name.trim().is_empty() {
        entry.id.chars().take(40).collect()
    } else {
        name
    }
}

/// The projects named `hive-knowledge` in the chosen organization, and how many run there.
pub(super) fn hive_projects(
    job: &mut Job<'_>,
    draft: &Connection,
) -> Result<(Vec<Listed>, usize), Stop> {
    let provider = draft.provider;
    let organization = draft.organization.clone().unwrap_or_default();
    let (_, mut list) = job.read_list(provider, &project_list(provider, &organization))?;
    list.retain(|project| {
        project
            .organization
            .as_ref()
            .is_none_or(|owner| *owner == organization)
    });
    let running = list
        .iter()
        .filter(|project| project.status.as_deref() != Some("INACTIVE"))
        .count();
    list.retain(|project| project.name == PROJECT_NAME);
    Ok((list, running))
}

/// Find the project by its name; never create a second one.
fn choose_project(
    job: &mut Job<'_>,
    draft: &mut Connection,
    options: &ConnectOptions,
) -> Result<(), Stop> {
    let provider = draft.provider;
    let (list, running) = hive_projects(job, draft)?;
    let listed = |id: &String| list.iter().any(|project| project.id == *id);
    if let Some(id) = &options.project {
        if !listed(id) {
            return Err(Stop::Failed {
                code: "hive.cloud-project-unknown",
                text: job
                    .say(
                        "고른 조직에 그 번호의 `hive-knowledge` 프로젝트가 없습니다. `--project` 없이 다시 실행하면 찾아 줍니다.",
                        "The chosen organization has no `hive-knowledge` project with that identifier. Run the command without `--project` to look for it.",
                    )
                    .to_owned(),
            });
        }
        if draft.project.as_ref() != Some(id) {
            draft.confirmed = false;
        }
        draft.project = Some(id.clone());
        draft.own_project = true;
        return Ok(());
    }
    if draft.project.as_ref().is_some_and(listed) {
        return Ok(());
    }
    if draft.project.take().is_some() {
        // It was deleted in the meantime: what the user confirmed no longer holds.
        draft.own_project = false;
        draft.password_was_visible = false;
        draft.confirmed = false;
    }
    match list.as_slice() {
        [] if provider == CloudProvider::Supabase
            && options.plan.or(draft.plan_page) != Some(PlanPage::ProSpendCap)
            && running >= SUPABASE_FREE_PROJECTS =>
        {
            Err(free_projects_used(job))
        }
        [] => Ok(()),
        [only] => {
            if !draft.own_project {
                // The user agreed to a new project, not to this one.
                draft.confirmed = false;
            }
            draft.project = Some(only.id.clone());
            Ok(())
        }
        several => {
            let mut choices: Vec<_> = several
                .iter()
                .map(|project| Choice {
                    label: format!(
                        "{} · {}",
                        project.id,
                        project.region.as_deref().unwrap_or("?")
                    ),
                    command: Some(
                        job.connect_command(provider, &[("--project", project.id.as_str())]),
                    ),
                })
                .collect();
            choices.push(job.cancel());
            let text = job.say(
                "이름이 `hive-knowledge`인 프로젝트가 여러 개입니다. 어느 것을 쓸까요? 고른 프로젝트에 Hive 표가 없으면 그곳에 만듭니다.",
                "Several projects are named `hive-knowledge`. Which one should Hive use? If it holds no Hive tables, Hive creates them there.",
            );
            Err(question(
                "hive.cloud-project-question",
                text.to_owned(),
                choices,
            ))
        }
    }
}

fn free_projects_used(job: &Job<'_>) -> Stop {
    let text = job.say(
        "Supabase 무료 요금제는 켜 둘 수 있는 프로젝트가 2개인데 이미 다 쓰고 있습니다. 어떻게 할까요? 기존 프로젝트를 멈추는 일은 사용자가 Supabase 화면에서 직접 합니다.",
        "The free Supabase plan runs at most 2 projects, and you already use both. What should Hive do? Only you can pause a project, on the Supabase website.",
    );
    let choices = vec![
        Choice {
            label: job
                .say("Neon으로 바꾸기(권장)", "Use Neon instead (recommended)")
                .to_owned(),
            command: Some(job.connect_command(CloudProvider::Neon, &[])),
        },
        Choice {
            label: job
                .say(
                    "Supabase 화면에서 프로젝트 하나를 멈춘 뒤 다시 시도",
                    "I pause one project on the Supabase website, then try again",
                )
                .to_owned(),
            command: Some(job.connect_command(CloudProvider::Supabase, &[])),
        },
        job.cancel(),
    ];
    question("hive.cloud-free-projects-used", text.to_owned(), choices)
}

const fn supabase_page(page: PlanPage) -> SupabasePage {
    match page {
        PlanPage::Free => SupabasePage::FreePlan,
        PlanPage::ProSpendCap => SupabasePage::ProPlan { spend_cap_on: true },
        PlanPage::Team => SupabasePage::TeamOrEnterprise,
        PlanPage::Unknown => SupabasePage::NotSeen,
    }
}

/// Judge the plan. `None` only while the user has not read the Supabase page yet.
fn judge(
    job: &mut Job<'_>,
    draft: &Connection,
    organization: &Organization,
    options: &ConnectOptions,
) -> Result<Option<PlanJudgement>, Stop> {
    Ok(match draft.provider {
        CloudProvider::Neon => Some(judge_neon_organization(
            organization.output.expose(),
            &organization.id,
        )),
        CloudProvider::Supabase => options
            .plan
            .or(draft.plan_page)
            .map(|page| judge_supabase_organization(supabase_page(page), &organization.id)),
        CloudProvider::Mongodb => Some(match &draft.project {
            // Nothing exists yet, and an empty project is free (ADR-0034).
            None => judge_atlas_project(r#"{"totalCount":0}"#, &organization.id),
            Some(project) => judge_atlas_project(clusters(job, project)?.0.expose(), project),
        }),
    })
}

pub(super) fn clusters(job: &mut Job<'_>, project: &str) -> Result<(Secret, Vec<Listed>), Stop> {
    job.read_list(
        CloudProvider::Mongodb,
        &[
            "clusters",
            "list",
            "--projectId",
            project,
            "--output",
            "json",
        ],
    )
}

/// A plan that can cost money ends the connection, whatever the user agreed to.
fn refuse_costs(job: &Job<'_>, draft: &Connection, judgement: &PlanJudgement) -> Result<(), Stop> {
    let allowed = if draft.project.is_some() {
        sync_decision(judgement, None, &job.today) == SyncDecision::Allowed
    } else {
        judgement.verdict() == PlanVerdict::Free
    };
    if allowed {
        return Ok(());
    }
    let region = place(job, draft);
    let text = creation_notice(judgement, &region, job.language, &job.today).unwrap_or_default();
    Err(Stop::Failed {
        code: "hive.cloud-not-free",
        text,
    })
}

fn place(job: &Job<'_>, draft: &Connection) -> String {
    draft.region.clone().unwrap_or_else(|| {
        official_cli::region(
            draft.provider,
            hive_core::workspace::local_offset_minutes(),
            job.language,
        )
        .to_owned()
    })
}

/// How much the first sync would send.
#[derive(Default)]
struct Counts {
    global: usize,
    projects: usize,
    confidential: usize,
    withheld: usize,
}

fn counts(job: &Job<'_>) -> Result<Counts, WikiError> {
    let outcome = sync_cloud_local(
        job.user_root,
        &CloudSyncRequest {
            state: &CloudState::default(),
            pulled: &[],
            decisions: &BTreeMap::new(),
            policy: CloudPolicy::default(),
        },
        CloudSyncMode::Preview,
    )?;
    let mut counts = Counts {
        withheld: outcome.withheld.len(),
        ..Counts::default()
    };
    counts.projects = outcome.projects_kept_here;
    for upload in outcome
        .uploads
        .iter()
        .filter(|item| item.path.contains("/Claims/") || item.path.contains("/Wiki/"))
    {
        // Only shared knowledge is in the uploads. If `is_shared_collection` ever lets
        // another collection through, this count and its words must change with it.
        counts.global += 1;
        let head = upload.content.strip_prefix("---").unwrap_or_default();
        let head = head.split("\n---").next().unwrap_or_default();
        let marked = head.lines().any(|line| {
            line.split_once(':').is_some_and(|(key, value)| {
                key.trim().trim_matches('"') == "visibility"
                    && value.trim().trim_matches([',', '"', '\'']) == "confidential"
            })
        });
        counts.confidential += usize::from(marked);
    }
    Ok(counts)
}

fn projects_line(projects: usize, ko: bool) -> Option<String> {
    (projects > 0).then(|| if ko {
        format!("- 올리지 않는 지식: 프로젝트 {projects}개. 프로젝트 지식은 이 컴퓨터에만 보관하며 다른 컴퓨터에 보이지 않음. 클라우드에 백업되지도 않음")
    } else {
        format!("- Knowledge that stays here: {projects} from projects. Project knowledge is kept only on this computer. Other computers do not see it, and the cloud holds no backup of it")
    })
}

/// Show what will happen and go on only with the code of exactly this screen.
#[allow(clippy::too_many_arguments)] // Each one is a separate fact on the screen.
fn confirm(
    job: &mut Job<'_>,
    draft: &mut Connection,
    organization: &Organization,
    options: &ConnectOptions,
    saved: Option<&CloudWikiPreferences>,
    plan_known: bool,
    contents: Option<&CloudContents>,
) -> Result<(), Stop> {
    let provider = draft.provider;
    if draft.region.is_none() {
        draft.region = Some(place(job, draft));
    }
    let region = draft.region.clone().unwrap_or_default();
    let shown_facts = serde_json::json!([
        provider.as_str(),
        organization.id,
        draft.project,
        region,
        saved.map(|cloud| (cloud.provider.as_str(), &cloud.target)),
    ]);
    let digest = hive_core::sha256_digest(shown_facts.to_string().as_bytes());
    let code: String = digest
        .trim_start_matches("sha256:")
        .chars()
        .take(12)
        .collect();
    let answered = plan_known && (provider != CloudProvider::Mongodb || draft.address.is_some());
    if answered && (draft.confirmed || options.confirm.as_deref() == Some(code.as_str())) {
        draft.confirmed = true;
        job.records.save_connecting(draft)?;
        return Ok(());
    }
    job.records.save_connecting(draft)?;
    let text = confirmation_text(job, draft, organization, &region, saved, contents)?;
    let choice = |label: &str, extra: Option<(&str, &str)>| Choice {
        label: label.to_owned(),
        command: Some({
            let mut all = vec![("--confirm", code.as_str())];
            all.extend(extra);
            job.connect_command(provider, &all)
        }),
    };
    let mut choices = match provider {
        CloudProvider::Neon => vec![choice(job.say("연결하기(권장)", "Connect (recommended)"), None)],
        CloudProvider::Mongodb => vec![
            choice(
                job.say(
                    "연결하고, 인터넷 주소가 바뀌면 Hive가 알아서 등록(권장)",
                    "Connect, and let Hive add the internet address whenever it changes (recommended)",
                ),
                Some(("--address", "always")),
            ),
            choice(
                job.say(
                    "연결하고, 지금 주소만 등록. 바뀌면 다시 물어봄",
                    "Connect and add only the present address; ask again when it changes",
                ),
                Some(("--address", "this-place")),
            ),
        ],
        CloudProvider::Supabase => vec![
            choice(
                job.say(
                    "화면에 Free Plan이 보임, 연결하기(권장)",
                    "The page shows Free Plan, connect (recommended)",
                ),
                Some(("--plan", "free")),
            ),
            choice(
                job.say(
                    "Pro Plan이고 지출 상한(Spend Cap)이 켜진 것을 확인함",
                    "It shows Pro Plan, and I saw that the Spend Cap is on",
                ),
                Some(("--plan", "pro-spend-cap")),
            ),
            choice(
                job.say("다른 요금제이거나 모르겠음", "Another plan, or I cannot tell"),
                Some(("--plan", "unknown")),
            ),
        ],
    };
    choices.push(job.cancel());
    Err(question("hive.cloud-confirmation-needed", text, choices))
}

/// The first line of the confirmation screen: what the user agrees to.
fn purpose(job: &Job<'_>, name: &str) -> String {
    match (job.join, job.language) {
        (true, InterfaceLanguage::Ko) => format!("Hive 지식을 이 컴퓨터와, 다른 컴퓨터가 이미 쓰는 {name}에 함께 보관할까요? 확인하기 전에는 아무것도 받거나 보내지 않습니다."),
        (true, InterfaceLanguage::En) => format!("Keep your Hive knowledge on this computer and in the {name} your other computer already uses, together? Nothing is received or sent before you confirm."),
        (false, InterfaceLanguage::Ko) => format!("Hive 지식을 이 컴퓨터와 {name}에 함께 보관할까요? 확인하기 전에는 아무것도 만들거나 보내지 않습니다."),
        (false, InterfaceLanguage::En) => format!("Keep your Hive knowledge on this computer and in {name} together? Nothing is created or sent before you confirm."),
    }
}

fn confirmation_text(
    job: &Job<'_>,
    draft: &Connection,
    organization: &Organization,
    region: &str,
    saved: Option<&CloudWikiPreferences>,
    contents: Option<&CloudContents>,
) -> Result<String, Stop> {
    let Counts {
        global,
        projects,
        confidential,
        withheld,
    } = counts(job)?;
    let provider = draft.provider;
    let name = provider.name();
    let ko = job.language == InterfaceLanguage::Ko;
    let mut lines = vec![purpose(job, name)];
    lines.push(match (draft.project.is_some(), ko) {
        (true, true) => format!(
            "- 장소: 조직 {}에 이미 있는 프로젝트 `{PROJECT_NAME}`",
            organization.name
        ),
        (true, false) => format!(
            "- Place: the existing project `{PROJECT_NAME}` in the organization {}",
            organization.name
        ),
        (false, true) => format!(
            "- 장소: 조직 {}에 새 프로젝트 `{PROJECT_NAME}`, 지역 {region}",
            organization.name
        ),
        (false, false) => format!(
            "- Place: a new project `{PROJECT_NAME}` in the organization {}, region {region}",
            organization.name
        ),
    });
    lines.push(match (provider, ko) {
        (CloudProvider::Neon, true) => "- 요금: 무료 요금제 확인함".to_owned(),
        (CloudProvider::Neon, false) => "- Price: the free plan is confirmed".to_owned(),
        (CloudProvider::Mongodb, true) => "- 요금: 무료 등급 M0만 사용".to_owned(),
        (CloudProvider::Mongodb, false) => "- Price: only the free tier M0 is used".to_owned(),
        (CloudProvider::Supabase, true) => format!("- 요금: Hive가 요금제를 읽을 수 없습니다. {SUPABASE_ORGANIZATIONS} 에서 이 조직에 `Free Plan`이 보이는지 확인해 주세요"),
        (CloudProvider::Supabase, false) => format!("- Price: Hive cannot read the plan. Please check on {SUPABASE_ORGANIZATIONS} that this organization shows `Free Plan`"),
    });
    if let Some(contents) = contents {
        let facts = join::describe(job, contents);
        // The database counts project data sent earlier too; this computer never takes it.
        lines.push(if ko {
            format!("- 받을 지식: {facts}(전에 올라간 프로젝트 자료 포함, 실제로 받는 것은 전역 지식만)")
        } else {
            format!("- Knowledge to receive: {facts} (counts project data sent earlier; only global knowledge is received)")
        });
    }
    let joining = job.join;
    lines.push(if joining && ko {
        format!("- 이 컴퓨터의 지식: 전역 {global}개, 이 가운데 기밀 표시 {confidential}개. 어떻게 합칠지는 다음 질문에서 선택")
    } else if joining {
        format!("- Knowledge on this computer: {global} global, {confidential} of them marked confidential. If there is any, the next question asks how to combine it")
    } else if ko {
        format!("- 올릴 지식: 전역 {global}개. 이 가운데 기밀 표시 {confidential}개도 함께 올림")
    } else {
        format!("- Knowledge to send: {global} global. This includes {confidential} marked confidential")
    });
    lines.extend(projects_line(projects, ko));
    lines.push(
        job.say(
            "- 함께 맞추는 설정: 언어, 사용자 소개, 말투, Skill, 사용량 기준, Discord 채널 번호처럼 사람을 따라다니는 설정. 다른 컴퓨터의 값은 물어본 뒤에만 적용. 비밀번호와 이 컴퓨터의 폴더 위치는 올리지 않음",
            "- Shared settings: the ones that follow you, such as language, about you, persona, Skills, usage thresholds and Discord channel numbers. Values of another computer apply only after you agree. Passwords and folders of this computer stay here",
        )
        .to_owned(),
    );
    if withheld > 0 {
        lines.push(if ko {
            format!("- 올리지 않는 파일: {withheld}개. 비밀번호처럼 보이는 글이나 이 컴퓨터의 폴더 위치가 들어 있음")
        } else {
            format!("- Files that stay here: {withheld}. They hold text that looks like a password, or a folder of this computer")
        });
    }
    lines.push(if ko {
        format!("- 보호: 전송 중에는 암호화. {name} 계정에 들어갈 수 있는 사람은 내용을 볼 수 있음(종단간 암호화 없음)")
    } else {
        format!("- Protection: encrypted on the way. Whoever can open your {name} account can read it (no end-to-end encryption)")
    });
    if provider == CloudProvider::Mongodb {
        lines.push(format!("- {}", if ko {
            "인터넷 주소: MongoDB는 허용 목록에 있는 주소만 받으므로 Hive가 이 컴퓨터의 주소를 등록"
        } else {
            "Internet address: MongoDB lets in only listed addresses, so Hive adds the one of this computer"
        }));
        lines.push(format!("  {}", address_service_notice(job.language)));
    }
    if let Some(cloud) = saved {
        let old = cloud.provider.name();
        lines.push(if ko {
            format!("- 지금 연결: {old} 연결을 끊고 바꿉니다. {old}에 있는 사본은 지우지 않습니다")
        } else {
            format!("- Present connection: this replaces {old}. The copy in {old} is not deleted")
        });
    }
    lines.push(
        job.say(
            "원본은 이 컴퓨터의 파일이라 인터넷 없이도 그대로 쓰고, 새 지식은 두 곳에 모두 저장합니다. 연결은 언제든 끊을 수 있습니다.",
            "The files on this computer stay the original and work offline, and new knowledge is saved in both places. You can disconnect at any time.",
        )
        .to_owned(),
    );
    Ok(lines.join("\n"))
}

/// Find out before anything is created whether the key can be kept safely.
fn check_key_store(job: &mut Job<'_>, draft: &mut Connection) -> Result<(), Stop> {
    let name = job.key_name(draft.provider, "store-check");
    let tried = {
        let keys = job.world.keys(draft.key_file);
        keys.save(&name, &Secret::new("check".to_owned()))
            .and_then(|()| keys.load(&name))
            .and_then(|found| found.map(|_| ()).ok_or(CredentialError::Refused))
            .and_then(|()| keys.remove(&name))
    };
    match tried {
        Ok(()) => Ok(()),
        Err(CredentialError::Unavailable) if job.world.offers_key_file() && !draft.key_file => {
            let text = job.say(
                "이 Linux 컴퓨터에는 비밀번호 보관소(Secret Service)가 없습니다. 접속 정보를 이 사용자만 읽을 수 있는 파일에 보관할까요? 파일은 암호화되지 않으므로 이 계정으로 실행되는 다른 프로그램은 읽을 수 있습니다.",
                "This Linux computer has no credential store (Secret Service). Should Hive keep the key in a file only your user can read? The file is not encrypted, so other programs that run as you can read it.",
            );
            let choices = vec![
                Choice {
                    label: job
                        .say(
                            "보관소(gnome-keyring과 secret-tool)를 설치한 뒤 다시 시도(권장)",
                            "I install a store (gnome-keyring and secret-tool), then try again (recommended)",
                        )
                        .to_owned(),
                    command: None,
                },
                Choice {
                    label: job
                        .say("나만 읽을 수 있는 파일에 보관", "Keep it in a file only I can read")
                        .to_owned(),
                    command: Some(job.connect_command(draft.provider, &[("--key-file", "yes")])),
                },
                job.cancel(),
            ];
            Err(question(
                "hive.cloud-key-file-question",
                text.to_owned(),
                choices,
            ))
        }
        Err(error) => Err(job.key_problem(draft.provider, error)),
    }
}

fn create_project(
    job: &mut Job<'_>,
    draft: &mut Connection,
    judgement: &PlanJudgement,
) -> Result<(), Stop> {
    let provider = draft.provider;
    let region = draft.region.clone().unwrap_or_default();
    let organization = draft.organization.clone().unwrap_or_default();
    let mut command = if provider == CloudProvider::Mongodb {
        atlas_project_command(&organization, draft.confirmed)
    } else {
        creation_command(judgement, &region, draft.confirmed)
    };
    if provider == CloudProvider::Supabase {
        // Hive never signs in with this password and keeps it nowhere. Only the user can end it
        // (see `command::visible_password`).
        let password = new_password().map_err(|error| job.cloud_problem(provider, error))?;
        let password = Secret::new(password);
        command = command.map(|command| command.with_database_password(password));
        draft.password_was_visible = true;
    }
    // Saved first: when the answer gets lost, the next run knows the new project is Hive's.
    draft.own_project = true;
    job.records.save_connecting(draft)?;
    let created = job.run(provider, command)?;
    for _ in 0..READY_TRIES {
        let (list, _) = hive_projects(job, draft)?;
        if let [only] = list.as_slice() {
            draft.project = Some(only.id.clone());
            job.records.save_connecting(draft)?;
            return Ok(());
        }
        if created.is_err() {
            break;
        }
        job.world.wait(PAUSE);
    }
    let Err(failure) = created else {
        // The service agreed, but its list does not show the project yet.
        return Err(not_ready(job, provider));
    };
    if failure.is_refusal() {
        // A project of this name that turns up later is not Hive's.
        draft.own_project = false;
        draft.password_was_visible = false;
        job.records.save_connecting(draft)?;
    }
    Err(creation_failed(job, provider, &failure))
}

/// Say what is known about a failed creation, and that the rest is unknown.
fn creation_failed(job: &Job<'_>, provider: CloudProvider, failure: &CliFailure) -> Stop {
    let name = provider.name();
    let ko = job.language == InterfaceLanguage::Ko;
    let text = match failure {
        CliFailure::SignedOut => return job.sign_in(provider),
        CliFailure::NpmFolderMissing | CliFailure::Npm(_) => return job.npm_problem(failure),
        CliFailure::FreeProjectsUsed if provider == CloudProvider::Supabase => {
            return free_projects_used(job);
        }
        CliFailure::FreeProjectsUsed if ko => format!("{name} 무료 요금제로 만들 수 있는 프로젝트를 다 써서 새로 만들지 못했습니다. {name} 웹 화면에서 쓰지 않는 프로젝트를 정리한 뒤 같은 명령을 다시 실행하세요. 비용은 들지 않았습니다."),
        CliFailure::FreeProjectsUsed => format!("Hive could not create the project because your free {name} plan allows no more. Remove one you do not use on the {name} website, then run the same command again. It cost nothing."),
        CliFailure::WrongCall if ko => format!("Hive가 {name} 공식 프로그램을 맞지 않는 방식으로 불러 무료 자원을 만들지 못했습니다. 계정, 요금제, 서비스의 문제가 아닙니다. Hive와 공식 프로그램을 최신 버전으로 갱신한 뒤 다시 실행하세요. 클라우드에는 아무것도 만들지 않았습니다."),
        CliFailure::WrongCall => format!("Hive could not create the free resource because it called the official {name} program in a way that program does not accept. Your account, plan and the service are not the reason. Update Hive and the official program, then try again. Nothing was created in the cloud."),
        CliFailure::NoAnswer | CliFailure::Unreachable if ko => format!("{name}의 답을 받지 못해 무료 자원이 만들어졌는지 알 수 없습니다. 인터넷 연결을 확인하고 같은 명령을 다시 실행하세요. Hive가 이미 만들어진 것이 있는지 먼저 확인합니다. 비용은 들지 않았습니다."),
        CliFailure::NoAnswer | CliFailure::Unreachable => format!("{name} did not answer, so Hive cannot tell whether the free resource was created. Check your internet connection, then run the same command again. Hive first looks whether it exists already. It cost nothing."),
        CliFailure::Other(reported) => {
            let reported = reported.as_ref().map_or_else(String::new, |reported| format!(" ({reported})"));
            if ko {
                format!("{name} 공식 프로그램이 무료 자원을 만들지 못하고 오류{reported}로 끝났습니다. Hive는 그 이유를 알 수 없습니다. {name} 웹 화면에서 계정과 프로젝트의 상태를 확인한 뒤 같은 명령을 다시 실행하세요. 비용은 들지 않았습니다.")
            } else {
                format!("The official {name} program ended with an error{reported} and did not create the free resource. Hive does not know the reason. Check your account and projects on the {name} website, then run the same command again. It cost nothing.")
            }
        }
    };
    Stop::Failed {
        code: "hive.cloud-create-failed",
        text,
    }
}

fn not_ready(job: &Job<'_>, provider: CloudProvider) -> Stop {
    let name = provider.name();
    Stop::Next {
        code: "hive.cloud-not-ready-yet",
        text: if job.language == InterfaceLanguage::Ko {
            format!("{name}이(가) 데이터베이스를 준비하는 중입니다. 1분 뒤 같은 명령을 다시 실행하면 이어서 진행합니다.")
        } else {
            format!("{name} is still preparing the database. Run the same command again in a minute to go on.")
        },
        next: "Wait one minute, then run the same hive command again.".to_owned(),
        choices: Vec::new(),
    }
}

/// A project with the right name but without Hive tables could be the user's own.
fn ask_foreign_project(job: &Job<'_>, provider: CloudProvider, target: &str) -> Stop {
    let text = job.say(
        "`hive-knowledge` 프로젝트가 있지만 Hive 지식이 들어 있지 않습니다. 이 프로젝트에 Hive 표를 만들까요? 이미 들어 있는 다른 내용은 건드리지 않습니다.",
        "A `hive-knowledge` project exists, but it holds no Hive knowledge. Should Hive create its tables there? Anything else in it stays untouched.",
    );
    let choices = vec![
        Choice {
            label: job.say("이 프로젝트 사용", "Use this project").to_owned(),
            command: Some(job.connect_command(provider, &[("--project", target)])),
        },
        job.cancel(),
    ];
    question("hive.cloud-project-question", text.to_owned(), choices)
}

/// The owner's connection string of one Neon project. It is used at once and never stored.
pub(super) fn neon_owner(job: &mut Job<'_>, target: &str) -> Result<Secret, Stop> {
    let provider = CloudProvider::Neon;
    let output = job.read(provider, &["connection-string", "--project-id", target])?;
    official_cli::word(&output, "postgresql://")
        .or_else(|| official_cli::word(&output, "postgres://"))
        .ok_or_else(|| job.cloud_problem(provider, CloudError::InvalidTarget))
}

/// The database holds no Hive tables and Hive did not create it.
fn no_tables(
    job: &Job<'_>,
    draft: &Connection,
    provider: CloudProvider,
    target: &str,
    join: bool,
) -> Result<(), Stop> {
    if join {
        Err(join::not_found(job, provider, &[], 1))
    } else if draft.own_project {
        Ok(())
    } else {
        Err(ask_foreign_project(job, provider, target))
    }
}

fn open_neon(
    job: &mut Job<'_>,
    draft: &Connection,
    target: &str,
    join: bool,
) -> Result<Secret, Stop> {
    let provider = CloudProvider::Neon;
    let owner = neon_owner(job, target)?;
    let problem = |job: &Job<'_>, error| job.cloud_problem(provider, error);
    let survey = job.world.neon_survey(&owner);
    let outdated = if let Some(survey) = survey.map_err(|error| problem(job, error))? {
        let supported = survey.probe.ensure_supported();
        supported.map_err(|error| problem(job, error))?;
        survey.outdated()
    } else {
        no_tables(job, draft, provider, target, join)?;
        true
    };
    if outdated {
        let done = job.world.neon_install(&owner);
        done.map_err(|error| problem(job, error))?;
    }
    let key = job.world.neon_add(&owner, &draft.computer_id);
    key.map_err(|error| problem(job, error))
}

/// The output with every key of one Supabase project. Only Hive reads it.
pub(super) fn supabase_keys(job: &mut Job<'_>, target: &str) -> Result<Secret, Stop> {
    let remote = format!("--remote={target}");
    job.read(
        CloudProvider::Supabase,
        &[
            "projects",
            "api-keys",
            &remote,
            "--reveal",
            "--output-format",
            "json",
        ],
    )
}

/// Run SQL in one Supabase project through the official program. Nothing secret is in it.
fn run_sql(
    job: &mut Job<'_>,
    target: &str,
    sql: &str,
    confirmed: bool,
) -> Result<Result<Secret, CliFailure>, Stop> {
    let mut file = tempfile::Builder::new()
        .prefix("hive-cloud-")
        .suffix(".sql")
        .tempfile()
        .map_err(|error| WikiError::Io(format!("cannot prepare the table file: {error}")))?;
    file.write_all(sql.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|error| WikiError::Io(format!("cannot prepare the table file: {error}")))?;
    let path = file.into_temp_path();
    let command = supabase_install_command(target, &path.to_string_lossy(), confirmed);
    job.run(CloudProvider::Supabase, command)
}

fn open_supabase(
    job: &mut Job<'_>,
    draft: &mut Connection,
    target: &str,
    join: bool,
) -> Result<Secret, Stop> {
    let provider = CloudProvider::Supabase;
    let mut ready = false;
    for attempt in 0..READY_TRIES {
        if attempt > 0 {
            job.world.wait(PAUSE);
        }
        let (list, _) = hive_projects(job, draft)?;
        match list
            .iter()
            .find(|project| project.id == target)
            .and_then(|project| project.status.as_deref())
        {
            Some("INACTIVE" | "PAUSED" | "PAUSING") => {
                return Err(job.cloud_problem(provider, CloudError::Paused));
            }
            Some("ACTIVE_HEALTHY") | None => {
                ready = true;
                break;
            }
            Some(_) => {}
        }
    }
    if !ready {
        return Err(not_ready(job, provider));
    }
    let output = supabase_keys(job, target)?;
    let key = official_cli::word(&output, "sb_secret_").ok_or_else(|| not_ready(job, provider))?;
    if probe(job, provider, target, &key, draft, 1)? {
        if !lacks_list(job, target, &key, draft) {
            return Ok(key);
        }
        // Tables from before the list of computers: installing again adds it.
    } else {
        no_tables(job, draft, provider, target, join)?;
    }
    let sql = super::supabase::INSTALL_SQL;
    if run_sql(job, target, sql, draft.confirmed)?.is_err() {
        return Err(job.cloud_problem(provider, CloudError::Database));
    }
    // The data service needs a moment to notice new functions.
    if probe(job, provider, target, &key, draft, READY_TRIES)? {
        Ok(key)
    } else {
        Err(not_ready(job, provider))
    }
}

/// Whether the Supabase tables come from a Hive that kept no list of computers. Those of a
/// newer Hive stay as they are.
fn lacks_list(job: &mut Job<'_>, target: &str, key: &Secret, draft: &Connection) -> bool {
    let key = Secret::new(key.expose().to_owned());
    let opened = job
        .world
        .open(CloudProvider::Supabase, target, key, &draft.computer_id);
    opened.is_ok_and(|mut store| {
        store
            .probe()
            .is_ok_and(|probe| probe.schema_version <= CLOUD_SCHEMA_VERSION)
            && store.contents() == Err(CloudError::NotInstalled)
    })
}

/// Whether the database answers with Hive's tables. Tries again while a new project, user or
/// address is not known everywhere yet. `false`: it answers, but the tables are missing.
fn probe(
    job: &mut Job<'_>,
    provider: CloudProvider,
    target: &str,
    key: &Secret,
    draft: &Connection,
    tries: usize,
) -> Result<bool, Stop> {
    let mut last = CloudError::NotInstalled;
    for attempt in 0..tries {
        if attempt > 0 {
            job.world.wait(PAUSE);
        }
        let key = Secret::new(key.expose().to_owned());
        let answer = job
            .world
            .open(provider, target, key, &draft.computer_id)
            .and_then(|mut store| store.probe())
            .and_then(super::store::CloudProbe::ensure_supported);
        match answer {
            Ok(_) => return Ok(true),
            // Atlas answers for certain; Supabase may only need more time after installing.
            Err(CloudError::NotInstalled) if provider == CloudProvider::Mongodb => {
                return Ok(false);
            }
            Err(
                error @ (CloudError::NotInstalled
                | CloudError::Unauthorized
                | CloudError::AddressNotAllowed
                | CloudError::Paused
                | CloudError::Offline
                | CloudError::TimedOut),
            ) => last = error,
            Err(error) => return Err(job.cloud_problem(provider, error)),
        }
    }
    if last == CloudError::NotInstalled {
        Ok(false)
    } else {
        Err(job.cloud_problem(provider, last))
    }
}

fn open_mongodb(
    job: &mut Job<'_>,
    draft: &Connection,
    target: &str,
    join: bool,
) -> Result<Secret, Stop> {
    let provider = CloudProvider::Mongodb;
    let (output, list) = clusters(job, target)?;
    let judgement = judge_atlas_project(output.expose(), target);
    refuse_costs(job, draft, &judgement)?;
    if !list.iter().any(|cluster| cluster.name == PROJECT_NAME) {
        if join {
            return Err(join::not_found(job, provider, &[], 1));
        }
        if !list.is_empty() || !draft.own_project {
            // Atlas allows one free cluster per project, and this one is not Hive's.
            if !list.is_empty() {
                return Err(other_cluster(job));
            }
            return Err(ask_foreign_project(job, provider, target));
        }
        let region = draft.region.clone().unwrap_or_default();
        let command = creation_command(&judgement, &region, draft.confirmed);
        if let Err(failure) = job.run(provider, command)? {
            return Err(creation_failed(job, provider, &failure));
        }
    }
    let host = ready_cluster(job, draft, target)?;
    job.allow_address(target, draft.address, AddressFor::Connecting)?;
    let key = atlas_user(job, draft, target, &host)?;
    if !probe(job, provider, target, &key, draft, READY_TRIES)? {
        if join {
            // Only a database user can see that nothing is here, so it was created for nothing.
            let _ = remove_atlas_user(job, target, &draft.computer_id);
        }
        no_tables(job, draft, provider, target, join)?;
        let done = job.world.mongodb_install(&key, &draft.computer_id);
        done.map_err(|error| job.cloud_problem(provider, error))?;
    }
    Ok(key)
}

/// Wait for the cluster, and check its tier again each time: only `M0` is free.
fn ready_cluster(job: &mut Job<'_>, draft: &Connection, target: &str) -> Result<String, Stop> {
    let provider = CloudProvider::Mongodb;
    let arguments = [
        "clusters",
        "describe",
        PROJECT_NAME,
        "--projectId",
        target,
        "--output",
        "json",
    ];
    for attempt in 0..READY_TRIES {
        if attempt > 0 {
            job.world.wait(PAUSE);
        }
        let Ok(output) = job.run(provider, read_command(provider, &arguments))? else {
            continue;
        };
        refuse_costs(job, draft, &judge_atlas_cluster(output.expose(), target))?;
        if let Some(host) = official_cli::cluster_host(&output) {
            return Ok(host);
        }
    }
    Err(not_ready(job, provider))
}

/// Give this computer its own database user with rights for Hive's database only.
fn atlas_user(
    job: &mut Job<'_>,
    draft: &Connection,
    target: &str,
    host: &str,
) -> Result<Secret, Stop> {
    let provider = CloudProvider::Mongodb;
    let problem = |job: &Job<'_>, error| job.cloud_problem(provider, error);
    let user = role_name(&draft.computer_id).map_err(|error| problem(job, error))?;
    let password = new_password().map_err(|error| problem(job, error))?;
    let key = computer_address(host, &draft.computer_id, &password)
        .map_err(|error| problem(job, error))?;
    let request = Secret::new(
        serde_json::json!({
            "databaseName": "admin",
            "groupId": target,
            "username": user,
            "password": password,
            "roles": [{ "databaseName": "hive_knowledge", "roleName": "readWrite" }],
        })
        .to_string(),
    );
    let mut last = CliFailure::NoAnswer;
    // An earlier run may have created the user; then it only gets the new password.
    for exists in [false, true] {
        let command = atlas_user_command(target, &user, exists, draft.confirmed)
            .map_err(|refusal| job.refused(refusal))?;
        match job.world.run(provider, &command, Some(&request)) {
            Ok(_) => return Ok(key),
            Err(failure) => last = failure,
        }
    }
    Err(creation_failed(job, provider, &last))
}

/// Atlas allows one free cluster per project, and another one took the place.
fn other_cluster(job: &Job<'_>) -> Stop {
    let text = job.say(
        "MongoDB Atlas 프로젝트 `hive-knowledge`에 Hive가 만들지 않은 cluster가 이미 있습니다. 무료 cluster는 프로젝트마다 하나뿐이라 Hive의 것을 만들 수 없습니다. Atlas 웹 화면에서 그 프로젝트의 이름을 바꾼 뒤 같은 명령을 다시 실행하면 새 프로젝트를 만듭니다. 바뀐 것은 없습니다.",
        "The MongoDB Atlas project `hive-knowledge` already holds a cluster that Hive did not create. A project can have only one free cluster, so there is no room for Hive's. Rename that project on the Atlas website, then run the same command again to get a new project. Nothing changed.",
    );
    Stop::Failed {
        code: "hive.cloud-create-failed",
        text: text.to_owned(),
    }
}

/// Keep the key, then switch the settings over, then drop what the old connection left here.
/// Stopping in between leaves the old connection working or lets `connect` finish.
fn finish(
    job: &mut Job<'_>,
    mut connection: Connection,
    target: String,
    key: &Secret,
    saved: Option<CloudWikiPreferences>,
) -> Result<Connected, Stop> {
    let provider = connection.provider;
    let old = job.records.connection();
    let name = job.key_name(provider, &target);
    let kept = job.world.keys(connection.key_file).save(&name, key);
    kept.map_err(|error| job.key_problem(provider, error))?;
    connection.plan_checked_on = Some(job.today.clone());
    connection.plan_allowed_on = Some(job.today.clone());
    let cloud = CloudWikiPreferences { provider, target };
    if saved.as_ref() != Some(&cloud) {
        // Taken over from another place of the same service, or left by an older attempt.
        connection.last_sync_on = None;
        connection.waiting = 0;
        connection.used_bytes = None;
    }
    job.records.save_connection(&connection)?;
    let changed_paths =
        set_cloud_wiki(job.user_root, Some(cloud.clone())).map_err(WikiError::Conflict)?;
    job.records.end_connecting()?;
    if let Some(saved) = saved.filter(|saved| *saved != cloud) {
        // The new connection works already, so a key that cannot be removed is no failure.
        let name = job.key_name(saved.provider, &saved.target);
        let key_file = old.is_some_and(|old| old.key_file);
        let _ = job.world.keys(key_file).remove(&name);
        if saved.provider == CloudProvider::Mongodb && provider != CloudProvider::Mongodb {
            let _ = job.world.remove_mongodb_program();
        }
    }
    Ok(Connected {
        connection,
        cloud,
        changed_paths,
        new: true,
    })
}
