use std::path::{Path, PathBuf};

use hive_guard::{Danger, danger, is_one_of};

fn on(line: &str) -> Option<Danger> {
    let env = ["/work/app/.env", "/work/app/web/.env.local", "/home/me/.hive/projects"];
    let env = env.map(PathBuf::from);
    danger(line, Path::new("/work/app"), &env, &[PathBuf::from("/work/app/data/orders.db")])
}

#[test]
fn deleting_a_kept_file_is_seen_however_it_is_written() {
    for line in [
        "rm /home/me/.hive/projects/x/state.json",
        "rm .env",
        "rm -rf ./web",
        "cd web && rm -f .env.local",
        "rm -rf ../app",
        "rm -rf /work/app/",
        "rm -f .e*",
        "rm -rf *",
        "sudo rm -- '.env'",
        "ls; Remove-Item -Recurse -Force \"web\"",
        "test -f x || del .env",
        "FOO=1 /bin/rm .env",
        "find . | xargs echo; rm web/../.env",
    ] {
        assert!(matches!(on(line), Some(Danger::Deletes(_))), "{line}");
    }
}

#[test]
fn ordinary_commands_run() {
    for line in [
        "cat .env",
        "rm -rf target",
        "rm .env.example.bak",
        "echo 'rm .env'",
        "git commit -m 'rm .env && git reset --hard'",
        "cp .env.example .env",
        "echo A=1 >> .env",
        "rm -rf web/dist",
        "cat data/orders.db > copy.db",
        "grep -r 'rm -rf' .",
        "git reset HEAD~1",
        "git checkout main",
        "git checkout -b fix/x",
        "git restore --staged .",
        "git clean -nfd",
        "git switch main",
        "",
    ] {
        assert_eq!(on(line), None, "{line}");
    }
}

#[test]
fn a_locked_file_may_not_be_written_either() {
    for line in [
        "echo x > data/orders.db",
        "echo x >>data/orders.db",
        "cp empty.db data/orders.db",
        "mv data/orders.db /tmp/",
        "sed -i s/a/b/ data/orders.db",
        "cd data && truncate -s 0 orders.db",
    ] {
        assert!(matches!(on(line), Some(Danger::Writes(_))), "{line}");
    }
    assert!(matches!(on("rm data/orders.db"), Some(Danger::Deletes(_))));
}

#[test]
fn git_commands_that_throw_work_away_are_named() {
    for line in [
        "git reset --hard",
        "git -C /work/app reset --hard origin/main",
        "git checkout -- .",
        "git checkout -f main",
        "git restore .",
        "git switch --discard-changes main",
    ] {
        assert_eq!(on(line), Some(Danger::LosesChanges("/work/app".into())), "{line}");
    }
    assert_eq!(on("git clean -fdx"), Some(Danger::LosesUntracked("/work/app".into())));
}

#[test]
fn a_path_is_compared_by_what_it_means() {
    let files =
        [PathBuf::from("/work/app/data/orders.db"), PathBuf::from("/home/me/.hive/projects")];
    let on = |path: &str| is_one_of(Path::new(path), Path::new("/work/app"), &files);
    assert!(on("data/orders.db") && on("./web/../data/orders.db"));
    assert!(on("/home/me/.hive/projects/x/state.json"));
    assert!(!on("data/orders.db.bak") && !on("data"));
}
