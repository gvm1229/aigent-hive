use std::path::{Path, PathBuf};

use hive_guard::{Danger, Guarded, calls, danger, is_one_of};

/// As if Git always had something to lose.
fn on(line: &str) -> Option<Danger> {
    on_if(line, true)
}

fn on_if(line: &str, lost: bool) -> Option<Danger> {
    let env = ["/work/app/.env", "/work/app/web/.env.local", "/home/me/.hive/projects"];
    let kept = env.map(PathBuf::from);
    let locked = [PathBuf::from("/work/app/data/orders.db")];
    let hidden = [PathBuf::from("/home/me/.hive/local/discord.json")];
    let guarded =
        Guarded { home: Path::new("/home/me"), kept: &kept, locked: &locked, hidden: &hidden };
    danger(line, Path::new("/work/app"), guarded, &|_| lost)
}

#[test]
fn a_command_that_loses_nothing_does_not_excuse_the_next() {
    for line in [
        "git reset --hard && rm .env",
        "git checkout -f main; rm -rf web",
        "git clean -fd && rm .env",
        "ls > out.txt; echo; rm .env",
    ] {
        assert!(matches!(on_if(line, false), Some(Danger::Deletes(_))), "{line}");
    }
    assert_eq!(on_if("git reset --hard", false), None);
}

#[test]
fn the_calls_of_a_program_are_found() {
    let found = calls("cd x && hive protect remove a.txt; echo 'hive protect'", "hive");
    assert_eq!(found, [["protect", "remove", "a.txt"]]);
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
        "git clean -fdx",
        "git clean -fdX",
        "git rm -f .env",
        "if [ -d web ]; then rm -rf web; fi",
        "exec rm .env",
        "! rm .env",
        "rm -rf ~/.hive",
        "rm -rf $HOME/.hive",
        "Remove-Item -Recurse -Force $env:USERPROFILE/.hive",
        "Remove-Item \"$PWD/.env\"",
        "bash -c 'rm .env'",
        "bash -lc \"cd web; rm .env.local\"",
        "cmd /c del .env",
        "powershell -NoProfile -Command \"Remove-Item .env\"",
        "Remove-Item .env,readme.md",
        "(cd web && ls); rm .env",
        "find . -name '.env*' -delete",
        "find web -exec rm {} +",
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
        "git clean -nfdx",
        "cp data/orders.db /tmp/backup.db",
        "cp data/orders.db data/orders.db.bak",
        "cp -r src/ .",
        "cp ../x/a.txt data/",
        "find . -name '*.tmp' -delete",
        "git stash && git reset --hard origin/main",
        "git commit -am wip && git reset --hard HEAD~1",
        "Remove-Item a.txt, b.txt",
        "cat > notes.md <<'EOF'\ngit reset --hard\nrm .env\nEOF",
        "git add -A && git commit -m wip && git reset --hard HEAD~1",
        "git checkout -- src/main.rs",
        "git rm --cached .env",
        "sed -n 's/i/x/p' data/orders.db",
        "bash build.sh",
        "rm",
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
        "sed -Ei s/a/b/ data/orders.db",
        "sed --in-place s/a/b/ data/orders.db",
        "perl -pi -e s/a/b/ data/orders.db",
        "dd if=/dev/zero of=data/orders.db",
        "echo x >| data/orders.db",
        "echo x &> data/orders.db",
        "cp /tmp/orders.db data/",
        "mv data /tmp/",
        "mv .env /tmp/gone",
        "git mv data/orders.db x.db",
        "git checkout HEAD~1 -- data/orders.db",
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
        "git restore -- '*.md'",
        "git worktree remove --force ../other",
        "git stash pop && git reset --hard",
        "git stash list && git reset --hard",
        "git stash push -- a.txt && git reset --hard",
        "git commit -m wip; git reset --hard HEAD~1",
        "git commit -a --dry-run; git reset --hard",
        "git switch --discard-changes main",
    ] {
        assert!(matches!(on(line), Some(Danger::LosesChanges(..))), "{line}");
    }
    assert_eq!(on("git clean -fd"), Some(Danger::LosesUntracked("/work/app".into())));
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

#[test]
fn a_hidden_file_may_not_be_named_however_it_is_written() {
    for line in [
        "cat /home/me/.hive/local/discord.json",
        "cat ~/.hive/local/dis*",
        "cd ~/.hive && head local/discord.json",
        "bash -c 'cat ~/.hive/local/discord.json'",
    ] {
        assert!(matches!(on(line), Some(Danger::Reads(_))), "{line}");
    }
    assert_eq!(on("cat > notes.md <<EOF\n~/.hive/local/discord.json\nEOF"), None);
    assert_eq!(on("ls ~/.hive/local"), None);
}
