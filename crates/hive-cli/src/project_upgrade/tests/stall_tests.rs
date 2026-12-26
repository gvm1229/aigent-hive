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
        assert_eq!(text(&root, moved), new, "{host}");
        assert!(!text(&root, behind).contains(OLDER), "{host}");
        assert_not_stalled(&root, host);
        assert!(sync::check(&root).is_ok(), "{host}");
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
