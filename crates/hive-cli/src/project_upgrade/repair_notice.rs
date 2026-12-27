//! OV170-306: how `hive doctor` and a session start name a project whose Hive upgrade stopped.
//!
//! [`project_stall`] alone judges the state; this file only says it. The agent session that finds
//! it repairs it, so an agent gets an instruction and a person only learns that it will happen.
use super::repair::{project_stall, ProjectStall};
use std::path::{Path, PathBuf};

/// One stopped project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct StalledProject {
    pub(crate) root: PathBuf,
    pub(crate) stall: ProjectStall,
}

fn stalled(root: PathBuf) -> Option<StalledProject> {
    let stall = project_stall(&root)?;
    Some(StalledProject { root, stall })
}

/// The project that holds `folder` first, then every registered project. Read-only.
pub(crate) fn stalled_projects(folder: &Path, user_root: Option<&Path>) -> Vec<StalledProject> {
    let mut roots = Vec::new();
    let registered =
        user_root.map_or_else(Vec::new, crate::upgrade::first_run::registered_projects);
    for root in super::project_root(folder).into_iter().chain(registered) {
        let known = root.canonicalize().unwrap_or_else(|_| root.clone());
        if !roots.iter().any(|(seen, _)| *seen == known) {
            roots.push((known, root));
        }
    }
    roots
        .into_iter()
        .filter_map(|(_, root)| stalled(root))
        .collect()
}

/// JSON output lists the files to decide; the human output does not.
fn command(project: &StalledProject) -> String {
    // `command_target` adds the quotes, so the path is filled in as the session notice does it.
    "`hive project repair --target <project> --output json`"
        .replace("<project>", &super::command_target(&project.root))
}

/// For a person in a terminal.
pub(crate) fn person_line(project: &StalledProject, korean: bool) -> String {
    let root = super::plain_root(&project.root);
    let root = root.display();
    if korean {
        format!("Aigent Hive: 프로젝트 {root}의 Hive 갱신이 중간에 멈췄습니다. 이 프로젝트에서 AI 에이전트 세션을 열면 에이전트가 자동으로 고칩니다")
    } else {
        format!("Aigent Hive: the Hive upgrade of project {root} stopped part-way. Open an AI agent session in this project and the agent repairs it")
    }
}

/// For the agent that found it: an instruction, never "ask the user to run it".
pub(crate) fn agent_line(project: &StalledProject, korean: bool) -> String {
    let command = command(project);
    if korean {
        format!("에이전트가 할 일: 다른 Hive 작업 전에 {command}를 직접 실행하고 `project-refresh` Skill의 \"Stopped upgrade repair\" 순서를 끝까지 따르세요. 사용자에게 실행을 부탁하지 마세요. 사용자가 고친 파일은 지우지 마세요.")
    } else {
        format!("For the agent: before other Hive work, run {command} yourself and follow \"Stopped upgrade repair\" in the `project-refresh` Skill to the end. Do not ask the user to run it. Never delete a file the user changed.")
    }
}

/// The session-start text of one project: the state for the person, the work for the agent.
pub(super) fn session_text(target: &Path) -> Option<String> {
    let korean = crate::human_output::language() == crate::user_setup::InterfaceLanguage::Ko;
    let project = stalled(target.to_path_buf())?;
    let person = if korean {
        "Aigent Hive: 이 프로젝트의 Hive 갱신이 중간에 멈춰 있어 이번 세션의 에이전트가 고칩니다"
    } else {
        "Aigent Hive: this project's Hive upgrade stopped part-way; the agent of this session repairs it"
    };
    Some(format!("{person}\n{}", agent_line(&project, korean)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A record Hive cannot read is a stall in any project folder.
    fn damaged(root: &Path) {
        let journal = root.join(super::super::JOURNAL_PATH);
        fs::create_dir_all(journal.parent().unwrap()).unwrap();
        fs::write(journal, b"{broken").unwrap();
    }

    fn register(home: &Path, roots: &[&Path]) {
        let list = roots
            .iter()
            .map(|root| serde_json::json!({"root": root}))
            .collect::<Vec<_>>();
        fs::create_dir_all(home.join(".hive/config")).unwrap();
        fs::write(
            home.join(".hive/config/projects.yml"),
            serde_yaml::to_string(&serde_json::json!({"projects": list})).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn doctor_finds_the_current_and_every_registered_project_once() {
        let home = crate::test_tempdir();
        let work = crate::test_tempdir();
        let base = work.path().canonicalize().unwrap();
        let (broken, healthy) = (base.join("broken"), base.join("healthy"));
        for project in [&broken, &healthy] {
            fs::create_dir_all(project.join(".hive")).unwrap();
        }
        damaged(&broken);
        register(home.path(), &[&broken, &healthy]);
        let found = stalled_projects(&broken, Some(home.path()));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            stalled_projects(&healthy, Some(home.path())).len(),
            1,
            "a registered project counts from anywhere"
        );
        assert_eq!(stalled_projects(&healthy, None), []);
    }

    /// The agent is told to do it; the person is never told to run a command.
    #[test]
    fn the_agent_gets_the_work_and_the_person_only_the_state() {
        let work = crate::test_tempdir();
        fs::create_dir_all(work.path().join(".hive")).unwrap();
        assert_eq!(session_text(work.path()), None);
        damaged(work.path());
        let project = stalled(work.path().to_path_buf()).unwrap();
        for korean in [true, false] {
            let person = person_line(&project, korean);
            assert!(!person.contains("hive project repair"), "{person}");
            assert!(!person.contains('\n'), "{person}");
            let agent = agent_line(&project, korean);
            let command = format!(
                "`hive project repair --target '{}' --output json`",
                work.path().display()
            );
            assert!(agent.contains(&command), "{agent}");
            assert!(agent.contains("Stopped upgrade repair"), "{agent}");
        }
        assert!(agent_line(&project, true).contains("사용자에게 실행을 부탁하지 마세요"));
        let session = session_text(work.path()).unwrap();
        assert_eq!(session.lines().count(), 2);
        assert!(!session.contains("Open an AI agent session"), "{session}");
    }
}
