//! OV170-358: why the official programs fail, from what they really print. The Supabase lines
//! follow version 3.8.0; names and identifiers are made up.

use super::*;
use crate::knowledge::cloud::cost::{creation_command, judge_supabase_organization, SupabasePage};
use crate::knowledge::cloud::credential::new_password;

fn why(printed: &str) -> CliFailure {
    failure(&Secret::new(printed.to_owned()))
}

fn supabase(code: &str, message: &str) -> String {
    let error = serde_json::json!({ "code": code, "message": message });
    serde_json::json!({ "_tag": "Error", "error": error }).to_string()
}

#[test]
fn a_missing_argument_is_a_wrong_call_and_no_limit_or_outage() {
    let printed = supabase(
        "ProjectsCreateMissingArgError",
        "non-interactive mode requires the following to be set: --db-password",
    );
    assert_eq!(
        why(&format!("{printed}\n\nTry again with --debug")),
        CliFailure::WrongCall
    );
    let option = supabase("UnrecognizedOption", "Unrecognized flag: --db-password");
    assert_eq!(why(&option), CliFailure::WrongCall);
}

#[test]
fn the_other_reasons_are_told_apart() {
    let limit = supabase(
        "ProjectsCreateUnexpectedStatusError",
        "Unexpected error creating project: {\"message\":\"The following organization members have reached their maximum limits for the number of active free projects\"}",
    );
    assert_eq!(why(&limit), CliFailure::FreeProjectsUsed);
    let offline = supabase(
        "ProjectsCreateNetworkError",
        "failed to create project: Transport",
    );
    assert_eq!(why(&offline), CliFailure::Unreachable);
    let signed_out = supabase("AccessTokenRequiredError", "Access token not provided.");
    assert_eq!(why(&signed_out), CliFailure::SignedOut);
    let region = supabase(
        "ProjectsCreateUnexpectedStatusError",
        "Unexpected error creating project: {\"message\":\"Invalid region\"}",
    );
    assert_eq!(
        why(&region),
        CliFailure::Other(Some("ProjectsCreateUnexpectedStatusError".to_owned()))
    );
    assert_eq!(why("ERROR: something"), CliFailure::Other(None));
    assert_eq!(why(""), CliFailure::Other(None));
}

/// What `npx` prints when it never starts the program: npm 9 and npm 10 for a new Windows user
/// without `%APPDATA%\npm`, and npm 11 without a registry.
#[test]
fn npm_that_never_started_the_program_is_told_apart() {
    for start in ["npm ERR!", "npm error"] {
        let printed = format!(
            "{start} code ENOENT\n{start} syscall lstat\n{start} path C:\\Users\\someone\\AppData\\Roaming\\npm\n{start} errno -4058\n{start} enoent ENOENT: no such file or directory, lstat 'C:\\Users\\someone\\AppData\\Roaming\\npm'\n"
        );
        assert_eq!(why(&printed), CliFailure::NpmFolderMissing);
    }
    let offline = "npm error code ENOTFOUND\r\nnpm error syscall getaddrinfo\r\n";
    assert_eq!(why(offline), CliFailure::Unreachable);
    let denied = why("npm error code EACCES\nnpm error syscall mkdir\n");
    assert_eq!(denied, CliFailure::Npm("EACCES".to_owned()));
    assert!(denied.is_refusal());
    // Only npm's own short names may reach a screen.
    assert_eq!(
        why("npm error code C:\\Users\\someone\n"),
        CliFailure::Other(None)
    );
}

#[test]
fn only_a_plain_name_leaves_the_output() {
    for code in ["Home of Kim", "a@b.example", "Hv7-abc", &"x".repeat(65)] {
        assert_eq!(
            why(&supabase(code, "no")),
            CliFailure::Other(None),
            "{code}"
        );
    }
}

#[test]
fn only_an_answered_refusal_rules_out_a_late_project() {
    assert!(!CliFailure::NoAnswer.is_refusal());
    assert!(!CliFailure::Unreachable.is_refusal());
    assert!(CliFailure::WrongCall.is_refusal());
}

#[test]
fn a_shortened_list_proves_nothing_about_a_missing_project() {
    let read = |text: &str| listed_whole(&Secret::new(text.to_owned())).map(|list| list.len());
    assert_eq!(read(r#"{"results":[{"id":"a"}],"totalCount":2}"#), None);
    assert_eq!(read(r#"{"results":[{"id":"a"}],"totalCount":1}"#), Some(1));
    assert_eq!(read(r#"{"projects":[]}"#), Some(0));
}

/// `projects create` of 3.8.0 needs these without a person at a terminal: the name,
/// `--org-id`, `--db-password` and `--region`; `--yes` stands for the user's confirmation.
#[test]
fn the_supabase_program_gets_everything_it_requires() {
    let plan = judge_supabase_organization(SupabasePage::FreePlan, "org-1");
    let password = new_password().unwrap();
    let command = creation_command(&plan, "eu-central-1", true)
        .unwrap()
        .with_database_password(Secret::new(password.clone()));
    let mut expected = vec!["projects", "create", "hive-knowledge", "--org-id", "org-1"];
    expected.extend([
        "--region",
        "eu-central-1",
        "--output-format",
        "json",
        "--yes",
    ]);
    expected.extend(["--db-password", password.as_str()]);
    assert_eq!(all_arguments(&command), expected);
    // Everything else that handles the command sees no password.
    assert!(!command.arguments().contains(&password));
    assert!(!format!("{command:?}").contains(&password));
}
