//! OV170-420, OV170-422: files the user puts in the plugin copy an app made for itself, and the
//! names of every saved file. The apps here delete and copy that folder as the real ones do.
use super::uninstall_repair::{app_copy, assert_removed, everything, installed, uninstall};
use super::*;
use crate::user_install::backup::skipped::NoRead;

const NOTE: &str = "skills/ship/my-note.md";
const LIST: &str = ".hive/backups/user-edits/saved.json";

/// Codex deletes its whole folder of the plugin. Claude Code marks an old version folder and
/// replaces the one of the version it installs.
struct RealApps {
    apps: EveryHostRunner,
    home: PathBuf,
}

impl RealApps {
    fn new(home: &Path, apps: EveryHostRunner) -> Self {
        Self {
            apps,
            home: home.to_path_buf(),
        }
    }

    fn cache(&self, host: UserHost) -> PathBuf {
        self.home.join(format!(
            ".{}/plugins/cache/aigent-hive/aigent-hive",
            host.as_str()
        ))
    }

    fn drop_codex(&self) {
        let cache = self.cache(UserHost::Codex);
        if cache.exists() {
            fs::remove_dir_all(cache).expect("Codex deletes its copy");
        }
    }
}

impl CommandRunner for RealApps {
    fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
        self.apps.qualify(program)
    }

    fn run(
        &self,
        program: &QualifiedExecutable,
        arguments: &[&str],
        timeout: Duration,
        output_limit: usize,
    ) -> Result<CommandOutput, SensorError> {
        let output = self.apps.run(program, arguments, timeout, output_limit)?;
        let antigravity = *self.apps.antigravity_asked.lock().expect("asked host");
        if output.success && !antigravity {
            match arguments {
                ["plugin", "remove", ..] => self.drop_codex(),
                ["plugin", "add", ..] => {
                    self.drop_codex();
                    host_copies_plugin(&self.home, UserHost::Codex, env!("CARGO_PKG_VERSION"));
                }
                ["plugin", "uninstall", ..] => {
                    for folder in fs::read_dir(self.cache(UserHost::Claude))
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|entry| entry.path().is_dir())
                    {
                        fs::write(folder.path().join(".orphaned_at"), "1").expect("mark");
                    }
                }
                ["plugin", "install", ..] => {
                    host_copies_plugin(&self.home, UserHost::Claude, env!("CARGO_PKG_VERSION"));
                }
                _ => {}
            }
        }
        Ok(output)
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    fs::write(path, text).expect("file of the user");
}

fn run(
    home: &Path,
    operation: UserOperation,
    hosts: &[UserHost],
    mode: UserMode,
    runner: &impl CommandRunner,
) -> ActionResult {
    let command = UserCommandArguments {
        hosts: hosts.to_vec(),
        mode,
        user_root: home.canonicalize().expect("canonical root"),
    };
    let result = execute_command(operation, &command, runner);
    assert_eq!(result.exit_code, 0, "{mode:?}: {}", result.message);
    result
}

fn update(home: &Path, hosts: &[UserHost], runner: &impl CommandRunner) -> ActionResult {
    run(home, UserOperation::Update, hosts, UserMode::Apply, runner)
}

fn home_of(hosts: &[UserHost]) -> (tempfile::TempDir, RealApps) {
    let (temporary, apps) = installed(hosts);
    let runner = RealApps::new(temporary.path(), apps);
    (temporary, runner)
}

/// Where these bytes are kept, below the user folder.
fn kept(home: &Path, text: &str) -> Vec<String> {
    everything(home)
        .into_iter()
        .filter(|(path, bytes)| {
            bytes == text.as_bytes()
                && (path.starts_with(user_edits::FOLDER) || path.starts_with(".hive/quarantine/"))
        })
        .map(|(path, _)| path)
        .collect()
}

fn listed(home: &Path) -> Vec<(String, String)> {
    let list: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join(LIST)).expect("list")).expect("JSON");
    let text = |value: &serde_json::Value| value.as_str().expect("text").to_owned();
    list["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|file| (text(&file["path"]), text(&file["copy"])))
        .collect()
}

/// One app alone, and all three together.
fn host_sets() -> Vec<Vec<UserHost>> {
    let mut sets = EVERY_HOST.map(|host| vec![host]).to_vec();
    sets.push(EVERY_HOST.to_vec());
    sets
}

fn assert_saved_and_named(home: &Path, result: &ActionResult, texts: &[(String, String)]) {
    for (path, text) in texts {
        let places = kept(home, text);
        assert!(!places.is_empty(), "lost: {path}");
        let shown = path.rsplit("aigent-hive/").next().expect("name");
        assert!(
            result.message.contains(shown),
            "{path} is not named: {}",
            result.message
        );
        assert!(
            places.iter().any(|place| {
                let name = place.strip_prefix(".hive/backups/user-edits/");
                result.message.contains(name.unwrap_or(place))
            }),
            "no place of {path}: {}",
            result.message
        );
    }
}

/// Files the user added: beside Hive's, in folders of their own, beside the version folder.
fn add_files(home: &Path, hosts: &[UserHost]) -> Vec<(String, String)> {
    let mut texts = Vec::new();
    for host in hosts {
        let copy = app_copy(home, *host);
        for relative in [NOTE, "mine/deep/er/notes.txt", "top.txt"] {
            let text = format!("mine {} {relative}\n", host.as_str());
            write(&copy.join(relative), &text);
            let path = copy.join(relative);
            texts.push((portable(path.strip_prefix(home).expect("below home")), text));
        }
    }
    texts
}

#[test]
fn an_update_saves_and_names_what_the_user_added_to_an_apps_copy() {
    saves_and_names_added_files(UserOperation::Update, &EVERY_HOST.map(|host| vec![host]));
}

#[test]
fn every_app_together_saves_and_names_what_the_user_added() {
    saves_and_names_added_files(UserOperation::Update, &[EVERY_HOST.to_vec()]);
}

#[test]
fn a_reinstall_saves_and_names_what_the_user_added_to_an_apps_copy() {
    saves_and_names_added_files(UserOperation::Install, &[EVERY_HOST.to_vec()]);
}

fn saves_and_names_added_files(operation: UserOperation, sets: &[Vec<UserHost>]) {
    for hosts in sets {
        let (temporary, runner) = home_of(hosts);
        let home = temporary.path();
        let texts = add_files(home, hosts);
        let before = everything(home);
        let preview = run(home, operation, hosts, UserMode::DryRun, &runner);
        assert_eq!(everything(home), before, "a preview writes nothing");
        for (path, _) in &texts {
            let shown = path.rsplit("aigent-hive/").next().expect("name");
            let top = shown.split('/').next().expect("first part");
            assert!(preview.message.contains(top), "{}", preview.message);
        }
        let result = run(home, operation, hosts, UserMode::Apply, &runner);
        for (path, text) in &texts {
            assert!(!kept(home, text).is_empty(), "lost: {path}");
        }
        let caches = texts
            .iter()
            .filter(|(path, _)| path.contains("/cache/"))
            .cloned()
            .collect::<Vec<_>>();
        assert_saved_and_named(home, &result, &caches);
        for (_, text) in &caches {
            let places = kept(home, text);
            assert!(places[0].starts_with(user_edits::FOLDER), "{places:?}");
        }
        // Only once.
        let again = run(home, operation, hosts, UserMode::Apply, &runner);
        let data = again.data.expect("data");
        assert!(data.get("saved_user_files").is_none(), "{data}");
        assert!(!again.message.contains("my-note.md"), "{}", again.message);
        // The same file put back is lost again without a new look.
        for (path, text) in &caches {
            write(&home.join(path), text);
        }
        let third = run(home, operation, hosts, UserMode::Apply, &runner);
        assert_saved_and_named(home, &third, &caches);
    }
}

/// The app already loads a newer version folder and the older one still holds the file. The old
/// folder's own Hive files are nobody's additions.
#[test]
fn files_in_an_older_version_folder_are_saved_too() {
    for host in CACHE_HOSTS {
        let (temporary, runner) = home_of(&[host]);
        let home = temporary.path();
        let old = host_copies_plugin(home, host, "0.16.9");
        write(
            &old.join(".claude-plugin/plugin.json"),
            "{\"version\":\"0.16.9\"}",
        );
        write(&old.join(".orphaned_at"), "1");
        write(&old.join(NOTE), "in the old folder\n");
        write(&old.with_file_name("beside.txt"), "beside the versions\n");
        let result = update(home, &[host], &runner);
        for text in ["in the old folder\n", "beside the versions\n"] {
            assert_eq!(kept(home, text).len(), 1, "{text}: {}", result.message);
        }
        assert!(result.message.contains("0.16.9/skills/ship/my-note.md"));
        let names = listed(home);
        assert!(
            names.iter().all(|(path, _)| !path.contains("orphaned")),
            "{names:?}"
        );
        // It stays where it is while the app keeps the folder, and is not named again.
        let again = update(home, &[host], &runner);
        assert!(!again.message.contains("my-note"), "{}", again.message);
    }
}

/// Changed and added files together, more than an update used to show.
#[test]
fn every_changed_and_added_file_is_named_once_and_a_removal_names_the_copies() {
    let skills = [
        PRODUCT_UPDATE,
        "skills/user-setup/SKILL.md",
        "docs/migrations/0.17.0.md",
    ];
    let (temporary, runner) = home_of(&EVERY_HOST);
    let home = temporary.path();
    let mut texts = Vec::new();
    for host in EVERY_HOST {
        for (index, skill) in skills.iter().enumerate() {
            // One in the folder Hive installs from, the others in the copy the app loads.
            let path = if index == 0 {
                home.join(plugin_file(host, skill))
            } else {
                app_copy(home, host).join(skill)
            };
            let bytes = append(&path, &format!("{} line {index}", host.as_str()));
            let text = String::from_utf8(bytes).expect("text");
            texts.push((plugin_file(host, skill), text));
        }
    }
    let added = add_files(home, &CACHE_HOSTS);
    // Antigravity's own folder: the update moves this one.
    write(
        &app_copy(home, UserHost::Antigravity).join("moved.txt"),
        "moved\n",
    );
    let preview = run(
        home,
        UserOperation::Update,
        &EVERY_HOST,
        UserMode::DryRun,
        &runner,
    );
    let planned = preview.data.as_ref().expect("data")["files_to_save"]
        .as_array()
        .expect("planned files")
        .len();
    assert_eq!(planned, texts.len() + added.len(), "{}", preview.message);
    let result = update(home, &EVERY_HOST, &runner);
    texts.extend(added);
    assert_saved_and_named(home, &result, &texts);
    let again = update(home, &EVERY_HOST, &runner);
    let data = again.data.expect("data");
    assert!(data.get("saved_user_files").is_none(), "{data}");

    let before = everything(home);
    let shown = uninstall::run_for_test(home, "--dry-run", &runner).expect("preview");
    assert_eq!(everything(home), before);
    assert_saved_and_named(home, &shown, &texts);
    let removed = uninstall(home, &runner);
    assert_removed(home, &EVERY_HOST, &removed, "all");
    assert_saved_and_named(home, &removed, &texts);
    let moved = kept(home, "moved\n");
    assert!(moved[0].starts_with(".hive/quarantine/"), "{moved:?}");
    assert!(removed.message.contains(&moved[0]), "{}", removed.message);
    let copies = &removed.data.as_ref().expect("data")["saved_copies"];
    for file in copies.as_array().expect("copies") {
        let copy = file["copy"].as_str().expect("copy");
        assert!(home.join(copy).is_file(), "{copy}");
    }
}

/// OV170-422: an earlier Hive saved changes and named none of them.
#[test]
fn changes_an_earlier_hive_saved_silently_are_named_by_the_next_result() {
    let (temporary, runner) = home_of(&EVERY_HOST);
    let home = temporary.path();
    for host in EVERY_HOST {
        append(&home.join(plugin_file(host, PRODUCT_UPDATE)), host.as_str());
    }
    update(home, &EVERY_HOST, &runner);
    fs::remove_file(home.join(LIST)).expect("no list yet");
    let result = update(home, &EVERY_HOST, &runner);
    assert_eq!(
        result.data.expect("data")["saved_user_files"]["count"],
        3,
        "{}",
        result.message
    );
}

#[test]
fn a_removal_saves_what_the_user_added_to_an_apps_copy() {
    for hosts in host_sets() {
        let (temporary, runner) = home_of(&hosts);
        let home = temporary.path();
        let texts = add_files(home, &hosts);
        let before = everything(home);
        let preview = uninstall::run_for_test(home, "--dry-run", &runner).expect("preview");
        assert_eq!(everything(home), before);
        for (path, _) in texts.iter().filter(|(path, _)| path.contains("/cache/")) {
            let shown = path.rsplit("aigent-hive/").next().expect("name");
            assert!(preview.message.contains(shown), "{}", preview.message);
        }
        let result = uninstall(home, &runner);
        assert_removed(home, &hosts, &result, "added");
        for (path, text) in &texts {
            assert!(!kept(home, text).is_empty(), "lost: {path}");
        }
        let caches = texts
            .into_iter()
            .filter(|(path, _)| path.contains("/cache/"))
            .collect::<Vec<_>>();
        assert_saved_and_named(home, &result, &caches);
    }
}

/// A failed install that is undone, a damaged record and a whole reinstall ask the app to drop
/// its copy as well.
#[test]
fn a_repair_and_a_rollback_save_added_files() {
    for host in CACHE_HOSTS {
        for damage in DAMAGES {
            let (temporary, runner) = home_of(&[host]);
            let home = temporary.path();
            write(&app_copy(home, host).join(NOTE), "before the repair\n");
            break_record(home, host, damage);
            let result = run(
                home,
                UserOperation::Install,
                &[host],
                UserMode::Apply,
                &runner,
            );
            assert_eq!(kept(home, "before the repair\n").len(), 1, "{damage}");
            assert!(
                result.message.contains(NOTE),
                "{damage}: {}",
                result.message
            );
        }
    }
    let (temporary, mut runner) = home_of(&[UserHost::Codex]);
    let home = temporary.path();
    write(&app_copy(home, UserHost::Codex).join(NOTE), "rolled back\n");
    runner.apps.plugins.sabotage = HostSabotage::DeleteInstalledSkill;
    let command = UserCommandArguments {
        hosts: vec![UserHost::Codex],
        mode: UserMode::Apply,
        user_root: home.canonicalize().expect("canonical root"),
    };
    let failed = execute_command(UserOperation::Update, &command, &runner);
    assert_ne!(failed.exit_code, 0, "{}", failed.message);
    assert_eq!(kept(home, "rolled back\n").len(), 1);
    assert!(failed.message.contains(NOTE), "{}", failed.message);
}

/// A file with the name of one that this Hive ships for the first time, in the app's copy only.
#[test]
fn an_added_file_where_a_new_hive_file_belongs_is_saved() {
    const NEW: &str = "docs/migrations/0.17.0.md";
    for host in CACHE_HOSTS {
        let temporary = installed_0_16_1_everywhere();
        let home = temporary.path();
        let copy = host_copies_plugin(home, host, "0.16.1");
        assert!(!copy.join(NEW).exists());
        write(&copy.join(NEW), "mine, not Hive's\n");
        let apps = EveryHostRunner::new(home);
        let runner = RealApps::new(home, apps);
        let result = update(home, &[host], &runner);
        assert_eq!(kept(home, "mine, not Hive's\n").len(), 1);
        assert!(result.message.contains(NEW), "{}", result.message);
        let names = listed(home);
        assert_eq!(names.len(), 1, "Hive's own files are not named: {names:?}");
    }
}

/// What cannot be copied moves unread: no right to read it, a link, a huge file, a folder in the
/// place of a Hive file. A link's target stays.
#[test]
fn an_added_item_that_cannot_be_copied_is_moved_and_named() {
    for host in CACHE_HOSTS {
        let (temporary, runner) = home_of(&[host]);
        let home = temporary.path();
        let copy = app_copy(home, host);
        let foreign = tempdir().expect("foreign folder");
        write(&foreign.path().join("notes.txt"), "elsewhere\n");
        write(&copy.join("denied.txt"), "denied\n");
        let denied = NoRead::new(&copy.join("denied.txt"));
        crate::test_directory_link(
            foreign.path(),
            &copy.join("linked").components().collect::<PathBuf>(),
        );
        let huge = fs::File::create(copy.join("huge.bin")).expect("huge");
        huge.set_len(MAX_USER_FILE_BYTES + 1).expect("size");
        drop(huge);
        fs::remove_file(copy.join(PRODUCT_UPDATE)).expect("Hive's file");
        write(&copy.join(PRODUCT_UPDATE).join("inside.txt"), "inside\n");
        let result = update(home, &[host], &runner);
        assert_eq!(
            fs::read(foreign.path().join("notes.txt")).expect("target"),
            b"elsewhere\n"
        );
        let place_of = |name: &str| {
            listed(home)
                .into_iter()
                .find(|(path, _)| path.ends_with(name))
                .unwrap_or_else(|| panic!("{name} is not listed"))
                .1
        };
        let mut names = vec!["linked", "huge.bin"];
        // The account of a test may read every file, as root does.
        if let Some(mut denied) = denied {
            denied.moved_to(home.join(place_of("denied.txt")));
            names.push("denied.txt");
        }
        for name in names {
            let place = place_of(name);
            assert!(place.starts_with(".hive/quarantine/"), "{place}");
            assert!(home.join(&place).symlink_metadata().is_ok(), "{place}");
            assert!(result.message.contains(&place), "{}", result.message);
        }
        assert_eq!(kept(home, "inside\n").len(), 1);
    }
}

/// A file that another program holds so that it can be neither read nor moved: the app is
/// skipped and keeps its copy, and a removal does not start.
#[cfg(windows)]
#[test]
fn a_held_file_in_an_apps_copy_stops_that_app_only() {
    use std::os::windows::fs::OpenOptionsExt;
    let hosts = [UserHost::Codex, UserHost::Antigravity];
    let (temporary, runner) = home_of(&hosts);
    let home = temporary.path();
    let note = app_copy(home, UserHost::Codex).join(NOTE);
    write(&note, "held\n");
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&note)
        .expect("hold");
    let result = update(home, &hosts, &runner);
    assert_eq!(
        result.data.expect("data")["unverified_hosts"],
        json!(["codex"])
    );
    let refused = uninstall(home, &runner);
    assert_eq!(refused.exit_code, 3, "{}", refused.message);
    assert_eq!(refused.code, "hive.user-uninstall-files-in-use");
    assert!(
        refused.message.contains("my-note.md"),
        "{}",
        refused.message
    );
    drop(handle);
    assert_eq!(fs::read(&note).expect("still there"), b"held\n");
    let result = uninstall(home, &runner);
    assert_removed(home, &hosts, &result, "released");
    assert_eq!(kept(home, "held\n").len(), 1);
}

/// OV170-422: Antigravity holds a file of its plugin folder. Nothing is deleted, whichever way
/// the file is held, and the removal finishes once it is closed.
#[cfg(windows)]
#[test]
fn a_removal_is_refused_while_an_antigravity_file_is_held() {
    use std::os::windows::fs::OpenOptionsExt;
    for place in [ANTIGRAVITY_STAGE_RELATIVE, ANTIGRAVITY_SOURCE_RELATIVE] {
        for share in [0, 1, 3] {
            let context = format!("{place} {share}");
            let (temporary, runner) = home_of(&EVERY_HOST);
            let home = temporary.path();
            let texts = add_files(home, &EVERY_HOST);
            let file = home.join(place).join(PRODUCT_UPDATE);
            let before = everything(home);
            let handle = fs::OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(&file)
                .expect("hold");
            let refused = uninstall(home, &runner);
            assert_eq!(refused.exit_code, 3, "{context}: {}", refused.message);
            assert_eq!(refused.code, "hive.user-uninstall-files-in-use");
            assert!(refused.message.contains(place), "{}", refused.message);
            assert!(refused.next_action.is_some(), "{context}");
            drop(handle);
            assert_eq!(everything(home), before, "{context}");
            let result = uninstall(home, &runner);
            assert_removed(home, &EVERY_HOST, &result, &context);
            for (path, text) in &texts {
                assert!(!kept(home, text).is_empty(), "lost: {path}");
            }
        }
    }
}

/// Codex removes its plugin while another program opens a Hive file.
#[cfg(windows)]
struct HeldLater {
    apps: RealApps,
    file: PathBuf,
    handle: Mutex<Option<fs::File>>,
}

#[cfg(windows)]
impl CommandRunner for HeldLater {
    fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
        self.apps.qualify(program)
    }

    fn run(
        &self,
        program: &QualifiedExecutable,
        arguments: &[&str],
        timeout: Duration,
        output_limit: usize,
    ) -> Result<CommandOutput, SensorError> {
        use std::os::windows::fs::OpenOptionsExt;
        if matches!(arguments, ["plugin", "remove", ..]) {
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&self.file)
                .expect("hold");
            *self.handle.lock().expect("handle") = Some(file);
        }
        self.apps.run(program, arguments, timeout, output_limit)
    }
}

/// A file that is opened after the removal began: the result names it, stays pending, and the
/// saved operation ends the removal once the file is closed.
#[cfg(windows)]
#[test]
fn a_removal_that_a_held_file_stops_half_way_goes_on_later() {
    let hosts = [UserHost::Codex];
    let (temporary, apps) = home_of(&hosts);
    let home = temporary.path();
    let texts = add_files(home, &hosts);
    let runner = HeldLater {
        file: home.join(plugin_file(UserHost::Codex, PRODUCT_UPDATE)),
        apps,
        handle: Mutex::new(None),
    };
    let stopped = uninstall(home, &runner);
    assert_eq!(
        (stopped.exit_code, stopped.status),
        (2, "pending"),
        "{}",
        stopped.message
    );
    let path = plugin_file(UserHost::Codex, PRODUCT_UPDATE);
    assert!(stopped.message.contains(&path), "{}", stopped.message);
    assert!(stopped
        .next_action
        .as_ref()
        .is_some_and(|next| next.contains("--resume")));
    let data = stopped.data.as_ref().expect("data");
    assert_eq!(data["files_in_use"], json!([path]));
    assert_saved_and_named(home, &stopped, &texts);
    runner.handle.lock().expect("handle").take();
    let done = uninstall(home, &runner.apps);
    assert_removed(home, &hosts, &done, "closed");
    assert_saved_and_named(home, &done, &texts);
}
