//! Whether a finished task's local branch is already merged (OV170-317).

use super::Checkout;
use std::process::Stdio;

/// The remote bases a merged pull request's commits reach.
const BASES: [&str; 3] = ["origin/develop", "origin/main", "origin/HEAD"];

fn git_succeeds(checkout: &Checkout, arguments: &[&str]) -> bool {
    let Some(common) = &checkout.git_common else {
        return false;
    };
    let mut command = crate::user_install::git_command();
    command
        .arg("--git-dir")
        .arg(common)
        .args(arguments)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

/// The remote base that holds every commit of `branch`, when origin also has no branch of that
/// name as of the last fetch. `None` keeps the slot: origin still has it, a commit is not
/// merged (a squash merge included), or Git cannot answer.
pub(super) fn merged_into(checkout: &Checkout, branch: &str) -> Option<&'static str> {
    let remote = format!("refs/remotes/origin/{branch}");
    // `show-ref` exits 1 for a missing ref; any other failure also fails `merge-base`.
    if git_succeeds(checkout, &["show-ref", "--verify", "--quiet", &remote]) {
        return None;
    }
    let local = format!("refs/heads/{branch}");
    BASES.into_iter().find(|base| {
        git_succeeds(
            checkout,
            &[
                "merge-base",
                "--is-ancestor",
                &local,
                &format!("refs/remotes/{base}"),
            ],
        )
    })
}
