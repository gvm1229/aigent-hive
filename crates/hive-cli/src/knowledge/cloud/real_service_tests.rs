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
fn a_new_supabase_project_gets_a_password_that_ends_at_once_and_is_kept_nowhere() {
    let mut used = Vec::new();
    for _ in 0..2 {
        let mut computer = Computer::new();
        let done = computer.connect("supabase");
        assert_eq!(created(&computer), 1);
        assert_eq!(computer.world.passwords.len(), 1);
        assert!(!computer.world.password_in_use);
        // `run` looks for the start of every made-up and generated secret in all results,
        // arguments, records and settings. The key store holds only the key of the data API.
        let password = computer.world.passwords[0].clone();
        assert!(password.len() >= 32);
        let keys = computer.world.keys.0.borrow();
        assert!(keys.values().all(|key| *key != password));
        assert!(
            !done.message.contains("database password"),
            "{}",
            done.message
        );
        assert!(
            !computer
                .records()
                .connection()
                .unwrap()
                .password_was_visible
        );
        used.push(password);
    }
    assert_ne!(used[0], used[1]);
}

#[test]
fn a_password_that_could_not_be_replaced_is_said_and_replaced_later() {
    let mut computer = Computer::new();
    computer.world.keep_password = true;
    let done = computer.connect("supabase");
    assert!(
        done.message
            .contains("not replaced the database password of the new project"),
        "{}",
        done.message
    );
    assert!(computer.world.password_in_use);
    computer.world.keep_password = false;
    let again = computer.run("connect --provider supabase");
    assert_eq!(again.code, "hive.cloud-connected");
    assert!(
        !again.message.contains("database password"),
        "{}",
        again.message
    );
    assert!(!computer.world.password_in_use);
    assert_eq!(created(&computer), 1);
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
    computer.world.password_in_use = true;
    let screen = computer.run("connect --provider supabase");
    let step = computer.choose(&screen, 0);
    let done = computer.choose(&step, 0);
    assert_eq!(done.code, "hive.cloud-connected", "{}", done.message);
    assert!(computer.world.password_in_use);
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
    assert_eq!(second.run("status").data.unwrap()["held"], 1);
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
    assert_eq!(
        status.data.as_ref().unwrap()["held"],
        1,
        "{}",
        status.message
    );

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
    assert!(
        question.message.contains("quiet shell"),
        "{}",
        question.message
    );
    assert!(
        !question.message.contains("with spaces"),
        "{}",
        question.message
    );
}
