//! OV170-346: which differences from the installed record are the user's, and which prove that an
//! upgrade stopped part-way.
use super::*;
use repair::{project_stall, StallReason};

pub(super) const HOSTS: [&str; 3] = ["codex", "claude", "antigravity"];
const OLDER: &str = "\nOlder sentence.\n";

/// The package that wrote the installed record; `None` is a development build.
pub(super) type Package = Option<u32>;

pub(super) fn settled(host: &str) -> (tempfile::TempDir, PathBuf) {
    let temporary = tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap().join("project");
    fs::create_dir_all(&root).unwrap();
    project_fixture_for_host(
        &root,
        vec!["prompt-refine".to_owned(), "project-setup".to_owned()],
        host,
    );
    let cap = target_dir(&root);
    let empty = hive_render::skill_delivery::VerifiedPlugins::default();
    apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
    commit_all(&root);
    sync::sync(&root).unwrap();
    commit_all(&root);
    (temporary, root)
}

pub(super) fn managed(root: &Path, kind: &str) -> Vec<String> {
    let ledger = read_base_ledger(&target_dir(root), None).unwrap().unwrap();
    ledger
        .files
        .into_iter()
        .filter(|file| file.kind == kind)
        .map(|file| file.path)
        .collect()
}

fn text(root: &Path, path: &str) -> String {
    String::from_utf8(lf_line_ends(fs::read(root.join(path)).unwrap())).unwrap()
}

/// Put the project back to what an earlier package left: that package wrote another text into
/// every directive and into the header of every Skill, and nobody touched those files unless they
/// already differed.
pub(super) fn written_by(root: &Path, package: Package) {
    unfold_project_settings(root).unwrap();
    let base = root.join(BASE_PATH);
    let mut ledger: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
    for file in ledger["files"].as_array_mut().unwrap() {
        let path = file["path"].as_str().unwrap().to_owned();
        let current = file["content"].as_str().unwrap().to_owned();
        let older = match file["kind"].as_str().unwrap() {
            "directive" => format!("{current}{OLDER}"),
            "skill" if path.ends_with("/SKILL.md") => {
                current.replacen("\ndescription: ", "\ndescription: Older. ", 1)
            }
            _ => continue,
        };
        if root.join(&path).is_file() && text(root, &path) == current {
            fs::write(root.join(&path), &older).unwrap();
        }
        file["content_digest"] = json!(sha256_digest(older.as_bytes()));
        file["content"] = json!(older);
    }
    fs::write(&base, serde_json::to_vec(&ledger).unwrap()).unwrap();
    let product = env!("CARGO_PKG_VERSION");
    if let Some(number) = package {
        mark_base_from_package(root, &format!("{product}-test.{number}"));
    } else {
        mark_base_from_package(root, product);
        let bytes = sync::untrusted_base(&fs::read(&base).unwrap()).unwrap();
        fs::write(&base, bytes).unwrap();
    }
    record_project_settings(root).unwrap();
    commit_all(root);
}

/// A Skill that the earlier package installed and this Hive retired.
fn add_retired_skill(root: &Path) -> &'static str {
    let path = ".agents/skills/multi-goal/SKILL.md";
    let content = "---\nname: multi-goal\ndescription: former\n---\n";
    fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    fs::write(root.join(path), content).unwrap();
    unfold_project_settings(root).unwrap();
    let base = root.join(BASE_PATH);
    let mut ledger: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
    let files = ledger["files"].as_array_mut().unwrap();
    files.push(json!({"path": path, "kind": "skill", "content": content,
        "content_digest": sha256_digest(content.as_bytes())}));
    files.sort_by(|left, right| left["path"].as_str().cmp(&right["path"].as_str()));
    fs::write(&base, serde_json::to_vec(&ledger).unwrap()).unwrap();
    mark_base_from_package(root, &format!("{}-test.1", env!("CARGO_PKG_VERSION")));
    record_project_settings(root).unwrap();
    commit_all(root);
    path
}

/// Nothing names the project as stopped: the judgement, `hive doctor` and the session start.
pub(super) fn assert_not_stalled(root: &Path, case: &str) {
    assert_eq!(project_stall(root), None, "{case}");
    assert_eq!(repair_notice::stalled_projects(root, None), [], "{case}");
    assert_eq!(repair_notice::session_text(root), None, "{case}");
}

/// The ordinary sync moves the project forward, and `--check` then agrees with every file.
fn assert_syncs(root: &Path, case: &str) -> ProjectResult {
    assert_not_stalled(root, case);
    let synced = sync::sync(root).unwrap_or_else(|error| panic!("{case}: {error}"));
    assert_eq!(synced.code, "hive.project-synced", "{case}: {synced:?}");
    commit_all(root);
    assert_not_stalled(root, case);
    synced
}

fn add_line(root: &Path, path: &str) -> Vec<u8> {
    let mut bytes = fs::read(root.join(path)).unwrap();
    bytes.extend_from_slice(b"\nOur team's own rule.\n");
    fs::write(root.join(path), &bytes).unwrap();
    bytes
}

fn skill(root: &Path) -> String {
    managed(root, "skill")
        .into_iter()
        .find(|path| path.ends_with("/SKILL.md"))
        .unwrap()
}

#[test]
fn recorded_overrides_are_kept_and_never_called_a_stopped_upgrade() {
    for host in HOSTS {
        for package in [Some(1), None] {
            let case = format!("{host} {package:?}");
            let (_keep, root) = settled(host);
            let directives = managed(&root, "directive");
            let edited = [skill(&root), directives[0].clone()];
            let mine: Vec<_> = edited.iter().map(|path| add_line(&root, path)).collect();
            // The Hive block of AGENTS.md is an override too when only its text was formatted.
            let agents = text(&root, "AGENTS.md").replacen("\n- ", "\n-  ", 1);
            fs::write(root.join("AGENTS.md"), &agents).unwrap();
            commit_all(&root);
            sync::sync(&root).unwrap();
            commit_all(&root);
            assert!(sync::check(&root).is_ok(), "{case}");

            // A second bump of the package finds the same differences again.
            for bump in [package, Some(2)] {
                let case = format!("{case} -> {bump:?}");
                written_by(&root, bump);
                assert!(text(&root, &directives[1]).ends_with(OLDER), "{case}");
                assert_syncs(&root, &case);
                for (path, bytes) in edited.iter().zip(&mine) {
                    assert_eq!(&fs::read(root.join(path)).unwrap(), bytes, "{case} {path}");
                }
                assert_eq!(text(&root, "AGENTS.md"), agents, "{case}");
                assert!(!text(&root, &directives[1]).contains(OLDER), "{case}");
                assert!(sync::check(&root).is_ok(), "{case}");
            }
        }
    }
}

#[test]
fn an_unrecorded_edit_is_the_users_and_is_recorded() {
    let (_keep, root) = settled("codex");
    let edited = managed(&root, "directive")[0].clone();
    let mine = add_line(&root, &edited);
    written_by(&root, Some(1));
    let synced = assert_syncs(&root, "unrecorded");
    assert!(synced.message.contains(&edited), "{}", synced.message);
    assert_eq!(fs::read(root.join(&edited)).unwrap(), mine);
    assert!(sync::check(&root).is_ok());
}

/// What a machine finds when its host plugin is installed and enabled.
fn host_plugin(host: &str) -> hive_render::skill_delivery::VerifiedPlugins {
    let projection = match host {
        "claude" => hive_projection::Host::Claude,
        "antigravity" => hive_projection::Host::Antigravity,
        _ => hive_projection::Host::Codex,
    };
    let skills = hive_projection::project_default_skills().unwrap();
    let files = hive_projection::compile_user_projection(projection, &skills, &[])
        .unwrap()
        .files;
    hive_render::skill_delivery::VerifiedPlugins::for_host(host, files)
}

/// A new project of a user whose host plugin provides every Skill: no Skill file in the project.
fn compact(host: &str) -> (tempfile::TempDir, PathBuf) {
    let temporary = tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap().join("project");
    fs::create_dir_all(&root).unwrap();
    let skills = hive_projection::project_default_skills().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/setup");
    let mut answers: Value =
        serde_yaml::from_slice(&fs::read(fixture.join("answers-no-role-no-hook.yml")).unwrap())
            .unwrap();
    answers["primary_host"] = json!(host);
    let input = temporary.path().join("answers.yml");
    fs::write(&input, serde_json::to_vec(&answers).unwrap()).unwrap();
    hive_render::execute_setup(&hive_render::SetupRequest {
        target: &root,
        answers: &input,
        capabilities: &fixture.join(match host {
            "claude" => "capabilities-claude-host-native.json",
            "antigravity" => "capabilities-antigravity-absent.json",
            _ => "capabilities-codex-host-native.json",
        }),
        mode: hive_render::SetupMode::Apply,
        reconfigure_roles: BTreeSet::new(),
        global_preferences: Some(hive_render::GlobalProjectPreferences {
            codex_plugin_files: host_plugin(host),
            interface_language: "en".to_owned(),
            wiki_enabled: true,
            wiki_backend: "markdown".to_owned(),
            wiki_language: "both".to_owned(),
            persona_id: "balanced".to_owned(),
            persona_custom_description: None,
            selected_project_skills: skills,
            usage_monitor_enabled: true,
            codexbar_fallback_enabled: false,
            discord_notice_enabled: false,
            discord_channel_id: None,
            discord_message_fields: vec!["remaining-usage".to_owned()],
            usage_stop_remaining_percent: 20,
        }),
    })
    .unwrap();
    commit_all(&root);
    (temporary, root)
}

fn provider_record(root: &Path) -> Value {
    let bytes = hive_render::project_skill_provider_bytes_in(&target_dir(root)).unwrap();
    serde_json::from_slice(&bytes.unwrap()).unwrap()
}

fn has_skill_files(root: &Path) -> bool {
    [".agents/skills", ".claude/skills"]
        .iter()
        .any(|folder| root.join(folder).exists())
}

/// The Skills a host plugin provides are absent on purpose. The sync leaves them to the plugin,
/// whatever this machine can see of it.
#[test]
fn skills_a_host_plugin_provides_are_no_stopped_upgrade() {
    for host in HOSTS {
        for package in [Some(1), None] {
            let (_keep, root) = compact(host);
            for bump in [package, Some(2)] {
                let case = format!("{host} {package:?} -> {bump:?}");
                assert!(!has_skill_files(&root), "{case}");
                written_by(&root, bump);
                assert!(!managed(&root, "skill").is_empty(), "{case}");
                assert_syncs(&root, &case);
                assert!(!has_skill_files(&root), "{case}");
                let checked = sync::check(&root);
                assert!(checked.is_ok(), "{case}: {checked:?}");
                assert_eq!(
                    sync::sync(&root).unwrap().code,
                    "hive.project-sync-current",
                    "{case}"
                );
            }
        }
    }
}

/// OV170-352: `hive project upgrade` looks for the host plugin itself. When it finds none, a
/// compact project gets its shared Skills back in this Hive's text; when the plugin is back, the
/// copies go again. Only the sync, which does not look, keeps the recorded choice.
#[test]
fn an_upgrade_restores_the_skills_of_a_disabled_host_plugin() {
    let empty = hive_render::skill_delivery::VerifiedPlugins::default();
    for host in HOSTS {
        for older in [false, true] {
            let case = format!("{host} older={older}");
            let (_keep, root) = compact(host);
            if older {
                written_by(&root, Some(1));
            }
            assert!(!has_skill_files(&root), "{case}");
            let cap = target_dir(&root);
            apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
            let folder = if host == "claude" {
                ".claude"
            } else {
                ".agents"
            };
            let copy = text(&root, &format!("{folder}/skills/prompt-refine/SKILL.md"));
            assert!(!copy.contains("description: Older. "), "{case}: {copy}");
            let again = prepare_with_plugin(&cap, &empty).unwrap().changed_paths;
            assert_eq!(again, Vec::<String>::new(), "{case}");

            apply(
                &cap,
                &prepare_with_plugin(&cap, &host_plugin(host)).unwrap(),
            )
            .unwrap();
            // OV170-353: the emptied folders go with the files, for every host.
            assert!(!has_skill_files(&root), "{case}");
        }
    }
}

/// OV170-389: the plugin set comes from the answer of `agy` itself. A plugin that is turned off
/// brings the copies back and one that is turned on takes them away. An answer that does not say
/// keeps what the project has: no copy goes away because of it.
#[test]
fn an_antigravity_plugin_that_is_turned_off_restores_the_skills() {
    use crate::user_install::tests::plugin_switch::{plugins_seen_with, Listed};
    let (_keep, root) = compact("antigravity");
    let cap = target_dir(&root);
    let answers = [
        Listed::On,
        Listed::Off,
        Listed::WithoutFlag,
        Listed::ImportsWithoutFlag,
    ]
    .map(|listed| (listed, plugins_seen_with(listed)));
    let upgrade = |listed| {
        let (_, plugin) = answers.iter().find(|(known, _)| *known == listed).unwrap();
        apply(&cap, &prepare_with_plugin(&cap, plugin).unwrap()).unwrap();
        let again = prepare_with_plugin(&cap, plugin).unwrap().changed_paths;
        assert_eq!(again, Vec::<String>::new(), "{listed:?}");
        // What the later automatic checks of the same project say.
        commit_all(&root);
        sync::sync(&root).unwrap();
        commit_all(&root);
        let checked = sync::check(&root);
        assert!(checked.is_ok(), "{listed:?}: {checked:?}");
        assert_eq!(
            sync::sync(&root).unwrap().code,
            "hive.project-sync-current",
            "{listed:?}"
        );
        assert_eq!(sync::deleted_files(&cap).unwrap(), Vec::<String>::new());
        root.join(".agents/skills/prompt-refine/SKILL.md").is_file()
    };
    assert!(!upgrade(Listed::On));
    assert!(!upgrade(Listed::ImportsWithoutFlag), "as before OV170-389");
    assert!(upgrade(Listed::Off));
    assert!(upgrade(Listed::ImportsWithoutFlag), "no copy is removed");
    assert!(upgrade(Listed::WithoutFlag), "no copy is removed");
    assert!(!upgrade(Listed::On));
    assert!(!has_skill_files(&root));
}

/// OV170-353: only folders that Hive emptied go. A user's file keeps its folder, and a user's own
/// Skill keeps the Skill folder of the host.
#[test]
fn removed_skill_copies_leave_the_files_of_the_user() {
    let empty = hive_render::skill_delivery::VerifiedPlugins::default();
    for host in HOSTS {
        let (_keep, root) = compact(host);
        let cap = target_dir(&root);
        apply(&cap, &prepare_with_plugin(&cap, &empty).unwrap()).unwrap();
        let folders: &[&str] = if host == "claude" {
            &[".agents/skills", ".claude/skills"]
        } else {
            &[".agents/skills"]
        };
        for folder in folders {
            assert!(root.join(folder).join("usage-monitor").is_dir(), "{host}");
            for file in ["prompt-refine/my-notes.md", "team-notes/SKILL.md"] {
                let path = root.join(folder).join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"mine\n").unwrap();
            }
        }
        apply(
            &cap,
            &prepare_with_plugin(&cap, &host_plugin(host)).unwrap(),
        )
        .unwrap();
        for folder in folders {
            for file in ["prompt-refine/my-notes.md", "team-notes/SKILL.md"] {
                let path = root.join(folder).join(file);
                assert_eq!(fs::read(path).unwrap(), b"mine\n", "{host} {folder}");
            }
            assert!(!root.join(folder).join("usage-monitor").exists(), "{host}");
        }
    }
}

/// A project that shares its Skills with teammates without the plugin gets the copies back, in
/// this Hive's text and not in the older one of the record.
#[test]
fn a_full_layout_project_gets_the_current_shared_copies() {
    for package in [Some(1), None] {
        let (_keep, other) = compact("codex");
        let covered = provider_record(&other)["skills"]["prompt-refine"].clone();
        let (_keep, root) = settled("codex");
        let mut record = provider_record(&root);
        record["skills"] = json!({"prompt-refine": covered});
        let local = record["local_skills"].as_object_mut().unwrap();
        assert!(local.remove("prompt-refine").is_some());
        unfold_project_settings(&root).unwrap();
        let record: hive_render::skill_delivery::SkillProviders =
            serde_json::from_value(record).unwrap();
        let mut bytes = serde_json::to_vec(&record).unwrap();
        bytes.push(b'\n');
        fs::write(
            root.join(hive_render::skill_delivery::PROVIDERS_PATH),
            bytes,
        )
        .unwrap();
        fs::remove_dir_all(root.join(".agents/skills/prompt-refine")).unwrap();
        written_by(&root, package);
        assert_syncs(&root, "full layout");
        let copy = text(&root, ".agents/skills/prompt-refine/SKILL.md");
        assert!(!copy.contains("description: Older. "), "{copy}");
        assert!(sync::check(&root).is_ok());
    }
}

/// One file already holds this Hive's text while the record is older and no journal is left:
/// only an interrupted upgrade leaves that. The repair finishes it and asks nothing about an
/// edit that Hive had recorded.
#[test]
fn a_partial_write_without_its_record_is_still_found_and_repaired() {
    for host in HOSTS {
        let (keep, root) = settled(host);
        let home = keep.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let directives = managed(&root, "directive");
        let (kept, moved, behind) = (&directives[0], &directives[1], &directives[2]);
        let mine = add_line(&root, kept);
        commit_all(&root);
        sync::sync(&root).unwrap();
        let new = text(&root, moved);
        written_by(&root, Some(1));
        assert_not_stalled(&root, host);

        fs::write(root.join(moved), &new).unwrap();
        let stall = project_stall(&root).unwrap();
        assert_eq!(stall.reason, StallReason::HalfApplied, "{host}");
        assert_eq!(stall.files, std::slice::from_ref(moved), "{host}");
        assert_eq!(repair_notice::stalled_projects(&root, None).len(), 1);
        assert!(repair_notice::session_text(&root).is_some(), "{host}");
        // Its own half-written files do not make the repair wait; the sync names the repair.
        commit_all(&root);
        let before = snapshot(&root);
        let mut refused = failure(&sync::sync(&root).unwrap_err());
        assert!(refused.message.contains("stopped part-way"), "{refused:?}");
        repair::point_to_repair(&root, &mut refused);
        assert!(refused.next_action.unwrap().contains("project repair"));
        assert_eq!(snapshot(&root), before, "{host}");

        let needed = repair::execute(&root, None, Some(home.clone())).unwrap();
        assert_eq!(needed.code, repair::NEEDED, "{host}: {}", needed.message);
        let data = needed.data.unwrap();
        assert_eq!(data["files"], json!([]), "{host}");
        // The settings already live in `project.toml`: no old file stays or moves.
        assert_eq!(data["will_move"], json!([]), "{host}");
        assert_kept_files_exist(&root, &data, host);
        assert!(data["kept_as_is"]
            .as_array()
            .unwrap()
            .contains(&json!(kept)));
        let decisions = keep.path().join("decisions.json");
        let value = json!({"repair_id": data["repair_id"], "files": []});
        fs::write(&decisions, value.to_string()).unwrap();
        let done = repair::execute(&root, Some(&decisions), Some(home)).unwrap();
        assert_eq!(done.code, "hive.project-repaired", "{host}: {done:?}");
        assert_eq!(fs::read(root.join(kept)).unwrap(), mine, "{host}");
        let data = done.data.unwrap();
        assert!(data["kept_as_is"]
            .as_array()
            .unwrap()
            .contains(&json!(kept)));
        assert_eq!(data["moved_files"], json!([]), "{host}");
        assert_kept_files_exist(&root, &data, host);
        assert_eq!(text(&root, moved), new, "{host}");
        assert!(!text(&root, behind).contains(OLDER), "{host}");
        assert_not_stalled(&root, host);
        assert!(sync::check(&root).is_ok(), "{host}");
    }
}

fn assert_kept_files_exist(root: &Path, data: &Value, case: &str) {
    for path in data["kept_as_is"].as_array().unwrap() {
        let file = root.join(path.as_str().unwrap());
        assert!(file.is_file(), "{case}: {path} is reported as kept");
    }
}

/// OV170-375: the old settings files whose text the repair moves into `project.toml` are named
/// with their new place, never as files that stayed.
#[test]
fn moved_settings_files_are_not_reported_as_kept() {
    use crate::user_setup::InterfaceLanguage::{En, Ko};
    let settings = ["approved-skills", "knowledge-scope", "role-seeds"]
        .map(|name| format!(".hive/config/{name}.yml"));
    for host in HOSTS {
        let (keep, root) = settled(host);
        let home = keep.path().join("home");
        fs::create_dir_all(&home).unwrap();
        written_by(&root, Some(1));
        let directives = managed(&root, "directive");
        stop_upgrade(&root, 1);
        let reached = |path: &&String| !text(&root, path).contains(OLDER);
        let asked = directives.iter().find(reached).unwrap_or(&directives[0]);
        let mine = add_line(&root, asked);
        commit_all(&root);
        let bytes = settings
            .clone()
            .map(|path| fs::read(root.join(path)).unwrap());
        let answers = fs::read(root.join(".hive/setup-answers.yml")).unwrap();
        let entries = |data: &Value, key: &str| {
            let mut from: Vec<String> = Vec::new();
            for entry in data[key].as_array().unwrap() {
                assert_eq!(entry["to"], ".hive/project.toml", "{host}: {entry}");
                from.push(entry["from"].as_str().unwrap().to_owned());
            }
            from.retain(|path| settings.contains(path));
            from.sort();
            from
        };

        let needed = repair::execute(&root, None, Some(home.clone())).unwrap();
        assert_eq!(needed.code, repair::NEEDED, "{host}: {}", needed.message);
        let data = needed.data.unwrap();
        for path in &settings {
            assert!(!data["kept_as_is"]
                .as_array()
                .unwrap()
                .contains(&json!(path)));
        }
        assert_eq!(entries(&data, "will_move"), settings, "{host}");
        let files: Vec<_> = data["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| json!({"path": file["path"], "take": "current"}))
            .collect();
        assert_eq!(files.len(), 1, "{host}: {data}");
        let decisions = keep.path().join("decisions.json");
        let value = json!({"repair_id": data["repair_id"], "files": files});
        fs::write(&decisions, value.to_string()).unwrap();
        let done = repair::execute(&root, Some(&decisions), Some(home)).unwrap();
        assert_eq!(done.code, "hive.project-repaired", "{host}: {done:?}");

        let data = done.data.clone().unwrap();
        assert_kept_files_exist(&root, &data, host);
        assert_eq!(entries(&data, "moved_files"), settings, "{host}");
        for (path, bytes) in settings.iter().zip(&bytes) {
            assert!(!root.join(path).exists(), "{host}: {path}");
            let now = read_full_optional(&target_dir(&root), Path::new(path)).unwrap();
            assert_eq!(now.as_ref(), Some(bytes), "{host}: {path}");
        }
        // Files that did stay, one of them by decision, are kept and not changed.
        assert_eq!(fs::read(root.join(asked)).unwrap(), mine, "{host}");
        assert_eq!(
            fs::read(root.join(".hive/setup-answers.yml")).unwrap(),
            answers
        );
        for path in [asked.as_str(), ".hive/setup-answers.yml"] {
            assert!(data["kept_as_is"]
                .as_array()
                .unwrap()
                .contains(&json!(path)));
            assert!(!done.changed_paths.iter().any(|changed| changed == path));
        }

        let value = serde_json::to_value(&done).unwrap();
        for (language, kept, moved) in [
            (Ko, "\n그대로 둔 파일:\n", "\n내용을 옮긴 옛 설정 파일:\n"),
            (
                En,
                "\nFiles kept as they are:\n",
                "\nOld settings files moved:\n",
            ),
        ] {
            let shown = crate::human_output::render(&value, language, "project");
            let (before, after) = shown.split_once(moved).unwrap();
            assert!(before.contains(kept), "{host}: {shown}");
            for path in &settings {
                assert!(!before.contains(path.as_str()), "{host}: {shown}");
                assert!(
                    after.contains(&format!("- {path} -> .hive/project.toml")),
                    "{shown}"
                );
            }
        }
    }
}

#[test]
fn the_repair_waits_for_uncommitted_edits_of_a_person_only() {
    let (keep, root) = settled("codex");
    let home = keep.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let directives = managed(&root, "directive");
    let new = text(&root, &directives[1]);
    written_by(&root, Some(1));
    // Uncommitted, as an interrupted upgrade leaves it: one file rewritten, one that this Hive
    // no longer has removed.
    let retired = add_retired_skill(&root);
    fs::write(root.join(&directives[1]), &new).unwrap();
    fs::remove_file(root.join(retired)).unwrap();
    let repair = || repair::execute(&root, None, Some(home.clone())).unwrap();
    assert_eq!(repair().code, repair::NEEDED);
    fs::remove_dir_all(root.join(".hive/runtime/project-repair")).unwrap();

    let settings = root.join(sync::PROJECT_TOML);
    let original = fs::read(&settings).unwrap();
    for path in [directives[0].as_str(), sync::PROJECT_TOML] {
        let bytes = fs::read(root.join(path)).unwrap();
        let mut edited = bytes.clone();
        edited.extend_from_slice(b"\n# mine\n");
        fs::write(root.join(path), &edited).unwrap();
        let before = snapshot(&root);
        let waits = repair();
        assert_eq!(waits.code, "hive.project-repair-waits", "{path}");
        assert_eq!(waits.exit_code, 0);
        let data = waits.data.unwrap();
        assert_eq!(data["reason"], "uncommitted-hive-changes");
        assert_eq!(data["files"], json!([path]));
        assert_eq!(snapshot(&root), before, "{path}");
        fs::write(root.join(path), &bytes).unwrap();
    }
    assert_eq!(fs::read(&settings).unwrap(), original);

    add_line(&root, &directives[0]);
    commit_all(&root);
    let needed = repair();
    assert_eq!(needed.code, repair::NEEDED, "committed work is repaired");
    let data = needed.data.unwrap();
    assert_eq!(data["files"][0]["path"], json!(directives[0]));
}

/// The usage monitor applies `max(global, project)`, so a project value below the global one
/// changes nothing and must not stop a repair. The project's own files keep the value.
#[test]
fn a_threshold_below_the_global_one_does_not_stop_the_repair() {
    let (keep, root) = settled("codex");
    let home = keep.path().join("home");
    fs::create_dir_all(&home).unwrap();
    unfold_project_settings(&root).unwrap();
    for (path, from, to) in [
        (
            ".hive/config/harness.toml",
            "usage_stop_remaining_percent = 20",
            "usage_stop_remaining_percent = 2",
        ),
        (
            ".hive/setup-answers.yml",
            "usage_stop_remaining_percent: 20",
            "usage_stop_remaining_percent: 2",
        ),
    ] {
        let before = text(&root, path);
        assert!(before.contains(from), "{path}: {before}");
        fs::write(root.join(path), before.replace(from, to)).unwrap();
    }
    record_project_settings(&root).unwrap();
    commit_all(&root);
    let moved = managed(&root, "directive")[0].clone();
    let new = text(&root, &moved);
    written_by(&root, Some(1));
    assert_syncs(&root, "threshold");

    written_by(&root, Some(2));
    fs::write(root.join(&moved), &new).unwrap();
    let needed = repair::execute(&root, None, Some(home.clone())).unwrap();
    assert_eq!(needed.code, repair::NEEDED, "{}", needed.message);
    let decisions = keep.path().join("decisions.json");
    let value = json!({"repair_id": needed.data.unwrap()["repair_id"], "files": []});
    fs::write(&decisions, value.to_string()).unwrap();
    let done = repair::execute(&root, Some(&decisions), Some(home)).unwrap();
    assert_eq!(done.code, "hive.project-repaired", "{done:?}");
    assert!(text(&root, ".hive/setup-answers.yml").contains("usage_stop_remaining_percent: 2\n"));
    unfold_project_settings(&root).unwrap();
    assert!(text(&root, ".hive/config/harness.toml").contains("usage_stop_remaining_percent = 2\n"));
}

/// Answers this Hive refuses for another reason are named by that reason, not by what the
/// last-resort default answers lack.
#[test]
fn a_failed_render_names_the_first_cause() {
    let (keep, root) = settled("codex");
    let answers = root.join(".hive/setup-answers.yml");
    fs::write(&answers, "schema_version: 1\nproject_name: [\n").unwrap();
    let error = sync::render_fresh(&root, &keep.path().join("home")).unwrap_err();
    assert!(error.contains("fresh project render failed: "), "{error}");
    assert!(!error.contains("missing field"), "{error}");
}

const MIDDLE: &str = "\nMiddle sentence.\n";
const MINE: &str = "\nOur team's own rule.\n";

/// Really stop the upgrade of this project after `written` files and lose the journal and the
/// backups, which Git ignores: a clone, or a cleaned folder.
fn stop_upgrade(root: &Path, written: usize) {
    let cap = target_dir(root);
    let plan = prepare_with_reviewed_skills(&cap, None, None).unwrap();
    assert!(
        written < plan.changed_paths.len(),
        "{:?}",
        plan.changed_paths
    );
    STOP_AFTER.with(|stop| stop.set(Some(written)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&cap, &plan)));
    STOP_AFTER.with(|stop| stop.set(None));
    assert!(stopped.is_err());
    assert!(root.join(JOURNAL_PATH).is_file());
    lose_journal(root);
}

fn lose_journal(root: &Path) {
    for folder in [".hive/runtime", ".hive/backups"] {
        let _ = fs::remove_dir_all(root.join(folder));
    }
}

/// Rewrite the record in its old file.
fn edit_record(root: &Path, package: &str, mut edit: impl FnMut(&str, &str) -> Option<String>) {
    let base = root.join(BASE_PATH);
    let mut ledger: Value = serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
    for file in ledger["files"].as_array_mut().unwrap() {
        let content = file["content"].as_str().unwrap();
        if let Some(text) = edit(file["path"].as_str().unwrap(), content) {
            file["content_digest"] = json!(sha256_digest(text.as_bytes()));
            file["content"] = json!(text);
        }
    }
    fs::write(&base, serde_json::to_vec(&ledger).unwrap()).unwrap();
    mark_base_from_package(root, package);
}

/// The upgrade that stopped was one of an earlier package, whose text of every directive this
/// Hive changed again since.
fn superseded(root: &Path) {
    let directives = managed(root, "directive");
    edit_record(
        root,
        &format!("{}-test.2", env!("CARGO_PKG_VERSION")),
        |path, content| {
            if !directives.iter().any(|directive| directive == path) {
                return None;
            }
            let middle = format!("{content}{MIDDLE}");
            if root.join(path).is_file() && text(root, path) == content {
                fs::write(root.join(path), &middle).unwrap();
            }
            Some(middle)
        },
    );
}

/// What the agent does: this Hive's text plus the person's line.
fn repair_all(root: &Path, keep: &Path, asked: &[&String], case: &str) {
    let home = keep.join("home");
    fs::create_dir_all(&home).unwrap();
    let needed = repair::execute(root, None, Some(home.clone())).unwrap();
    assert_eq!(needed.code, repair::NEEDED, "{case}: {}", needed.message);
    let data = needed.data.unwrap();
    let mut files = Vec::new();
    for file in data["files"].as_array().unwrap() {
        let read = |name: &str| text(root, file[name]["file"].as_str().unwrap());
        assert!(read("current").ends_with(MINE), "{case}: {file}");
        files.push(json!({"path": file["path"], "take": "merged",
            "content": format!("{}{MINE}", read("incoming"))}));
    }
    let mut paths: Vec<_> = files.iter().map(|file| file["path"].clone()).collect();
    paths.sort_by_key(ToString::to_string);
    let mut asked: Vec<_> = asked.iter().map(|path| json!(path)).collect();
    asked.sort_by_key(ToString::to_string);
    assert_eq!(paths, asked, "{case}: only the person's edits are decided");
    let decisions = keep.join("decisions.json");
    let value = json!({"repair_id": data["repair_id"], "files": files});
    fs::write(&decisions, value.to_string()).unwrap();
    let done = repair::execute(root, Some(&decisions), Some(home)).unwrap();
    assert_eq!(done.code, "hive.project-repaired", "{case}: {done:?}");
    assert_not_stalled(root, case);
    assert!(!needs_first_run(root), "{case}");
    let checked = sync::check(root);
    assert!(checked.is_ok(), "{case}: {checked:?}");
}

/// No command takes the files a stopped upgrade left for the user's edits.
fn assert_refused(root: &Path, keep: &Path, case: &str) {
    let stall = project_stall(root).unwrap_or_else(|| panic!("{case}: not found"));
    assert_eq!(stall.reason, StallReason::HalfApplied, "{case}");
    assert_eq!(
        repair_notice::stalled_projects(root, None).len(),
        1,
        "{case}"
    );
    let before = snapshot(root);
    let failed = sync::first_run(root, &keep.join("home"), &keep.join("backups"));
    assert!(
        matches!(&failed, sync::FirstRun::Failed { reason } if reason.contains("project repair")),
        "{case}: {failed:?}"
    );
    assert!(!keep.join("backups").exists(), "{case}");
    assert_eq!(snapshot(root), before, "{case}");
}

/// OV170-350: the journal is gone, and since then this Hive changed every text again or the user
/// edited every written file. No file holds this Hive's text, yet the upgrade is found, and only
/// the person's edits need a decision. A real stop leaves its files uncommitted: the repair must
/// not wait for them.
#[test]
fn a_lost_upgrade_is_found_whatever_changed_since() {
    for host in HOSTS {
        for (later, edited, committed, written) in [
            (true, false, false, 4),
            (false, true, true, 1),
            (true, true, true, 4),
        ] {
            let case = format!("{host} {later} {edited} {committed} {written}");
            let (keep, root) = settled(host);
            written_by(&root, Some(1));
            let directives = managed(&root, "directive");
            stop_upgrade(&root, written);
            let new: Vec<_> = directives
                .iter()
                .filter(|path| !text(&root, path).contains(OLDER))
                .collect();
            assert!(new.len() < directives.len(), "{case}");
            if later {
                superseded(&root);
            }
            // The user edits what the upgrade wrote, or a file it had not reached.
            let mine = new.first().copied().unwrap_or(&directives[0]);
            if edited {
                add_line(&root, mine);
            }
            if committed {
                commit_all(&root);
                let error = sync::sync(&root).unwrap_err().to_string();
                assert!(error.contains("project repair"), "{case}: {error}");
            }
            assert_refused(&root, keep.path(), &case);
            let asked: Vec<_> = edited.then_some(mine).into_iter().collect();
            repair_all(&root, keep.path(), &asked, &case);
            for path in &directives {
                let now = text(&root, path);
                assert!(!now.contains(OLDER), "{case} {path}");
                assert!(!now.contains(MIDDLE), "{case} {path}");
                assert_eq!(now.ends_with(MINE), edited && path == mine, "{case} {path}");
            }
            commit_all(&root);
            assert_syncs_or_current(&root, &case);
        }
    }
}

fn assert_syncs_or_current(root: &Path, case: &str) {
    let synced = sync::sync(root).unwrap_or_else(|error| panic!("{case}: {error}"));
    assert_eq!(synced.code, "hive.project-sync-current", "{case}");
}

/// An earlier package wrote its record last. Its stop is found too when the user edited every file
/// it had written.
#[test]
fn a_stop_before_the_record_was_written_is_found_after_edits() {
    for host in HOSTS {
        let (keep, root) = settled(host);
        let moved = managed(&root, "directive")[0].clone();
        let new = text(&root, &moved);
        written_by(&root, Some(1));
        unfold_project_settings(&root).unwrap();
        assert_eq!(
            project_stall(&root),
            None,
            "{host}: nothing was written yet"
        );
        fs::write(root.join(&moved), format!("{new}{MINE}")).unwrap();
        assert_refused(&root, keep.path(), host);
        // The edit of a person is uncommitted here, so the repair waits as it does for any edit.
        commit_all(&root);
        repair_all(&root, keep.path(), &[&moved], host);
        assert_eq!(text(&root, &moved), format!("{new}{MINE}"), "{host}");
    }
}

/// The proof is the layout of an unfinished write, so nothing that finished has it.
#[test]
fn a_finished_layout_with_an_unrecorded_edit_is_no_stopped_upgrade() {
    let (_keep, root) = settled("codex");
    let edited = managed(&root, "directive")[0].clone();
    // `--recover` closes the upgrade it puts back.
    written_by(&root, Some(1));
    let cap = target_dir(&root);
    let plan = prepare_with_reviewed_skills(&cap, None, None).unwrap();
    STOP_AFTER.with(|stop| stop.set(Some(3)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&cap, &plan)));
    STOP_AFTER.with(|stop| stop.set(None));
    assert!(stopped.is_err());
    let arguments = ["upgrade", "--target", root.to_str().unwrap(), "--recover"];
    let recovered = run(&arguments.map(str::to_owned));
    assert_eq!(recovered, ExitCode::SUCCESS);
    assert!(!needs_first_run(&root));
    let mine = add_line(&root, &edited);
    commit_all(&root);
    assert_syncs(&root, "recovered");
    assert_eq!(fs::read(root.join(&edited)).unwrap(), mine);

    // The first 0.17.0 test packages always kept the old files beside `project.toml`.
    unfold_project_settings(&root).unwrap();
    add_line(&root, &edited);
    assert!(project_stall(&root).is_some());
    let settings = text(&root, sync::PROJECT_TOML);
    let head = settings
        .split(hive_core::project_store::SETTINGS_REGION_MARKER)
        .next()
        .unwrap();
    fs::write(root.join(sync::PROJECT_TOML), head).unwrap();
    assert_not_stalled(&root, "early layout");
}

/// Two shapes of real projects: whole files an older Hive wrote that a sync recorded as local
/// overrides, and Hive files a code formatter rewrote. Neither is a stopped upgrade, and neither
/// blocks the repair of a real one.
#[test]
fn old_hive_files_and_formatted_files_neither_look_stopped_nor_block_a_repair() {
    for host in HOSTS {
        let (keep, root) = settled(host);
        let directives = managed(&root, "directive");
        let skill = skill(&root);
        let count = directives.len() / 2;
        let mut kept = Vec::new();
        for path in &directives[..count] {
            fs::write(root.join(path), "# Former layout\n\nFormer Hive text.\n").unwrap();
            kept.push(path.clone());
        }
        for path in [&directives[count], &skill, &"AGENTS.md".to_owned()] {
            let formatted = text(&root, path)
                .replace("\n- ", "\n-   ")
                .replace("\n## ", "\n\n## ");
            fs::write(root.join(path), formatted).unwrap();
            kept.push(path.clone());
        }
        commit_all(&root);
        assert_not_stalled(&root, host);
        sync::sync(&root).unwrap();
        commit_all(&root);
        let before: Vec<_> = kept
            .iter()
            .map(|path| fs::read(root.join(path)).unwrap())
            .collect();
        written_by(&root, Some(1));
        assert_syncs(&root, host);

        written_by(&root, Some(2));
        stop_upgrade(&root, 2);
        assert!(project_stall(&root).is_some(), "{host}");
        repair_all(&root, keep.path(), &[], host);
        for (path, bytes) in kept.iter().zip(&before) {
            assert_eq!(&fs::read(root.join(path)).unwrap(), bytes, "{host} {path}");
        }
    }
}

/// OV170-350: a repair adds no Skill copy to a project that leaves its Skills to the host plugin,
/// also when only the files are left to decide from, or when the first run has to rebuild.
#[test]
fn a_repaired_compact_project_stays_compact() {
    for host in HOSTS {
        for (damaged, written) in [(false, 1), (true, 3)] {
            let case = format!("{host} damaged={damaged} {written}");
            let (keep, root) = compact(host);
            written_by(&root, Some(1));
            older_proof(&root);
            stop_upgrade(&root, written);
            if damaged {
                fs::create_dir_all(root.join(".hive/runtime")).unwrap();
                fs::write(root.join(JOURNAL_PATH), b"{broken").unwrap();
            }
            repair_all(&root, keep.path(), &[], &case);
            assert!(!has_skill_files(&root), "{case}");
            assert!(provider_record(&root)["local_skills"]
                .as_object()
                .unwrap()
                .is_empty());
            commit_all(&root);
            assert_syncs_or_current(&root, &case);
        }
        // A record no sync can read: the first run rebuilds the project.
        let (keep, root) = compact(host);
        record_project_settings(&root).unwrap();
        older_proof(&root);
        unfold_project_settings(&root).unwrap();
        fs::remove_file(root.join(sync::PROJECT_LOCK)).unwrap();
        fs::write(root.join(BASE_PATH), b"{broken").unwrap();
        let home = keep.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let rebuilt = sync::first_run(&root, &home, &keep.path().join("backups"));
        assert!(
            matches!(rebuilt, sync::FirstRun::Rebuilt),
            "{host}: {rebuilt:?}"
        );
        assert!(!has_skill_files(&root), "{host}");
        assert!(sync::check(&root).is_ok(), "{host}");
    }
}

/// The earlier package recorded the proof of its own Skill text, which this Hive's does not match.
fn older_proof(root: &Path) {
    unfold_project_settings(root).unwrap();
    let path = root.join(".hive/config/harness.toml");
    let record = provider_record(root);
    let proof = record["skills"]["prompt-refine"].as_str().unwrap();
    let older = fs::read_to_string(&path)
        .unwrap()
        .replacen(proof, &sha256_digest(b"older"), 1);
    fs::write(&path, older).unwrap();
    record_project_settings(root).unwrap();
    commit_all(root);
}

/// The record is written and every file it names is explained, but the records after it are not
/// written yet: nothing needs a decision, and the ordinary sync finishes the rest.
#[test]
fn a_stop_that_needs_no_decision_is_finished_by_the_sync() {
    for host in HOSTS {
        let (_keep, root) = compact(host);
        let current = provider_record(&root);
        written_by(&root, Some(1));
        older_proof(&root);
        let plan = prepare_with_reviewed_skills(&target_dir(&root), None, None).unwrap();
        stop_upgrade(&root, plan.changed_paths.len() - 1);
        assert_ne!(provider_record(&root), current, "{host}");
        assert_not_stalled(&root, host);
        commit_all(&root);
        assert_syncs(&root, host);
        assert!(!has_skill_files(&root), "{host}");
        assert_eq!(provider_record(&root), current, "{host}");
        assert!(sync::check(&root).is_ok(), "{host}");
        let again = prepare_with_plugin(&target_dir(&root), &host_plugin(host)).unwrap();
        assert_eq!(again.changed_paths, Vec::<String>::new(), "{host}");
    }
}

/// Shared copies were on their way back when the upgrade stopped: the sync, or the repair when
/// an edit needs a decision, finishes that and does not take the Skills away.
#[test]
fn copies_that_were_coming_back_stay_after_a_repair() {
    let empty = hive_render::skill_delivery::VerifiedPlugins::default();
    for (host, edited) in HOSTS
        .into_iter()
        .flat_map(|host| [(host, false), (host, true)])
    {
        let (keep, root) = compact(host);
        written_by(&root, Some(1));
        let cap = target_dir(&root);
        let plan = prepare_with_plugin(&cap, &empty).unwrap();
        // The record goes first, so this many files include the first Skill copy.
        let skill = plan.changed_paths.iter().position(|path| {
            path.starts_with(".agents/skills/") || path.starts_with(".claude/skills/")
        });
        STOP_AFTER.with(|stop| stop.set(Some(skill.unwrap() + 2)));
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&cap, &plan)));
        STOP_AFTER.with(|stop| stop.set(None));
        assert!(stopped.is_err() && has_skill_files(&root), "{host}");
        lose_journal(&root);
        if edited {
            let mine = managed(&root, "directive")[0].clone();
            add_line(&root, &mine);
            commit_all(&root);
            repair_all(&root, keep.path(), &[&mine], host);
        } else {
            commit_all(&root);
            assert_syncs(&root, host);
        }
        for name in provider_record(&root)["local_skills"]
            .as_object()
            .unwrap()
            .keys()
        {
            let folder = if host == "claude" {
                ".claude"
            } else {
                ".agents"
            };
            let path = format!("{folder}/skills/{name}/SKILL.md");
            assert!(root.join(&path).is_file(), "{host} {path}");
        }
        assert!(has_skill_files(&root), "{host}");
    }
}
