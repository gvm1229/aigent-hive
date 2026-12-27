//! The next step of a refusal that would otherwise carry none (OV170-425).
//!
//! Each step is one thing the user can do without deleting a file or editing `project.lock`.

const RESTORE: &str = "restore .hive/project.toml from Git, then run ";
const RESOLVE: &str =
    "resolve the Git conflict markers in .hive/project.toml and commit it, then run ";
const MOVE: &str =
    "move the old file out of .hive/ to keep it as your copy, commit that, then run ";
const KEEP: &str =
    "keep one side with git checkout --ours or --theirs .hive/project.lock, then run ";
const PROJECTS: &str =
    "correct ~/.hive/config/projects.yml as the message says, then run the same command again";
const COLLECTIONS: &str =
    "correct ~/.hive/config/collections.yml as the message says, then run the same command again";
pub(crate) const SETUP: &str =
    "correct ~/.hive/config/user-setup.yml as the cause says, then run the same command again";

/// Move the action a project refusal ends with into `next_action`, so it is said once.
/// Session start lines keep the whole message and never come here.
pub(crate) fn project(message: &mut String, next_action: &mut Option<String>, target: &str) {
    if next_action.as_deref().is_some_and(|next| !next.is_empty()) {
        return;
    }
    let sync = format!("`hive project sync --target \"{target}\"`");
    let (cut, next) = if let Some(at) = message.find("; restore it from Git") {
        (at, format!("{RESTORE}{sync}"))
    } else if let Some(at) = message.find("Hive changes nothing: ") {
        (at + "Hive changes nothing".len(), format!("{MOVE}{sync}"))
    } else if let Some(at) = message.find("; keep one side with ") {
        (at, format!("{KEEP}{sync}"))
    } else if message.contains("has Git conflict markers") {
        let next = if message.contains(".hive/project.lock") {
            format!("run {sync}")
        } else if message.contains(".hive/project.toml") {
            format!("{RESOLVE}{sync}")
        } else {
            return;
        };
        (message.find("; run ").unwrap_or(message.len()), next)
    } else {
        return;
    };
    message.truncate(cut);
    *next_action = Some(next);
}

/// The next step for a user file Hive cannot read; `cause` is the English cause of the refusal.
pub(crate) fn user_file(cause: &str) -> Option<&'static str> {
    if cause.contains("invalid project registry") {
        Some(PROJECTS)
    } else if cause.contains("invalid collection registry") {
        Some(COLLECTIONS)
    } else if cause.contains("installed user setup is invalid") {
        Some(SETUP)
    } else {
        None
    }
}

/// The Korean words of a step above; its command stays as it is.
pub(crate) fn korean(next: &str) -> Option<String> {
    for (english, korean) in [
        (PROJECTS, "메시지가 알려 주는 대로 ~/.hive/config/projects.yml을 고친 뒤 같은 명령을 다시 실행하세요."),
        (COLLECTIONS, "메시지가 알려 주는 대로 ~/.hive/config/collections.yml을 고친 뒤 같은 명령을 다시 실행하세요."),
        (SETUP, "원인이 알려 주는 대로 ~/.hive/config/user-setup.yml을 고친 뒤 같은 명령을 다시 실행하세요."),
    ] {
        if next == english {
            return Some(korean.to_owned());
        }
    }
    [
        (RESTORE, "Git에서 .hive/project.toml을 되살린 뒤 다음 명령을 실행하세요: "),
        (RESOLVE, ".hive/project.toml의 Git 충돌 표시를 정리해 커밋한 뒤 다음 명령을 실행하세요: "),
        (MOVE, "옛 파일은 지우지 말고 .hive/ 밖으로 옮겨 보관하고 커밋한 뒤 다음 명령을 실행하세요: "),
        (KEEP, "git checkout --ours 또는 --theirs .hive/project.lock으로 한쪽을 고른 뒤 다음 명령을 실행하세요: "),
    ]
    .iter()
    .find_map(|(english, korean)| {
        next.strip_prefix(english)
            .map(|command| format!("{korean}{}", command.trim_matches('`')))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every refusal shape gets one step, in both languages, and the message stops repeating it.
    #[test]
    fn project_refusals_say_their_action_once() {
        let sync = "`hive project sync --target \"/p\"`";
        let lock = ".hive/project.lock has Git conflict markers and both sides store different Hive records for the same version";
        let copies = "a.yml exist both as old files and inside .hive/project.toml or .hive/project.lock with different text; they hold your answers or approvals, so Hive changes nothing";
        let missing =
            ".hive/project.toml is missing, but this project keeps its answers and approvals in it";
        for (message, kept, start) in [
            (
                format!("{missing}; restore it from Git (git checkout -- .hive/project.toml), then run {sync}"),
                missing,
                RESTORE,
            ),
            (
                format!(".hive/project.toml has Git conflict markers; run {sync}"),
                ".hive/project.toml has Git conflict markers",
                RESOLVE,
            ),
            (
                ".hive/project.toml is invalid: it has Git conflict markers".to_owned(),
                ".hive/project.toml is invalid: it has Git conflict markers",
                RESOLVE,
            ),
            (
                format!(".hive/project.lock has Git conflict markers; run {sync}"),
                ".hive/project.lock has Git conflict markers",
                "run ",
            ),
            (
                format!("{lock}; keep one side with git checkout --ours or --theirs .hive/project.lock, then run {sync}"),
                lock,
                KEEP,
            ),
            (format!("{copies}: move the old file, then run {sync}"), copies, MOVE),
        ] {
            let (mut message, mut next) = (message, None);
            project(&mut message, &mut next, "/p");
            assert_eq!(message, kept);
            let next = next.unwrap();
            assert_eq!(next, format!("{start}{sync}"));
            if start != "run " {
                let korean = korean(&next).unwrap();
                assert!(crate::human_output::has_hangul(&korean), "{korean}");
                assert!(korean.ends_with("hive project sync --target \"/p\""), "{korean}");
            }
        }
    }

    #[test]
    fn an_unreadable_user_file_names_the_file_to_correct() {
        for (cause, file) in [
            ("invalid project registry: x", "projects.yml"),
            ("invalid collection registry: x", "collections.yml"),
            ("installed user setup is invalid: x", "user-setup.yml"),
        ] {
            let next = user_file(cause).unwrap();
            assert!(next.contains(file), "{next}");
            assert!(korean(next).unwrap().contains(file));
        }
        assert_eq!(user_file("another refusal"), None);
    }
}
