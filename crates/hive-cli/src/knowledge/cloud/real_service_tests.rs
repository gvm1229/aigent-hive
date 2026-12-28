//! OV170-358: what the check with the real services (OV170-276) found. The world is made up and
//! answers as the real services did.

use super::*;

const PROJECT: &str = "abcdefghijklmnopqrst";

fn created(computer: &Computer) -> usize {
    let ran = computer.world.ran.iter();
    ran.filter(|line| line.starts_with("projects create"))
        .count()
}

#[test]
fn the_password_of_a_new_supabase_project_is_random_and_kept_nowhere() {
    let mut used = Vec::new();
    for _ in 0..2 {
        let mut computer = Computer::new();
        computer.connect("supabase");
        assert_eq!(created(&computer), 1);
        assert_eq!(computer.world.passwords.len(), 1);
        // `run` looks for the start of every made-up and generated secret in all results,
        // arguments, records and settings. The key store holds only the key of the data API.
        let password = computer.world.passwords[0].clone();
        assert!(password.len() >= 32);
        let keys = computer.world.keys.0.borrow();
        assert!(keys.values().all(|key| *key != password));
        used.push(password);
    }
    assert_ne!(used[0], used[1]);
}

/// OV170-412: the role Hive has may not change this password, so Hive does not try. It names the
/// place, keeps the connection and stops telling once the user did it.
#[test]
fn the_user_changes_the_visible_supabase_password_and_the_connection_goes_on() {
    let page = format!("https://supabase.com/dashboard/project/{PROJECT}/database/settings");
    let mut computer = Computer::new();
    let done = computer.connect("supabase");
    assert!(done.message.contains(&page), "{}", done.message);
    let next = done.next_action.expect("the agent hears what to do");
    let command = "connect --provider supabase --password-changed yes";
    assert!(next.contains(command), "{next}");
    // Until then it stays open, and everything works.
    computer.remember("shell", "The user prefers a quiet shell");
    assert_eq!(computer.run("sync").data.unwrap()["sent"], 1);
    assert!(computer.run("status").message.contains(&page));
    let again = computer.run("connect --provider supabase");
    assert_eq!(again.code, "hive.cloud-connected");
    assert!(again.message.contains(&page), "{}", again.message);

    let keys = computer.world.keys.0.borrow().clone();
    let ended = computer.run(command);
    assert_eq!(ended.code, "hive.cloud-connected", "{}", ended.message);
    assert!(!ended.message.contains(&page), "{}", ended.message);
    assert!(!computer.run("status").message.contains(&page));
    assert_eq!(*computer.world.keys.0.borrow(), keys, "the key is the same");
    assert_eq!(computer.run("sync").code, "hive.cloud-synced");
    assert_eq!(computer.world.refused_changes, 0);
    assert_eq!(created(&computer), 1);
}

#[test]
fn a_damaged_key_is_said_once_and_connecting_again_repairs_it() {
    for provider in CloudProvider::ALL {
        for damage in [UNREADABLE, GARBLED] {
            let mut computer = Computer::new();
            computer.connect(provider.as_str());
            let claims = computer.claims();
            for key in computer.world.keys.0.borrow_mut().values_mut() {
                damage.clone_into(key);
            }
            let stopped = computer.run("sync");
            assert_eq!(stopped.code, "hive.cloud-credential-invalid");
            assert!(stopped.message.contains("damaged"), "{}", stopped.message);
            assert!(stopped.message.contains("keeps working"));
            // Nothing sends the user to the step that just failed.
            let note = computer.records().auto().problems[stopped.code]
                .text
                .clone();
            assert!(!note.contains("cloud sync"), "{note}");
            computer.remember("shell", "The user prefers a quiet shell");
            assert_eq!(computer.run("status").exit_code, 0);

            let done = computer.choose(&stopped, 0);
            assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
            assert_eq!(computer.claims().len(), claims.len() + 1);
            assert_eq!(computer.run("sync").code, "hive.cloud-synced");
            let created = computer.world.ran.iter();
            let created = created.filter(|line| line.contains("projects create"));
            assert_eq!(created.count(), 1, "the same project");
        }
    }
}

#[test]
fn npm_that_cannot_start_the_program_is_no_sign_in_problem() {
    for (failure, code, said) in [
        (
            CliFailure::NpmFolderMissing,
            "hive.cloud-npm-problem",
            "its own folder is missing",
        ),
        (
            CliFailure::Npm("EACCES".into()),
            "hive.cloud-npm-problem",
            "npm error EACCES",
        ),
        (
            CliFailure::Unreachable,
            "hive.cloud-offline",
            "internet connection",
        ),
    ] {
        let mut computer = Computer::new();
        computer.world.broken_cli = Some(failure.clone());
        let step = computer.run("connect --provider neon");
        assert_eq!(step.code, code, "{failure:?}");
        assert!(step.message.contains(said), "{}", step.message);
        assert!(!step.message.contains("sign in"), "{}", step.message);
        computer.world.broken_cli = None;
        computer.connect("neon");

        let mut computer = Computer::new();
        let screen = computer.run("connect --provider supabase");
        computer.world.refuse_creation = Some(failure.clone());
        let step = computer.choose(&screen, 0);
        if failure != CliFailure::Unreachable {
            assert_eq!(step.code, code, "{failure:?}");
        }
    }
}

#[test]
fn a_page_that_names_a_folder_stays_here_and_is_named() {
    let mut computer = Computer::new();
    let wiki = computer.root.path().join(".hive/knowledge/Wiki");
    fs::create_dir_all(&wiki).unwrap();
    let page = |body: &str| {
        format!("---\nschema_version: 1\nid: tools\nkind: concept\nsummary: Tools\ntags:\n- stable\naliases: []\nsources: []\nlinks: []\ncontradictions: []\nstatus: active\ncreated_at: '2026-08-01T00:00:00Z'\nupdated_at: '2026-08-01T00:00:00Z'\n---\n\n{body}\n")
    };
    let text = page("The code is in C:\\Users\\someone\\app.");
    fs::write(wiki.join("tools.md"), &text).unwrap();
    let screen = computer.run("connect --provider neon");
    assert!(
        screen.message.contains("Files that stay here: 1"),
        "{}",
        screen.message
    );
    let done = computer.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert!(
        done.message.contains("Files not sent: tools.md."),
        "{}",
        done.message
    );
    let database = computer.world.database(CloudProvider::Neon);
    let sent = |word: &str| {
        let database = database.borrow();
        let mut items = database.items.values();
        items.any(|item| item.content.contains(word))
    };
    assert!(sent("dark editor") && !sent("someone"));
    assert_eq!(fs::read_to_string(wiki.join("tools.md")).unwrap(), text);

    fs::write(
        wiki.join("tools.md"),
        page("The code is in the app folder."),
    )
    .unwrap();
    let done = computer.run("sync");
    assert!(!done.message.contains("not sent"), "{}", done.message);
    assert!(sent("in the app folder"));
}

#[test]
fn the_password_of_a_project_hive_did_not_create_stays() {
    let mut computer = Computer::new();
    computer.world.projects.push((
        CloudProvider::Supabase,
        PROJECT.into(),
        "hive-knowledge".into(),
        "ACTIVE_HEALTHY",
    ));
    let screen = computer.run("connect --provider supabase");
    let step = computer.choose(&screen, 0);
    let done = computer.choose(&step, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert!(!done.message.contains("dashboard"), "{}", done.message);
    assert_eq!(computer.world.passwords, Vec::<String>::new());
}

#[test]
fn a_failed_creation_names_the_real_cause() {
    for (failure, code, said) in [
        (
            CliFailure::WrongCall,
            "hive.cloud-create-failed",
            "the service are not the reason",
        ),
        (
            CliFailure::Other(Some("SomeStatusError".into())),
            "hive.cloud-create-failed",
            "error (SomeStatusError)",
        ),
        (
            CliFailure::NoAnswer,
            "hive.cloud-create-failed",
            "cannot tell whether",
        ),
        (
            CliFailure::FreeProjectsUsed,
            "hive.cloud-free-projects-used",
            "at most 2 projects",
        ),
        (
            CliFailure::SignedOut,
            "hive.cloud-sign-in-needed",
            "sign in",
        ),
    ] {
        let mut computer = Computer::new();
        computer.world.refuse_creation = Some(failure.clone());
        let screen = computer.run("connect --provider supabase");
        let step = computer.choose(&screen, 0);
        assert_eq!(step.code, code, "{failure:?}");
        assert!(step.message.contains(said), "{failure:?}: {}", step.message);
        if failure != CliFailure::FreeProjectsUsed {
            assert!(!step.message.contains("free projects"), "{}", step.message);
        }
    }
}

#[test]
fn after_a_refused_creation_a_project_that_turns_up_is_asked_about() {
    let mut computer = Computer::new();
    computer.world.refuse_creation = Some(CliFailure::Other(None));
    let screen = computer.run("connect --provider supabase");
    computer.choose(&screen, 0);
    // Another Hive home of the same account creates its project in the meantime.
    computer.world.projects.push((
        CloudProvider::Supabase,
        PROJECT.into(),
        "hive-knowledge".into(),
        "ACTIVE_HEALTHY",
    ));
    let database = computer.world.database(CloudProvider::Supabase);
    database.borrow_mut().installed = true;
    let step = computer.run("connect --provider supabase");
    assert_eq!(step.code, "hive.cloud-confirmation-needed");
    assert!(
        step.message.contains("existing project"),
        "{}",
        step.message
    );
    assert_eq!(database.borrow().items.len(), 0, "nothing was sent");
}

/// The project is deleted, and its address answers with `error`.
fn delete_project(computer: &mut Computer, error: CloudError) {
    computer.world.projects.clear();
    computer.world.refuse_link.set(Some(error));
}

#[test]
fn a_deleted_project_is_no_temporary_error() {
    for provider in CloudProvider::ALL {
        for error in [
            CloudError::Service(522),
            CloudError::Offline,
            CloudError::TimedOut,
            CloudError::Paused,
            // What Neon answers from about two minutes after the deletion.
            CloudError::Unauthorized,
        ] {
            let mut computer = Computer::new();
            computer.connect(provider.as_str());
            let claims = computer.claims();
            delete_project(&mut computer, error);
            let result = computer.run("sync");
            assert_eq!(result.code, "hive.cloud-project-gone", "{provider:?}");
            assert!(result.message.contains("another account"));
            assert!(result
                .message
                .contains(&format!("connect --provider {}", provider.as_str())));
            assert_eq!(computer.claims(), claims);
            // Recording and looking at the state need no cloud.
            computer.remember("shell", "The user prefers a quiet shell");
            let ran = computer.world.ran.len();
            assert_eq!(computer.run("status").exit_code, 0);
            assert_eq!(computer.world.ran.len(), ran);
        }
    }
}

#[test]
fn a_paused_project_is_called_paused() {
    for error in [CloudError::Offline, CloudError::Unauthorized] {
        let mut computer = Computer::new();
        computer.connect("supabase");
        computer.world.projects[0].3 = "INACTIVE";
        computer.world.refuse_link.set(Some(error));
        let result = computer.run("sync");
        assert_eq!(result.code, "hive.cloud-paused", "{}", result.message);
        assert!(result.message.contains("Resume"), "{}", result.message);
    }
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.world.refuse_link.set(Some(CloudError::Paused));
    let result = computer.run("sync");
    assert_eq!(result.code, "hive.cloud-paused");
    assert!(result.message.contains("compute"), "{}", result.message);
}

#[test]
fn a_service_that_is_down_is_not_called_a_deleted_project() {
    let mut computer = Computer::new();
    computer.connect("supabase");
    computer
        .world
        .refuse_link
        .set(Some(CloudError::Service(522)));
    // The project is still listed.
    let result = computer.run("sync");
    assert_eq!(result.code, "hive.cloud-service-error");
    assert!(
        result.message.contains("still exists"),
        "{}",
        result.message
    );
    // Nobody can tell: the program is signed out or offline as well.
    computer.world.projects.clear();
    computer.world.signed_in = false;
    let result = computer.run("sync");
    assert_eq!(result.code, "hive.cloud-service-error");
    let result = computer.run("connect --provider supabase");
    assert_eq!(result.code, "hive.cloud-service-error");
    assert!(
        !result.message.contains("Connected to"),
        "{}",
        result.message
    );
}

#[test]
fn connecting_after_the_project_was_deleted_makes_a_new_one_with_all_knowledge() {
    let mut computer = Computer::new();
    computer.connect("supabase");
    computer.remember("shell", "The user prefers a quiet shell");
    let claims = computer.claims();
    delete_project(&mut computer, CloudError::Service(522));
    let fresh = Rc::default();
    computer
        .world
        .databases
        .insert(CloudProvider::Supabase.as_str(), Rc::clone(&fresh));
    let screen = computer.run("connect --provider supabase");
    assert_eq!(screen.code, "hive.cloud-confirmation-needed");
    assert!(
        screen.message.contains("a new project"),
        "{}",
        screen.message
    );
    assert_eq!(created(&computer), 1, "nothing before the confirmation");
    // The new project gets another identifier from the service.
    computer.world.renewed = Some("bcdefghijklmnopqrstu");
    let done = computer.choose(&screen, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert_eq!(created(&computer), 2);
    assert_eq!(computer.claims(), claims);
    assert_eq!(fresh.borrow().contents().knowledge, 2);
    assert_eq!(computer.world.keys.0.borrow().len(), 1);
}

#[test]
fn status_counts_what_was_written_after_the_last_sync() {
    let mut computer = Computer::new();
    computer.connect("neon");
    computer.run("auto off");
    computer.world.refuse_link.set(Some(CloudError::Offline));
    assert_eq!(computer.run("sync").code, "hive.cloud-offline");
    computer.remember("shell", "The user prefers a quiet shell");
    let status = computer.run("status");
    assert_eq!(status.data.as_ref().unwrap()["waiting"], 1);
    assert!(
        status.message.contains("Changes waiting to be sent: 1"),
        "{}",
        status.message
    );
    computer.world.refuse_link.set(None);
    assert_eq!(computer.run("sync").data.unwrap()["sent"], 1);
    assert_eq!(computer.run("status").data.unwrap()["waiting"], 0);
}

#[test]
fn connecting_again_tells_the_truth_about_the_automatic_sync() {
    let mut computer = Computer::new();
    let done = computer.connect("neon");
    assert!(done.message.contains("syncs by itself"), "{}", done.message);
    computer.run("auto off");
    // Another computer took the access of this one away.
    computer.world.access.borrow_mut().neon.clear();
    let done = computer.join("neon");
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert!(
        !done.message.contains("syncs by itself"),
        "{}",
        done.message
    );
    assert!(
        done.message.contains("Automatic sync is off"),
        "{}",
        done.message
    );
    assert_eq!(computer.run("status").data.unwrap()["automatic"], false);
}

#[test]
fn the_side_dropped_in_a_conflict_is_not_kept_only_here() {
    let mut first = Computer::new();
    first.connect("neon");
    first.remember("indent", "The user indents with tabs");
    first.run("sync");
    let mut second = Computer::empty().sign_in_like(&first);
    second.remember("indent", "The user indents with spaces");
    second.remember("shell", "The user prefers a quiet shell");
    let step = second.join("neon");
    assert_eq!(step.code, "hive.cloud-merge-question", "{}", step.message);
    let line = choices(&step)
        .into_iter()
        .flatten()
        .find(|command| command.contains("one-by-one"))
        .unwrap();
    let question = second.run(line.strip_prefix("hive setup --").unwrap());
    assert_eq!(question.code, "hive.cloud-local-only-question");
    assert_eq!(second.run("sync --local-only keep").exit_code, 0);
    assert_eq!(second.run("status").data.unwrap()["kept_here"], 1);
    let screen = second.run("conflicts");
    let cloud = choices(&screen)
        .iter()
        .position(|command| {
            let command = command.as_deref();
            command.is_some_and(|command| command.ends_with("--answer cloud"))
        })
        .unwrap();
    assert_eq!(second.choose(&screen, cloud).exit_code, 0);
    assert_eq!(second.run("sync").exit_code, 0);
    let status = second.run("status");
    // The dropped side is history, not one more piece kept only here.
    assert_eq!(
        status.data.as_ref().unwrap()["kept_here"],
        1,
        "{}",
        status.message
    );
    assert_eq!(status.data.as_ref().unwrap()["held"], 0);

    // Another service that holds knowledge already asks only about facts that still count.
    let mut third = Computer::empty();
    third.remember("editor", "The user prefers a dark editor");
    third.connect("supabase");
    let supabase = CloudProvider::Supabase;
    second
        .world
        .databases
        .insert(supabase.as_str(), third.world.database(supabase));
    second
        .world
        .projects
        .extend(third.world.projects.iter().cloned());
    let screen = second.run("connect --provider supabase");
    let question = second.choose(&screen, 0);
    assert_eq!(question.code, "hive.cloud-local-only-question");
    // The mark travels with the fact, so another service is never asked about it (OV170-428).
    assert!(
        !question.message.contains("quiet shell"),
        "{}",
        question.message
    );
    assert!(
        !question.message.contains("with spaces"),
        "{}",
        question.message
    );
}
