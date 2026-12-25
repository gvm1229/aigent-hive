use cap_std::ambient_authority;
use cap_std::fs::Dir;
use hive_core::sha256_digest;
use hive_render::historical_project_upgrade_candidate_in;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::{tempdir_in, TempDir};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn secure_tempdir() -> TempDir {
    let root = fs::canonicalize(std::env::temp_dir()).expect("canonical temporary root");
    tempdir_in(root).expect("temporary consumer")
}

fn run_hive(arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(arguments)
        .output()
        .expect("run Hive binary")
}

fn run_hive_with_environment(arguments: &[&str], key: &str, value: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hive"))
        .args(arguments)
        .env(key, value)
        .output()
        .expect("run Hive binary")
}

fn require_success(output: &std::process::Output, action: &str) {
    assert!(
        output.status.success(),
        "{action} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&output.stdout).expect("JSON action result");
    assert_eq!(result["status"], "success", "{action}");
}

fn seed_historical_project(target: &Path, version: &str) {
    let repository = root();
    let original_answers = repository.join("tests/fixtures/setup/answers-base.yml");
    let answers = target
        .parent()
        .expect("consumer parent")
        .join("historical-bootstrap.yml");
    let mut bootstrap: serde_yaml::Value =
        serde_yaml::from_slice(&fs::read(&original_answers).unwrap()).unwrap();
    bootstrap["setup_mode"] = serde_yaml::Value::from("custom");
    bootstrap["interface_language"] = serde_yaml::Value::from("ko");
    bootstrap["wiki"] = serde_yaml::from_str("enabled: true\nlanguage: both\n").unwrap();
    bootstrap["persona"] = serde_yaml::from_str("id: balanced\n").unwrap();
    bootstrap["skills"] = serde_yaml::from_str("mode: individual\nselected: []\n").unwrap();
    fs::write(&answers, serde_yaml::to_string(&bootstrap).unwrap()).unwrap();
    let capabilities = repository.join("tests/fixtures/setup/capabilities-codex-omx.json");
    let user_root = target.parent().expect("consumer parent").join("user-root");
    let user_config = user_root.join(".hive/config");
    fs::create_dir_all(&user_config).expect("user root");
    fs::write(
        user_config.join("user-setup.yml"),
        "schema_version: 1\ninterface_language: ko\nwiki:\n  enabled: true\n  language: both\nprofile:\n  contexts:\n  - web-developer\npersona:\n  id: balanced\nselected_hosts:\n- codex\nskills:\n  mode: individual\n  selected:\n  - user-setup\nusage_monitor:\n  enabled: false\n  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
    )
    .expect("global setup config");
    require_success(
        &run_hive(&[
            "setup",
            "--target",
            target.to_str().expect("target UTF-8"),
            "--answers",
            answers.to_str().expect("answers UTF-8"),
            "--capabilities",
            capabilities.to_str().expect("capabilities UTF-8"),
            "--user-root",
            user_root.to_str().expect("user root UTF-8"),
            "--apply",
            "--output",
            "json",
        ]),
        "setup",
    );

    let harness = target.join(".hive/config/harness.toml");
    let historical_harness = fs::read_to_string(&harness)
        .expect("harness config")
        .replace(
            &format!("harness_version = \"{}\"", env!("CARGO_PKG_VERSION")),
            &format!("harness_version = \"{version}\""),
        )
        .replace(
            &format!("source_release_version = \"{}\"", env!("CARGO_PKG_VERSION")),
            &format!("source_release_version = \"{version}\""),
        )
        .replace("project_skill_policy_version = 1\n", "")
        .replace("setup_mode = \"custom\"", "setup_mode = \"expedited\"")
        .replace(
            "preference_provenance = \"project-custom\"",
            "preference_provenance = \"global-inherited\"",
        );
    fs::write(&harness, historical_harness).expect("historical harness config");
    fs::copy(&original_answers, target.join(".hive/setup-answers.yml"))
        .expect("restore historical expedited answers");
    // A historical install keeps its settings in the old `.hive/config/*` files: put the
    // stored settings back there and drop the 0.17.0 `project.toml`/`project.lock`. It also
    // predates the provider ledger created by setup above.
    for (path, text) in hive_core::project_store::read_project_settings(target) {
        if path == hive_render::skill_delivery::PROVIDERS_PATH {
            continue;
        }
        fs::write(target.join(&path), text).expect("historical settings file");
    }
    for path in [".hive/project.toml", ".hive/project.lock"] {
        if target.join(path).exists() {
            fs::remove_file(target.join(path)).expect("remove 0.17.0 settings home");
        }
    }
    let _ = fs::remove_file(target.join(hive_render::skill_delivery::PROVIDERS_PATH));

    write_historical_project_base(target, version);
}

fn write_historical_project_base(target: &Path, version: &str) {
    let capability = Dir::open_ambient_dir(target, ambient_authority()).expect("target capability");
    let historical = historical_project_upgrade_candidate_in(&capability, version)
        .expect("embedded historical project base");
    if version == "0.9.2" {
        let marker = historical
            .files
            .iter()
            .find(|file| file.path == "AGENTS.md")
            .expect("historical AGENTS marker");
        let marker = String::from_utf8_lossy(&marker.content);
        assert!(marker.contains("backend=`markdown`"));
        assert!(!marker.contains("{{ wiki_backend }}"));
    }
    for file in &historical.files {
        let path = target.join(&file.path);
        fs::create_dir_all(path.parent().expect("historical parent"))
            .expect("historical directory");
        fs::write(path, &file.content).expect("historical project byte");
    }
    let files = historical
        .files
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "kind": file.kind,
                "content_digest": file.content_digest,
                "content": String::from_utf8_lossy(&file.content),
            })
        })
        .collect::<Vec<_>>();
    let mut ledger = json!({
        "schema_version": 1,
        "product_version": version,
        "files": files,
    });
    let digest = sha256_digest(
        &serde_json_canonicalizer::to_vec(&ledger).expect("canonical unsigned ledger"),
    );
    ledger
        .as_object_mut()
        .expect("ledger object")
        .insert("ledger_digest".to_owned(), Value::String(digest));
    let mut bytes = serde_json_canonicalizer::to_vec(&ledger).expect("canonical ledger");
    bytes.push(b'\n');
    fs::write(target.join(".hive/config/project-base.json"), bytes).expect("historical ledger");
}

fn upgrade_historical_release(version: &str) {
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    fs::create_dir_all(&target).expect("consumer directory");
    seed_historical_project(&target, version);

    let local_skill = target.join("AGENTS.md");
    let local_suffix = b"\n<!-- local preference -->\n";
    let mut local_bytes = fs::read(&local_skill).expect("historical local skill");
    local_bytes.extend_from_slice(local_suffix);
    fs::write(&local_skill, &local_bytes).expect("local projection edit");
    let foreign = target.join("FOREIGN.md");
    let foreign_bytes = b"foreign bytes must remain exact\r\n";
    fs::write(&foreign, foreign_bytes).expect("foreign bytes");

    for mode in ["--scan", "--dry-run"] {
        require_success(
            &run_hive(&[
                "project",
                "upgrade",
                "--target",
                target.to_str().expect("target UTF-8"),
                mode,
                "--output",
                "json",
            ]),
            mode,
        );
    }
    let failed_apply = run_hive_with_environment(
        &[
            "project",
            "upgrade",
            "--target",
            target.to_str().expect("target UTF-8"),
            "--apply",
            "--output",
            "json",
        ],
        "HIVE_PROJECT_UPGRADE_FAIL_AFTER",
        "1",
    );
    assert!(!failed_apply.status.success());
    assert!(fs::read(&local_skill)
        .expect("local skill after rollback")
        .ends_with(local_suffix));
    assert_eq!(
        fs::read(&foreign).expect("foreign after rollback"),
        foreign_bytes
    );
    for mode in ["--apply", "--validate"] {
        require_success(
            &run_hive(&[
                "project",
                "upgrade",
                "--target",
                target.to_str().expect("target UTF-8"),
                mode,
                "--output",
                "json",
            ]),
            mode,
        );
    }
    assert!(fs::read(&local_skill)
        .expect("updated local skill")
        .ends_with(local_suffix));
    assert_eq!(
        fs::read(&foreign).expect("foreign after upgrade"),
        foreign_bytes
    );
}

#[test]
fn compiled_cli_upgrades_each_full_historical_project_and_preserves_local_and_foreign_bytes() {
    let registry: serde_yaml::Value =
        serde_yaml::from_str(include_str!("../../../harness/project-bases/registry.yml"))
            .expect("historical registry");
    let parse = |value: &str| {
        value
            .split('.')
            .map(|part| part.parse::<u64>().expect("version component"))
            .collect::<Vec<_>>()
    };
    let current = parse(env!("CARGO_PKG_VERSION"));
    let versions = registry["releases"]
        .as_sequence()
        .expect("release list")
        .iter()
        .map(|release| release["version"].as_str().expect("release version"))
        .filter(|version| {
            let parsed = parse(version);
            parsed >= vec![0, 9, 1] && parsed < current
        })
        .collect::<Vec<_>>();
    // Each release has its own consumer folder, and almost all the time is spent in `hive`
    // processes: the releases run side by side, one per processor.
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let workers = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        for _ in 0..workers.min(versions.len()) {
            scope.spawn(|| {
                while let Some(version) =
                    versions.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    upgrade_historical_release(version);
                }
            });
        }
    });
}

#[test]
#[allow(clippy::too_many_lines)]
fn compiled_cli_migrates_the_complete_095_project_selection_before_rendering() {
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    fs::create_dir_all(&target).expect("consumer directory");
    seed_historical_project(&target, "0.9.5");

    let harness_path = target.join(".hive/config/harness.toml");
    let harness = fs::read_to_string(&harness_path).expect("historical harness");
    let selected = [
        "amend-directive",
        "code-polish",
        "custom-subagent-create",
        "iterative-execution",
        "knowledge-capture",
        "knowledge-import",
        "knowledge-maintain",
        "knowledge-promote",
        "knowledge-recall",
        "multi-goal",
        "package-review",
        "product-update",
        "project-refresh",
        "project-setup",
        "project-transition",
        "prompt-refine",
        "quick-answer",
        "ralph-loop",
        "research-best-practices",
        "run-checkpoint",
        "run-handoff",
        "run-resume",
        "ship",
        "team-execution",
        "usage-guard",
    ];
    let replacement = format!(
        "selected_project_skills = [{}]",
        selected
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let rewritten = harness
        .lines()
        .map(|line| {
            if line.starts_with("selected_project_skills = ") {
                replacement.as_str()
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&harness_path, rewritten).expect("historical selection");
    write_historical_project_base(&target, "0.9.5");

    for mode in ["--scan", "--dry-run"] {
        let output = run_hive(&[
            "project",
            "upgrade",
            "--target",
            target.to_str().expect("target UTF-8"),
            mode,
            "--output",
            "json",
        ]);
        require_success(&output, mode);
        let result: Value = serde_json::from_slice(&output.stdout).expect("upgrade result");
        assert_eq!(result["data"]["source_version"], "0.9.5");
        assert_eq!(
            result["data"]["migration_id"],
            "authenticated-project-state-v1"
        );
        assert_eq!(
            result["data"]["normalized_fields"],
            json!(["selected_project_skills", "project_skill_policy_version"])
        );
        assert_eq!(
            result["data"]["skill_merges"],
            json!([
                {
                    "sources": ["run-checkpoint", "run-handoff", "run-resume"],
                    "target": "athena"
                },
                {
                    "sources": ["iterative-execution", "ralph-loop"],
                    "target": "autonomous-workflow"
                },
                {
                    "sources": ["knowledge-capture", "knowledge-import"],
                    "target": "knowledge-capture"
                },
                {
                    "sources": ["knowledge-maintain", "knowledge-promote"],
                    "target": "knowledge-manage"
                },
                {
                    "sources": ["multi-goal", "team-execution"],
                    "target": "orchestrator"
                }
            ])
        );
    }
    for mode in ["--apply", "--validate"] {
        require_success(
            &run_hive(&[
                "project",
                "upgrade",
                "--target",
                target.to_str().expect("target UTF-8"),
                mode,
                "--output",
                "json",
            ]),
            mode,
        );
    }
    let current = fs::read_to_string(&harness_path).expect("current harness");
    assert!(current.contains("\"autonomous-workflow\""));
    assert!(!current.contains("\"iterative-execution\""));
    assert!(!current.contains("\"ralph-loop\""));
    assert!(!target.join(".agents/skills/iterative-execution").exists());
    assert!(!target.join(".agents/skills/ralph-loop").exists());
    for (retired, current_name) in [
        ("knowledge-maintain", "knowledge-manage"),
        ("knowledge-promote", "knowledge-manage"),
        ("multi-goal", "orchestrator"),
        ("run-checkpoint", "athena"),
        ("run-handoff", "athena"),
        ("run-resume", "athena"),
        ("team-execution", "orchestrator"),
    ] {
        assert!(!current.contains(&format!("\"{retired}\"")));
        assert!(current.contains(&format!("\"{current_name}\"")));
        assert!(!target.join(format!(".agents/skills/{retired}")).exists());
        assert!(target
            .join(format!(".agents/skills/{current_name}/SKILL.md"))
            .is_file());
    }
}

#[test]
fn compiled_cli_rejects_a_tampered_092_base_without_mutation() {
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    fs::create_dir_all(&target).expect("consumer directory");
    seed_historical_project(&target, "0.9.2");
    let ledger = target.join(".hive/config/project-base.json");
    let mut value: Value =
        serde_json::from_slice(&fs::read(&ledger).expect("ledger bytes")).expect("ledger JSON");
    value["files"][0]["content"] = Value::String("tampered\n".to_owned());
    fs::write(
        &ledger,
        serde_json_canonicalizer::to_vec(&value).expect("tampered canonical ledger"),
    )
    .expect("tampered ledger");
    let before = fs::read(&ledger).expect("before ledger");

    let output = run_hive(&[
        "project",
        "upgrade",
        "--target",
        target.to_str().expect("target UTF-8"),
        "--scan",
        "--output",
        "json",
    ]);
    assert!(!output.status.success());
    assert_eq!(fs::read(&ledger).expect("ledger after failure"), before);
}

#[test]
fn compiled_cli_converges_after_one_apply_with_a_conflicting_092_projection() {
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    fs::create_dir_all(&target).expect("consumer directory");
    seed_historical_project(&target, "0.9.2");
    let projection = target.join(".agents/directives/00-project-harness.md");
    fs::write(&projection, b"local project harness precedence\n").expect("local projection");

    for mode in ["--scan", "--dry-run", "--apply", "--validate"] {
        require_success(
            &run_hive(&[
                "project",
                "upgrade",
                "--target",
                target.to_str().expect("target UTF-8"),
                mode,
                "--output",
                "json",
            ]),
            mode,
        );
    }
    assert_eq!(
        fs::read(&projection).expect("local projection after upgrade"),
        b"local project harness precedence\n"
    );
}

#[test]
fn refresh_previews_detection_and_rolls_back_before_confirmed_migration() {
    for version in [
        "0.14.0", "0.14.1", "0.14.2", "0.15.0", "0.15.1", "0.15.2", "0.15.3", "0.16.0", "0.16.1",
    ] {
        let temporary = secure_tempdir();
        let target = temporary.path().join("consumer");
        fs::create_dir(&target).unwrap();
        seed_historical_project(&target, version);
        fs::write(
            target.join("package.json"),
            r#"{"dependencies":{"next":"16"},"packageManager":"pnpm@10"}"#,
        )
        .unwrap();
        let answers_path = target.join(".hive/setup-answers.yml");
        let original = fs::read(&answers_path).unwrap();
        let marker_path = target.join("AGENTS.md");
        let original_marker = fs::read(&marker_path).unwrap();
        let arguments = |mode| {
            vec![
                "project",
                "refresh",
                "--target",
                target.to_str().unwrap(),
                mode,
                "--output",
                "json",
            ]
        };
        let preview = run_hive(&arguments("--dry-run"));
        require_success(&preview, "refresh preview");
        let result: Value = serde_json::from_slice(&preview.stdout).unwrap();
        assert!(
            result["data"]["normalized_fields"]
                .as_array()
                .unwrap()
                .contains(&json!(
                    "project_kind_suggestion:general->coding (existing choice preserved)"
                )),
            "{version}: {result}"
        );
        assert_eq!(fs::read(&answers_path).unwrap(), original);
        assert_eq!(fs::read(&marker_path).unwrap(), original_marker);
        let failure = run_hive_with_environment(
            &arguments("--apply"),
            "HIVE_PROJECT_UPGRADE_FAIL_AFTER",
            "1",
        );
        assert!(!failure.status.success());
        assert_eq!(fs::read(&answers_path).unwrap(), original);
        assert_eq!(fs::read(&marker_path).unwrap(), original_marker);
        require_success(&run_hive(&arguments("--apply")), "refresh apply");
        let answers: Value = serde_yaml::from_slice(&fs::read(&answers_path).unwrap()).unwrap();
        // The stored kind is the user's answer: detection only suggests (OV170-099).
        assert_eq!(answers["project_kind"], "general");
        assert_eq!(
            answers["project_profile"]["frameworks"][0]["name"],
            "Next.js"
        );
        require_success(&run_hive(&arguments("--validate")), "refresh validate");
        assert_eq!(
            fs::read_to_string(target.join("package.json")).unwrap(),
            r#"{"dependencies":{"next":"16"},"packageManager":"pnpm@10"}"#
        );
    }
}

/// OV160-005: an old `max_panes` value moves to `max_workers` only through the previewed and
/// applied project upgrade; the same value drops the old key; a conflict changes nothing.
#[test]
fn compiled_cli_migrates_max_panes_to_max_workers_and_refuses_a_conflict() {
    let upgrade = |target: &Path, mode: &str| {
        run_hive(&[
            "project",
            "upgrade",
            "--target",
            target.to_str().expect("target UTF-8"),
            mode,
            "--output",
            "json",
        ])
    };
    for (suffix, expected) in [
        ("max_panes = 3\n", Some("max_workers = 3\n")),
        (
            "max_workers = 2\nmax_panes = 2\nmax_worker_seconds = 600\n",
            Some("max_workers = 2\nmax_worker_seconds = 600\n"),
        ),
        ("max_workers = 2\nmax_panes = 5\n", None),
    ] {
        let temporary = secure_tempdir();
        let target = temporary.path().join("consumer");
        fs::create_dir_all(&target).expect("consumer directory");
        seed_historical_project(&target, "0.15.3");
        let harness = target.join(".hive/config/harness.toml");
        let mut bytes = fs::read_to_string(&harness).expect("historical harness");
        bytes.push_str(suffix);
        fs::write(&harness, &bytes).expect("old worker limit key");
        let Some(expected) = expected else {
            for mode in ["--dry-run", "--apply"] {
                let output = upgrade(&target, mode);
                assert!(!output.status.success(), "conflict must refuse {mode}");
                let result: Value = serde_json::from_slice(&output.stdout).expect("JSON result");
                assert!(
                    result["message"]
                        .as_str()
                        .unwrap_or("")
                        .contains("conflicts"),
                    "{result}"
                );
                assert_eq!(fs::read_to_string(&harness).expect("unchanged"), bytes);
            }
            continue;
        };
        let preview = upgrade(&target, "--dry-run");
        require_success(&preview, "--dry-run");
        let result: Value = serde_json::from_slice(&preview.stdout).expect("JSON result");
        let reasons = result["data"]["change_reasons"].to_string();
        assert!(
            reasons.contains(
                "\"path\":\".hive/config/harness.toml\",\"reason\":\"worker-limit-migration\""
            ),
            "{reasons}"
        );
        assert_eq!(fs::read_to_string(&harness).expect("preview only"), bytes);
        for mode in ["--apply", "--validate"] {
            require_success(&upgrade(&target, mode), mode);
        }
        let after = fs::read_to_string(&harness).expect("migrated harness");
        assert!(after.ends_with(expected), "{after}");
        assert!(!after.contains("max_panes"), "{after}");
        assert!(after.contains(&format!(
            "harness_version = \"{}\"",
            env!("CARGO_PKG_VERSION")
        )));
    }
}

/// OV170-036: an older project whose team created `.hive/project.toml` upgrades with
/// `project upgrade --apply`, which then moves the old settings files into
/// `project.toml`/`project.lock`; a failed apply leaves the old layout untouched.
#[test]
fn compiled_cli_moves_old_settings_files_after_upgrading_older_projects() {
    let moved = [
        ".hive/config/role-seeds.yml",
        ".hive/config/knowledge-scope.yml",
        ".hive/config/approved-skills.yml",
        ".hive/config/project-base.json",
    ];
    for version in ["0.9.1", "0.16.1"] {
        let temporary = secure_tempdir();
        let target = temporary.path().join("consumer");
        fs::create_dir_all(&target).expect("consumer directory");
        seed_historical_project(&target, version);
        let settings = target.join(".hive/project.toml");
        fs::write(
            &settings,
            "schema_version = 1\n\n[hive]\nrange = \"0.17\"\n",
        )
        .unwrap();
        let answers = fs::read(target.join(".hive/setup-answers.yml")).unwrap();
        let target_text = target.to_str().expect("target UTF-8");
        let upgrade = |mode: &str| {
            run_hive(&[
                "project",
                "upgrade",
                "--target",
                target_text,
                mode,
                "--output",
                "json",
            ])
        };
        let failed = run_hive_with_environment(
            &[
                "project",
                "upgrade",
                "--target",
                target_text,
                "--apply",
                "--output",
                "json",
            ],
            "HIVE_PROJECT_UPGRADE_FAIL_AFTER",
            "1",
        );
        assert!(!failed.status.success(), "{version}");
        for path in moved {
            assert!(
                target.join(path).is_file(),
                "{version}: {path} kept after a failure"
            );
        }
        assert!(!target.join(".hive/project.lock").exists(), "{version}");

        require_success(&upgrade("--apply"), version);
        for path in moved {
            assert!(!target.join(path).exists(), "{version}: {path} moved");
        }
        let text = fs::read_to_string(&settings).unwrap();
        assert!(
            text.starts_with("schema_version = 1\n\n[hive]\nrange = \"0.17\"\n"),
            "{text}"
        );
        assert!(text.contains("[sections.skills]"), "{version}");
        let lock = fs::read_to_string(target.join(".hive/project.lock")).unwrap();
        assert!(lock.contains("path = \".hive/config/project-base.json\"\ncontent = "));
        // The upgrade may migrate answers, but Copier's answers file keeps its path.
        assert!(
            target.join(".hive/setup-answers.yml").is_file(),
            "{version}: Copier's answers file stays"
        );
        assert!(!text.contains(&String::from_utf8_lossy(&answers).into_owned()));
        require_success(&upgrade("--validate"), version);
        require_success(
            &run_hive(&[
                "project",
                "sync",
                "--target",
                target_text,
                "--check",
                "--output",
                "json",
            ]),
            version,
        );
    }
}

#[test]
fn compiled_cli_adds_the_orchestrator_skill_when_a_016_project_upgrades() {
    // OV170-158: the product orchestrator Skill reaches a project set up by the last stable
    // release, byte-identical to the shipped body, through the ordinary project upgrade.
    // OV170-197: the overclock Skill rides along in the same suites.
    // OV170-236: so does the orchestrator-cloud Skill.
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    fs::create_dir_all(&target).expect("consumer directory");
    seed_historical_project(&target, "0.16.1");
    let skill = target.join(".agents/skills/orchestrator/SKILL.md");
    let overclock = target.join(".agents/skills/overclock/SKILL.md");
    let cloud = target.join(".agents/skills/orchestrator-cloud/SKILL.md");
    assert!(!skill.exists());
    assert!(!overclock.exists());
    assert!(!cloud.exists());
    // OV170-253: and the wrap-up Skill.
    let wrap_up = target.join(".agents/skills/wrap-up/SKILL.md");
    assert!(!wrap_up.exists());
    for mode in ["--apply", "--validate"] {
        require_success(
            &run_hive(&[
                "project",
                "upgrade",
                "--target",
                target.to_str().expect("target UTF-8"),
                mode,
                "--output",
                "json",
            ]),
            mode,
        );
    }
    assert_eq!(
        fs::read(&skill).expect("orchestrator Skill after upgrade"),
        fs::read(root().join("harness/skills/orchestrator/SKILL.md")).expect("shipped Skill")
    );
    assert_eq!(
        fs::read(&overclock).expect("overclock Skill after upgrade"),
        fs::read(root().join("harness/skills/overclock/SKILL.md")).expect("shipped Skill")
    );
    assert_eq!(
        fs::read(&cloud).expect("orchestrator-cloud Skill after upgrade"),
        fs::read(root().join("harness/skills/orchestrator-cloud/SKILL.md")).expect("shipped Skill")
    );
    assert_eq!(
        fs::read(&wrap_up).expect("wrap-up Skill after upgrade"),
        fs::read(root().join("harness/skills/wrap-up/SKILL.md")).expect("shipped Skill")
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn compiled_cli_retires_team_execution_multi_goal_and_run_when_a_016_project_upgrades() {
    // OV170-238: parallel work moved to `orchestrator`, and `run` is no longer a Skill. Upgrading
    // a 0.16.1 project deletes only the retired copies that still match the authenticated base
    // and keeps a locally edited one. The selection merges into the current owners.
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    fs::create_dir_all(&target).expect("consumer directory");
    seed_historical_project(&target, "0.16.1");

    let harness_path = target.join(".hive/config/harness.toml");
    let harness = fs::read_to_string(&harness_path).expect("historical harness");
    let replacement = "selected_project_skills = [\"athena\", \"multi-goal\", \"poseidon\", \"run\", \"team-execution\"]";
    let rewritten = harness
        .lines()
        .map(|line| {
            if line.starts_with("selected_project_skills = ") {
                replacement
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&harness_path, rewritten).expect("historical selection");
    write_historical_project_base(&target, "0.16.1");

    let retired_unmodified = [
        ".agents/skills/multi-goal/SKILL.md",
        ".agents/skills/multi-goal/agents/openai.yaml",
        ".agents/skills/run/SKILL.md",
        ".agents/skills/run/references/checkpoint.md",
        ".agents/skills/run/references/handoff.md",
        ".agents/skills/run/references/policy-review.md",
        ".agents/skills/run/references/resume.md",
        ".agents/skills/team-execution/references/mediation.md",
    ];
    for path in retired_unmodified {
        assert!(target.join(path).is_file(), "seeded {path}");
    }
    let edited = target.join(".agents/skills/team-execution/SKILL.md");
    let mut edited_bytes = fs::read(&edited).expect("historical team-execution Skill");
    edited_bytes.extend_from_slice(b"\n# my local note\n");
    fs::write(&edited, &edited_bytes).expect("edit team-execution Skill");

    for mode in ["--apply", "--validate"] {
        require_success(
            &run_hive(&[
                "project",
                "upgrade",
                "--target",
                target.to_str().expect("target UTF-8"),
                mode,
                "--output",
                "json",
            ]),
            mode,
        );
    }

    for path in retired_unmodified {
        assert!(!target.join(path).exists(), "retired copy {path} remains");
    }
    assert!(!target.join(".agents/skills/multi-goal").exists());
    assert!(!target.join(".agents/skills/run").exists());
    assert_eq!(
        fs::read(&edited).expect("edited Skill kept"),
        edited_bytes,
        "a locally edited retired Skill is user data"
    );
    let current = fs::read_to_string(&harness_path).expect("current harness");
    for retired in ["multi-goal", "run", "team-execution"] {
        assert!(!current.contains(&format!("\"{retired}\"")), "{retired}");
    }
    for owner in ["athena", "orchestrator", "poseidon"] {
        assert!(current.contains(&format!("\"{owner}\"")), "{owner}");
    }
    for (path, shipped) in [
        (
            ".agents/skills/poseidon/references/mediation.md",
            "harness/skills/poseidon/references/mediation.md",
        ),
        (
            ".agents/skills/athena/references/checkpoint.md",
            "harness/skills/athena/references/checkpoint.md",
        ),
        (
            ".agents/skills/athena/references/handoff.md",
            "harness/skills/athena/references/handoff.md",
        ),
        (
            ".agents/skills/athena/references/policy-review.md",
            "harness/skills/athena/references/policy-review.md",
        ),
        (
            ".agents/skills/athena/references/resume.md",
            "harness/skills/athena/references/resume.md",
        ),
    ] {
        assert_eq!(
            fs::read(target.join(path)).expect("moved reference after upgrade"),
            fs::read(root().join(shipped)).expect("shipped reference"),
            "{path}"
        );
    }
}

fn git(target: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(target)
        .args(arguments)
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {arguments:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn predecessor_page(name: &str) -> Vec<u8> {
    let path = root()
        .join("tests/fixtures/project-predecessors/0.15.3/pages")
        .join(name);
    let text = String::from_utf8(fs::read(path).expect("predecessor page")).expect("UTF-8");
    text.replace("\r\n", "\n").into_bytes()
}

const PAGES: [(&str, &str); 3] = [
    (".hive/.gitignore", "gitignore"),
    (".hive/README.md", "README.md"),
    (".hive/team/roles/README.md", "team/roles/README.md"),
];

/// A 0.15.3 project in Git with the pages that release wrote.
fn seed_0_15_3_repository(target: &Path) {
    fs::create_dir_all(target).expect("consumer directory");
    seed_historical_project(target, "0.15.3");
    for (path, fixture) in PAGES {
        fs::write(target.join(path), predecessor_page(fixture)).expect("old page");
    }
    git(target, &["init", "--quiet"]);
    git(target, &["config", "user.name", "Hive test"]);
    git(target, &["config", "user.email", "test@example.invalid"]);
    git(target, &["config", "core.autocrlf", "false"]);
}

fn upgrade(target: &Path) -> Value {
    let user_root = target.parent().expect("consumer parent").join("user-root");
    let output = run_hive(&[
        "project",
        "upgrade",
        "--target",
        target.to_str().expect("target UTF-8"),
        "--apply",
        "--user-root",
        user_root.to_str().expect("user root UTF-8"),
        "--output",
        "json",
    ]);
    require_success(&output, "upgrade");
    serde_json::from_slice(&output.stdout).expect("upgrade result")
}

fn write_mediation_record(target: &Path) {
    let record = target.join(".hive/mediation/inbox/worker/m-1.json");
    fs::create_dir_all(record.parent().expect("inbox")).expect("inbox");
    fs::write(record, "{}\n").expect("record");
}

#[test]
fn upgrade_gives_a_0_15_3_project_the_current_pages_and_hides_mediation_records() {
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    seed_0_15_3_repository(&target);
    write_mediation_record(&target);

    let result = upgrade(&target);

    let status = git(&target, &["status", "--porcelain", "--untracked-files=all"]);
    assert!(!status.contains(".hive/mediation"), "{status}");
    for (path, fixture) in PAGES {
        let current = fs::read(root().join("harness/template").join(path)).expect("current page");
        let written = fs::read(target.join(path)).expect("upgraded page");
        assert_eq!(
            String::from_utf8_lossy(&written),
            String::from_utf8_lossy(&current).replace("\r\n", "\n"),
            "{path} from {fixture}"
        );
    }
    assert!(!result["message"]
        .as_str()
        .unwrap()
        .contains("Git already tracks"));
}

#[test]
fn upgrade_keeps_edited_pages_and_reports_tracked_mediation_records() {
    let temporary = secure_tempdir();
    let target = temporary.path().join("consumer");
    seed_0_15_3_repository(&target);
    let ignore = b"# mine\r\n/secret/\r\n/backups/\r\n";
    fs::write(target.join(".hive/.gitignore"), ignore).expect("edited ignore");
    let edited = b"# my own notes\n";
    fs::write(target.join(".hive/README.md"), edited).expect("edited readme");
    fs::write(target.join(".hive/team/roles/README.md"), edited).expect("edited roles");
    write_mediation_record(&target);
    git(&target, &["add", "--force", ".hive/mediation"]);
    let index = git(&target, &["ls-files", "--stage"]);

    let result = upgrade(&target);

    let written = fs::read(target.join(".hive/.gitignore")).expect("ignore");
    assert!(written.starts_with(ignore), "user lines stay first");
    let written = String::from_utf8(written).expect("UTF-8");
    assert!(written.contains("\r\n/mediation/\r\n"), "{written}");
    assert_eq!(written.matches("/backups/").count(), 1);
    assert_eq!(fs::read(target.join(".hive/README.md")).unwrap(), edited);
    assert_eq!(
        fs::read(target.join(".hive/team/roles/README.md")).unwrap(),
        edited
    );
    assert_eq!(git(&target, &["ls-files", "--stage"]), index);
    assert!(target
        .join(".hive/mediation/inbox/worker/m-1.json")
        .is_file());
    let message = result["message"].as_str().expect("message");
    assert!(message.contains("Git already tracks"), "{message}");
}
