//! The questions about knowledge that changed differently on two computers (OV170-275): one
//! screen per question, and carrying the answer out. `settings` adds its own (OV170-283).

use super::job::{question, Choice, Job, Stop};
use super::same_project;
use super::settings;
use super::sync_run::{apply, back_up, Pulled, SyncReport};
use crate::user_setup::{CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::bundle_store::cloud_questions::{
    cloud_decisions, cloud_questions, settle_same_topic, CloudAnswer, CloudQuestion,
    CloudQuestionKind, CloudQuestionSide,
};
use hive_wiki::cloud_sync::CloudPolicy;
use hive_wiki::project_link::CloudProjects;
use std::fmt::Write as _;

/// Longer page texts are cut on the screen; nothing is cut in the knowledge.
const MAX_SIDE_CHARS: usize = 1_500;

pub(super) fn open(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
) -> Result<Vec<CloudQuestion>, Stop> {
    let state = job.records.state(cloud);
    let arrived = job.records.auto().arrived;
    let mut open = cloud_questions(job.user_root, &state, &arrived)?;
    open.extend(same_project::waiting(job, cloud)?);
    open.extend(settings::waiting(job, cloud).1);
    Ok(open)
}

/// The screen of one question. `count` tells how many are open.
pub(super) fn screen(job: &Job<'_>, asked: &CloudQuestion, count: usize) -> Stop {
    let ko = job.language == InterfaceLanguage::Ko;
    let name = &asked.name;
    let what = match (asked.kind, ko) {
        (CloudQuestionKind::SameTopic, true) => format!("같은 주제(`{name}`)의 지식을 두 컴퓨터가 서로 다르게 기록했습니다. 어느 것이 맞나요?"),
        (CloudQuestionKind::SameTopic, false) => format!("Two computers recorded different knowledge about the same topic (`{name}`). Which one is right?"),
        (CloudQuestionKind::BothChanged, true) => format!("`{name}`을(를) 두 컴퓨터에서 서로 다르게 고쳤습니다. 어느 내용을 쓸까요?"),
        (CloudQuestionKind::BothChanged, false) => format!("`{name}` was changed differently on two computers. Which content should stay?"),
        (CloudQuestionKind::DeletedInCloud, true) => format!("`{name}`을(를) 다른 컴퓨터에서는 지웠지만 이 컴퓨터에서는 고쳐서 쓰고 있습니다. 남길까요, 지울까요?"),
        (CloudQuestionKind::DeletedInCloud, false) => format!("`{name}` was deleted on another computer but changed on this one. Keep it or delete it?"),
        (CloudQuestionKind::DeletedHere, true) => format!("`{name}`을(를) 이 컴퓨터에서는 지웠지만 다른 컴퓨터에서는 고쳐서 쓰고 있습니다. 남길까요, 지울까요?"),
        (CloudQuestionKind::DeletedHere, false) => format!("`{name}` was deleted on this computer but changed on another one. Keep it or delete it?"),
        (CloudQuestionKind::OtherPlace, true) => format!("`{name}` 지식을 두 컴퓨터가 서로 다른 프로젝트에 넣어 두었습니다. 이 컴퓨터가 정한 자리로 통일할까요? 다른 컴퓨터의 자리로 하려면 그 컴퓨터에서 같은 질문에 답하면 됩니다."),
        (CloudQuestionKind::OtherPlace, false) => format!("Two computers keep the knowledge `{name}` in different projects. Use the place this computer chose everywhere? For the other place, answer the same question on the other computer."),
        (CloudQuestionKind::ForgottenPage, true) => format!("다른 컴퓨터에서 잊기로 한 문서(`{name}`)를 이 컴퓨터에서는 쓰고 있습니다. 계속 쓸까요?"),
        (CloudQuestionKind::ForgottenPage, false) => format!("Another computer chose to forget `{name}`, but this one still uses it. Keep using it?"),
        // One identifier, but the folder here is new to it, or its address or history changed.
        (CloudQuestionKind::SameName, true) => format!("이 컴퓨터의 프로젝트 `{name}`이(가) 다른 컴퓨터에서 쓰는 프로젝트와 같은 것인가요? 클라우드에는 같은 프로젝트로 적혀 있지만, 이 폴더의 저장소 주소나 Git 기록으로는 확인되지 않습니다. 주소를 바꿨거나 다른 저장소일 수 있습니다. 답할 때까지 이 프로젝트의 지식은 주고받지 않습니다. 같다고 답하면 지식을 함께 쓰고, 다르다고 답하면 따로 보관합니다. 그때 다른 컴퓨터에서 받은 지식은 그쪽에만 남고, 기록한 곳을 모르는 지식은 양쪽에 남습니다."),
        (CloudQuestionKind::SameName, false) => format!("Is the project `{name}` on this computer the same one you use on another computer? The cloud lists it as the same project, but the repository address or the Git history of this folder does not confirm it. The address may have changed, or it is another repository. Until you answer, no knowledge of this project is sent or received. If you say yes, both computers share it. If you say no, it stays separate: knowledge received from another computer stays only there, and knowledge whose origin is not known stays in both."),
        (CloudQuestionKind::SameProject, true) => format!("이 컴퓨터의 프로젝트 `{name}`이(가) 다른 컴퓨터에서 쓰는 프로젝트와 같은 것인가요? 폴더 이름이나 Git의 첫 기록은 맞지만, 저장소 주소로는 같은 프로젝트인지 확인하지 못했습니다. 같다고 답하면 두 컴퓨터가 이 프로젝트의 지식을 함께 쓰고, 다르다고 답하면 따로 보관합니다."),
        (CloudQuestionKind::SameProject, false) => format!("Is the project `{name}` on this computer the same one you use on another computer? The folder name or the first Git commit matches, but the repository address does not prove it. If you say yes, both computers share the knowledge of this project. If you say no, it stays separate."),
    };
    let mut lines = vec![what];
    if !matches!(
        asked.kind,
        CloudQuestionKind::OtherPlace | CloudQuestionKind::ForgottenPage
    ) {
        lines.push(format!(
            "- {}: {}",
            job.say("이 컴퓨터", "This computer"),
            side(&asked.here, ko)
        ));
        lines.push(format!(
            "- {}: {}",
            job.say("클라우드(다른 컴퓨터)", "Cloud (another computer)"),
            side(&asked.cloud, ko)
        ));
    }
    lines.push(
        job.say(
            "고른 결과는 연결된 모든 컴퓨터에 적용됩니다.",
            "The answer applies to every connected computer.",
        )
        .to_owned(),
    );
    if count > 1 {
        lines.push(if ko {
            format!("이 질문 뒤에 {}개가 더 있습니다.", count - 1)
        } else {
            format!("{} more after this one.", count - 1)
        });
    }
    let best = recommended(asked);
    let mut answers = asked.answers.clone();
    answers.sort_by_key(|answer| Some(*answer) != best);
    let mut choices = answers
        .into_iter()
        .map(|answer| {
            let mut label = label(asked, answer, ko).to_owned();
            if Some(answer) == best {
                label.push_str(job.say("(권장)", " (recommended)"));
            }
            let word = match answer {
                CloudAnswer::ThisComputer => "this-computer",
                CloudAnswer::Cloud => "cloud",
                CloudAnswer::Both => "both",
            };
            Choice {
                label,
                command: Some(job.command("resolve", &[("--id", &asked.id), ("--answer", word)])),
            }
        })
        .collect::<Vec<_>>();
    choices.push(Choice {
        label: job
            .say(
                "나중에 정하기(지금은 그대로)",
                "Decide later (nothing changes now)",
            )
            .to_owned(),
        command: None,
    });
    question("hive.cloud-conflict-question", lines.join("\n"), choices)
}

/// The answer that loses nothing, or the newer of two facts. Otherwise none.
fn recommended(asked: &CloudQuestion) -> Option<CloudAnswer> {
    let has = |answer| asked.answers.contains(&answer).then_some(answer);
    match asked.kind {
        CloudQuestionKind::SameTopic => match (&asked.here.recorded_on, &asked.cloud.recorded_on) {
            (Some(here), Some(cloud)) if here > cloud => Some(CloudAnswer::ThisComputer),
            (Some(here), Some(cloud)) if here < cloud => Some(CloudAnswer::Cloud),
            _ => None,
        },
        CloudQuestionKind::BothChanged => has(CloudAnswer::Both),
        CloudQuestionKind::DeletedHere => Some(CloudAnswer::Cloud),
        // Only the user knows.
        CloudQuestionKind::SameProject | CloudQuestionKind::SameName => None,
        _ => Some(CloudAnswer::ThisComputer),
    }
}

fn label(asked: &CloudQuestion, answer: CloudAnswer, ko: bool) -> &'static str {
    match (asked.kind, answer, ko) {
        (CloudQuestionKind::DeletedInCloud, CloudAnswer::ThisComputer, true)
        | (CloudQuestionKind::DeletedHere, CloudAnswer::Cloud, true) => "남기기",
        (CloudQuestionKind::DeletedInCloud, CloudAnswer::ThisComputer, false)
        | (CloudQuestionKind::DeletedHere, CloudAnswer::Cloud, false) => "Keep it",
        (CloudQuestionKind::DeletedInCloud, CloudAnswer::Cloud, true) => "백업한 뒤 지우기",
        (CloudQuestionKind::DeletedInCloud, CloudAnswer::Cloud, false) => "Back up and delete it",
        (CloudQuestionKind::DeletedHere, CloudAnswer::ThisComputer, true) => {
            "모든 컴퓨터에서 지우기"
        }
        (CloudQuestionKind::DeletedHere, CloudAnswer::ThisComputer, false) => {
            "Delete it everywhere"
        }
        (CloudQuestionKind::OtherPlace, _, true) => "이 컴퓨터가 정한 자리로 통일",
        (CloudQuestionKind::OtherPlace, _, false) => "Use the place of this computer",
        (CloudQuestionKind::ForgottenPage, _, true) => "계속 쓰기",
        (CloudQuestionKind::ForgottenPage, _, false) => "Keep using it",
        (
            CloudQuestionKind::SameProject | CloudQuestionKind::SameName,
            CloudAnswer::Cloud,
            true,
        ) => "같은 프로젝트: 지식을 함께 쓰기",
        (
            CloudQuestionKind::SameProject | CloudQuestionKind::SameName,
            CloudAnswer::Cloud,
            false,
        ) => "The same project: share its knowledge",
        (CloudQuestionKind::SameProject | CloudQuestionKind::SameName, _, true) => {
            "다른 프로젝트: 지식을 따로 두기"
        }
        (CloudQuestionKind::SameProject | CloudQuestionKind::SameName, _, false) => {
            "Another project: keep them separate"
        }
        (_, CloudAnswer::ThisComputer, true) => "이 컴퓨터의 내용 쓰기",
        (_, CloudAnswer::ThisComputer, false) => "Use this computer's",
        (_, CloudAnswer::Cloud, true) => "클라우드의 내용 쓰기",
        (_, CloudAnswer::Cloud, false) => "Use the cloud's",
        (_, CloudAnswer::Both, true) => "둘 다 남기기",
        (_, CloudAnswer::Both, false) => "Keep both",
    }
}

fn side(side: &CloudQuestionSide, ko: bool) -> String {
    let Some(text) = &side.text else {
        return if ko { "지움" } else { "deleted" }.to_owned();
    };
    let mut line = text.chars().take(MAX_SIDE_CHARS).collect::<String>();
    if line.len() < text.len() {
        line.push('…');
    }
    let mut notes = Vec::new();
    if let Some(day) = &side.recorded_on {
        notes.push(if ko {
            format!("기록한 날 {day}")
        } else {
            format!("recorded {day}")
        });
    }
    if let Some(subject) = &side.subject {
        notes.push(if ko {
            format!("분류 {subject}")
        } else {
            format!("subject {subject}")
        });
    }
    if let Some(newer) = &side.replaced_by {
        notes.push(match (newer.is_empty(), ko) {
            (true, true) => "새 내용으로 이미 바뀜".to_owned(),
            (true, false) => "already replaced".to_owned(),
            (false, true) => format!("새 내용으로 이미 바뀜: {newer}"),
            (false, false) => format!("already replaced by: {newer}"),
        });
    }
    if !notes.is_empty() {
        let _ = write!(line, " ({})", notes.join(", "));
    }
    line
}

/// Carry one answer out on this computer; the next sync sends it.
pub(super) fn settle(
    job: &Job<'_>,
    cloud: &CloudWikiPreferences,
    asked: &CloudQuestion,
    answer: CloudAnswer,
) -> Result<SyncReport, Stop> {
    if matches!(
        asked.kind,
        CloudQuestionKind::SameProject | CloudQuestionKind::SameName
    ) {
        return same_project::settle(job, cloud, asked, answer);
    }
    let mut report = SyncReport::default();
    if asked.kind == CloudQuestionKind::SameTopic {
        report.written = settle_same_topic(job.user_root, asked, answer)?;
        return Ok(report);
    }
    if answer == CloudAnswer::Cloud
        && asked.kind == CloudQuestionKind::BothChanged
        && asked.here.text.is_some()
    {
        // The text here is about to be replaced. Deleted files get their backup in `apply`.
        report.backups.push(back_up(job, &asked.paths)?);
    }
    let state = job.records.state(cloud);
    let decisions = cloud_decisions(asked, answer);
    let policy = CloudPolicy {
        // Nothing is sent now, and one answer never deletes much.
        allow_mass_delete: true,
        ..CloudPolicy::default()
    };
    let nothing = Pulled {
        items: &[],
        complete: false,
        projects: &CloudProjects::default(),
    };
    let outcome = apply(
        job,
        cloud,
        &state,
        &nothing,
        policy,
        &decisions,
        &mut report,
    )?;
    job.records.save_state(cloud, &outcome.state)?;
    Ok(report)
}
