//! `hive setup --join`: use the knowledge of another computer here (OV170-281).
//!
//! The user signs in to the same account on this computer, so no password, key or account name
//! ever travels between two computers. Hive then looks through every organization for a
//! `hive-knowledge` project that really holds Hive tables. It only reads while looking, and
//! joining never creates a project.

use super::connect::{
    clusters, forget_place, hive_projects, neon_owner, organizations, shown, supabase_keys,
    ConnectOptions,
};
use super::cost::{CloudProvider, PROJECT_NAME};
use super::job::{question, Choice, Job, Stop};
use super::official_cli::{self, Listed};
use super::record::{Connection, JoinAnswer};
use super::store::{CloudContents, CloudError, CloudProbe};
use crate::user_setup::InterfaceLanguage;

/// One project with the right name and Hive tables in it.
struct Copy {
    organization: Listed,
    project: Listed,
    state: CopyState,
}

enum CopyState {
    /// `None`: the tables come from a Hive that could not tell yet.
    Ready(Option<CloudContents>),
    NeedsNewerHive,
    Paused,
    /// Atlas shows the contents only to a database user, which does not exist yet.
    Unread,
}

/// Which service the other computer uses. Only the user can know that.
pub(super) fn ask_service(job: &Job<'_>) -> Stop {
    let mut choices: Vec<_> = CloudProvider::ALL
        .iter()
        .map(|provider| Choice {
            label: provider.name().to_owned(),
            command: Some(job.join_command(provider.as_str(), &[])),
        })
        .collect();
    choices.push(Choice {
        label: job.say("기억나지 않음", "I do not remember").to_owned(),
        command: Some(job.join_command(JoinAnswer::Unsure.as_str(), &[])),
    });
    let text = job.say(
        "다른 컴퓨터의 Hive 지식은 어느 서비스에 있나요? 고르면 그 서비스에 로그인한 뒤 Hive가 찾아서 연결합니다. 새로 만드는 프로젝트는 없습니다.",
        "Which service keeps the Hive knowledge of your other computer? After you sign in there, Hive finds it and connects. No new project is created.",
    );
    question("hive.cloud-service-question", text.to_owned(), choices)
}

/// Someone who forgot the service can still say where they have an account. Nobody is told to
/// open a new one.
pub(super) fn ask_account(job: &Job<'_>) -> Stop {
    let ko = job.language == InterfaceLanguage::Ko;
    let mut choices: Vec<_> = CloudProvider::ALL
        .iter()
        .map(|provider| Choice {
            label: if ko {
                format!("{} 계정이 있음", provider.name())
            } else {
                format!("I have a {} account", provider.name())
            },
            command: Some(job.join_command(provider.as_str(), &[])),
        })
        .collect();
    choices.push(Choice {
        label: job
            .say(
                "모두 없음. 지금은 이 컴퓨터만 설정",
                "None of them. Set up only this computer for now",
            )
            .to_owned(),
        command: Some(job.join_command(JoinAnswer::Separate.as_str(), &[])),
    });
    let join = job.join_command("neon", &[]);
    let steps = if ko {
        format!("서비스 이름을 바로 아는 방법\n1. 다른 컴퓨터에서 `hive knowledge cloud status` 실행. 첫 줄에 서비스 이름 표시\n2. 이 컴퓨터에서 그 서비스에 연결. Neon이면 `{join}`\n3. 안내가 나오면 다른 컴퓨터와 같은 계정으로 로그인")
    } else {
        format!("To learn the name of the service right away\n1. On the other computer, run `hive knowledge cloud status`. The first line names the service\n2. On this computer, connect to that service. For Neon: `{join}`\n3. When it asks, sign in to the same account as on the other computer")
    };
    let text = format!(
        "{}\n{steps}\n{}",
        job.say(
            "이미 계정이 있는 서비스는 어느 것인가요? 그 서비스부터 찾아봅니다.",
            "Which of these services do you already have an account with? Hive looks there first.",
        ),
        job.guide_line()
    );
    question("hive.cloud-account-question", text, choices)
}

/// Find the copy of the other computer and put its place into `draft`. Asks when there are
/// several and stops when there is none.
pub(super) fn locate(
    job: &mut Job<'_>,
    draft: &mut Connection,
    options: &ConnectOptions,
) -> Result<Option<CloudContents>, Stop> {
    let provider = draft.provider;
    let (_, accounts) = organizations(job, provider)?;
    let mut copies: Vec<Copy> = Vec::new();
    let mut only_name = 0;
    for organization in &accounts {
        let place = Connection {
            organization: Some(organization.id.clone()),
            ..draft.clone()
        };
        for project in hive_projects(job, &place)?.0 {
            if copies.iter().any(|copy| copy.project.id == project.id) {
                continue;
            }
            match look(job, provider, &project, &draft.computer_id)? {
                Some(state) => copies.push(Copy {
                    organization: organization.clone(),
                    project,
                    state,
                }),
                None => only_name += 1,
            }
        }
    }
    let wanted = options.project.as_ref().or(draft.project.as_ref());
    let known = wanted.and_then(|id| copies.iter().position(|copy| copy.project.id == *id));
    let chosen = match known {
        Some(index) => copies.swap_remove(index),
        None if copies.len() == 1 => copies.remove(0),
        None if copies.is_empty() => return Err(not_found(job, provider, &accounts, only_name)),
        None => return Err(several(job, provider, &copies)),
    };
    let contents = match chosen.state {
        CopyState::Ready(contents) => contents,
        CopyState::Unread => None,
        CopyState::NeedsNewerHive => {
            return Err(job.cloud_problem(provider, CloudError::UpdateRequired));
        }
        CopyState::Paused => return Err(job.cloud_problem(provider, CloudError::Paused)),
    };
    if draft.project.as_ref() != Some(&chosen.project.id) {
        forget_place(draft);
    }
    draft.organization = Some(chosen.organization.id);
    draft.project = Some(chosen.project.id);
    Ok(contents)
}

/// Read one project. `None`: it only has the same name.
fn look(
    job: &mut Job<'_>,
    provider: CloudProvider,
    project: &Listed,
    computer_id: &str,
) -> Result<Option<CopyState>, Stop> {
    let seen = match provider {
        CloudProvider::Neon => {
            let owner = neon_owner(job, &project.id)?;
            job.world.neon_survey(&owner).map(|found| {
                found.map(|survey| (survey.probe.ensure_supported().is_ok(), survey.contents))
            })
        }
        CloudProvider::Mongodb => {
            let (_, list) = clusters(job, &project.id)?;
            let found = list.iter().any(|cluster| cluster.name == PROJECT_NAME);
            return Ok(found.then_some(CopyState::Unread));
        }
        CloudProvider::Supabase => {
            if matches!(
                project.status.as_deref(),
                Some("INACTIVE" | "PAUSED" | "PAUSING")
            ) {
                return Ok(Some(CopyState::Paused));
            }
            let output = supabase_keys(job, &project.id)?;
            let Some(key) = official_cli::word(&output, "sb_secret_") else {
                return Ok(None);
            };
            let store = job.world.open(provider, &project.id, key, computer_id);
            store.and_then(|mut store| match store.probe() {
                Ok(probe) => Ok(Some((
                    CloudProbe::ensure_supported(probe).is_ok(),
                    store.contents().ok(),
                ))),
                Err(CloudError::NotInstalled) => Ok(None),
                Err(error) => Err(error),
            })
        }
    };
    let seen = seen.map_err(|error| job.cloud_problem(provider, error))?;
    Ok(seen.map(|(supported, contents)| {
        if supported {
            CopyState::Ready(contents)
        } else {
            CopyState::NeedsNewerHive
        }
    }))
}

/// Facts that let a person recognize a copy: when it was used last and how much it holds.
pub(super) fn describe(job: &Job<'_>, contents: &CloudContents) -> String {
    let unknown = job.say("알 수 없음", "unknown");
    let last = contents.last_sync_on.as_deref().unwrap_or(unknown);
    let number = contents.knowledge;
    if job.language == InterfaceLanguage::Ko {
        format!("마지막 동기화 {last}, 지식 {number}개")
    } else {
        format!("last sync {last}, {number} pieces of knowledge")
    }
}

fn last_day(copy: &Copy) -> Option<&str> {
    match &copy.state {
        CopyState::Ready(Some(contents)) => contents.last_sync_on.as_deref(),
        _ => None,
    }
}

fn several(job: &Job<'_>, provider: CloudProvider, copies: &[Copy]) -> Stop {
    let ko = job.language == InterfaceLanguage::Ko;
    // A question takes four choices at most, and one of them is to stop.
    let mut newest: Vec<_> = copies.iter().collect();
    newest.sort_by(|left, right| last_day(right).cmp(&last_day(left)));
    let mut choices: Vec<_> = newest
        .iter()
        .take(3)
        .map(|copy| {
            let details = match &copy.state {
                CopyState::Ready(Some(contents)) => describe(job, contents),
                CopyState::Ready(None) | CopyState::Unread => job
                    .say(
                        "내용은 연결한 뒤 확인 가능",
                        "contents known after connecting",
                    )
                    .to_owned(),
                CopyState::NeedsNewerHive => job
                    .say("더 새로운 Hive 필요", "needs a newer Hive")
                    .to_owned(),
                CopyState::Paused => job.say("멈춰 있음", "paused").to_owned(),
            };
            Choice {
                label: format!(
                    "{} · {} · {details}",
                    shown(&copy.organization),
                    copy.project.id
                ),
                command: Some(
                    job.connect_command(provider, &[("--project", copy.project.id.as_str())]),
                ),
            }
        })
        .collect();
    choices.push(job.cancel());
    let count = copies.len();
    let mut text = if ko {
        format!(
            "Hive 지식이 든 프로젝트가 {count}개 있습니다. 다른 컴퓨터가 쓰는 것은 어느 것인가요?"
        )
    } else {
        format!("{count} projects hold Hive knowledge. Which one does your other computer use?")
    };
    if count > 3 {
        let others: Vec<_> = newest[3..]
            .iter()
            .map(|copy| copy.project.id.as_str())
            .collect();
        let others = others.join(", ");
        let more = if ko {
            format!(" 선택지에는 가장 최근에 쓴 3개만 있습니다. 나머지는 `--project <번호>`로 고를 수 있습니다: {others}")
        } else {
            format!(" The choices show only the 3 used last. Take another one with `--project <identifier>`: {others}")
        };
        text.push_str(&more);
    }
    question("hive.cloud-copy-question", text, choices)
}

/// Say where Hive looked, and the ways on.
pub(super) fn not_found(
    job: &Job<'_>,
    provider: CloudProvider,
    accounts: &[Listed],
    only_name: usize,
) -> Stop {
    let name = provider.name();
    let ko = job.language == InterfaceLanguage::Ko;
    let looked: Vec<_> = accounts.iter().take(5).map(shown).collect();
    let looked = match (looked.is_empty(), ko) {
        (true, _) => String::new(),
        (false, true) => format!("(조직: {})", looked.join(", ")),
        (false, false) => format!(" (organizations: {})", looked.join(", ")),
    };
    let mut text = if ko {
        format!("로그인한 {name} 계정{looked}에서 다른 컴퓨터의 Hive 지식을 찾지 못했습니다. 이 컴퓨터의 지식은 그대로입니다.")
    } else {
        format!("The {name} account you signed in to{looked} holds no Hive knowledge of another computer. The knowledge on this computer stays as it is.")
    };
    if only_name > 0 {
        let more = if ko {
            format!(
                " 이름이 `{PROJECT_NAME}`인 프로젝트는 있지만 Hive 지식이 없어 쓰지 않았습니다."
            )
        } else {
            format!(" A project named `{PROJECT_NAME}` exists, but without Hive knowledge, so Hive did not use it.")
        };
        text.push_str(&more);
    }
    let sign_in = official_cli::sign_in_command(provider, job.world.cli(provider));
    let again = job.join_command(provider.as_str(), &[]);
    let connect = format!(
        "hive knowledge cloud connect --provider {}",
        provider.as_str()
    );
    let steps = if ko {
        format!("\n확인할 순서\n1. 주로 쓰는 컴퓨터에서 `hive knowledge cloud status` 실행. 연결된 서비스가 없으면 거기서 `{connect}` 먼저 실행\n2. 이 컴퓨터에서 그 컴퓨터와 같은 {name} 계정으로 로그인\n3. 이 컴퓨터에서 `{again}` 다시 실행\n")
    } else {
        format!("\nWhat to check, in this order\n1. On the computer you use most, run `hive knowledge cloud status`. If it names no service, first run `{connect}` there\n2. On this computer, sign in to the same {name} account as on that one\n3. On this computer, run `{again}` again\n")
    };
    text.push_str(&steps);
    text.push_str(&job.guide_line());
    text.push_str(job.say("\n어떻게 할까요?", "\nWhat should Hive do?"));
    let choices = vec![
        Choice {
            label: if ko {
                format!("다른 {name} 계정으로 로그인한 뒤 `{again}` 다시 실행")
            } else {
                format!("Sign in to another {name} account, then run `{again}` again")
            },
            command: Some(sign_in),
        },
        Choice {
            label: job
                .say("다른 서비스에서 찾기", "Look in another service")
                .to_owned(),
            command: Some(job.join_command("", &[])),
        },
        Choice {
            label: if ko {
                format!("주로 쓰는 컴퓨터에서 먼저 `{connect}` 실행")
            } else {
                format!("First run `{connect}` on the computer I use most")
            },
            command: None,
        },
        Choice {
            label: job
                .say(
                    "지금은 이 컴퓨터만 설정",
                    "Set up only this computer for now",
                )
                .to_owned(),
            command: Some(job.join_command(JoinAnswer::Separate.as_str(), &[])),
        },
    ];
    question("hive.cloud-copy-not-found", text, choices)
}

/// What to do with knowledge that is here already. Asked before anything changes, so stopping
/// here leaves both sides as they are.
pub(super) fn ask_merge(job: &Job<'_>, provider: CloudProvider, local: usize) -> Stop {
    let name = provider.name();
    let text = if job.language == InterfaceLanguage::Ko {
        format!("이 컴퓨터에 이미 Hive 지식이 {local}개 있습니다. {name}의 지식과 어떻게 합칠까요? 어느 쪽을 골라도 이 컴퓨터에만 있는 지식은 목록을 보여 주고 묻기 전에는 올리거나 지우지 않습니다.")
    } else {
        format!("This computer already holds {local} pieces of Hive knowledge. How should they meet the knowledge in {name}? Either way, what only this computer has is neither sent nor deleted before Hive shows you the list and asks.")
    };
    let merge = |label: &str, value: &str| Choice {
        label: label.to_owned(),
        command: Some(job.connect_command(provider, &[("--merge", value)])),
    };
    let choices = vec![
        merge(
            job.say(
                "클라우드 내용으로 맞추기(권장): 서로 다른 지식은 백업한 뒤 클라우드 내용 사용",
                "Follow the cloud (recommended): where both differ, back up and use the cloud",
            ),
            "cloud",
        ),
        merge(
            job.say(
                "하나씩 고르기: 서로 다른 지식은 이 컴퓨터 내용을 유지하고 나중에 하나씩 선택",
                "One by one: where both differ, keep this computer's and choose for each later",
            ),
            "one-by-one",
        ),
        Choice {
            label: job
                .say(
                    "이 컴퓨터는 그대로 두기: 연결 취소, 바뀌는 것 없음",
                    "Leave this computer as it is: cancel, nothing changes",
                )
                .to_owned(),
            command: Some(job.join_command(JoinAnswer::Separate.as_str(), &[])),
        },
    ];
    question("hive.cloud-merge-question", text, choices)
}
