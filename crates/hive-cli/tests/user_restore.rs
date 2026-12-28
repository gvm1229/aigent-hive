//! OV170-450 with the real program: a setup, an install and an update put deleted Hive files back
//! and name them, keep what the user changed, and a check names what is deleted. The host
//! programs are the update matrix's stand-ins.

mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const HOSTS: [&str; 3] = ["claude", "codex", "antigravity"];
const DIRECTIVE: &str = ".agents/directives/00-hive-user.md";
const OWN_FILE: &str = ".agents/directives/99-mine.md";

struct Home {
    _base: tempfile::TempDir,
    root: PathBuf,
    path: std::ffi::OsString,
    host: &'static str,
}

impl Home {
    fn new(host: &'static str) -> Self {
        let base = tempfile::tempdir_in(hive_core::normalize_platform_root(&std::env::temp_dir()))
            .expect("disposable folder");
        let folder = hive_core::normalize_platform_root(&base.path().canonicalize().unwrap());
        let root = folder.join("home");
        let bin = folder.join("fake-bin");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&bin).unwrap();
        install_host_stand_in(&bin, host);
        let mut path = bin.into_os_string();
        path.push(if cfg!(windows) { ";" } else { ":" });
        path.push(if cfg!(windows) {
            std::env::var_os("PATH").unwrap_or_default()
        } else {
            "/usr/bin:/bin".into()
        });
        let answers = json!({
            "schema_version": 1, "interface_language": "en", "selected_hosts": [host],
            "wiki": {"enabled": true, "language": "en", "backend": "markdown"},
            "profile": {"contexts": ["non-developer"]}, "persona": {"id": "balanced"},
            "skills": {"mode": "all"}, "update_check": {"enabled": false},
            "usage_guard": {"enabled": false, "stop_remaining_percent": 20,
                "codexbar_fallback_enabled": false, "discord": {"enabled": false}},
            "judge_invocation": "explicit",
        });
        fs::write(folder.join("answers.json"), answers.to_string()).unwrap();
        let home = Self {
            _base: base,
            root,
            path,
            host,
        };
        let first = home.json(&home.setup());
        assert_eq!(first["exit_code"], 0, "{host}: {first}");
        assert!(first["data"]["restored_files"].is_null(), "{host}: {first}");
        home
    }

    fn setup(&self) -> Vec<String> {
        let answers = self.root.with_file_name("answers.json");
        [
            "setup",
            "--scope",
            "user",
            "--quick-answers",
            answers.to_str().unwrap(),
            "--apply",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn install(&self) -> Vec<String> {
        [
            "install", "--scope", "user", "--hosts", self.host, "--apply",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn run(&self, arguments: &[String]) -> Output {
        support::hive()
            .args(arguments)
            .current_dir(&self.root)
            .env("HOME", &self.root)
            .env("USERPROFILE", &self.root)
            .env("PATH", &self.path)
            .env("HIVE_TEST_HOST_LOG", self.root.with_file_name("host.jsonl"))
            .env("HIVE_BROWSER_DETECT", "off")
            .stdin(Stdio::null())
            .output()
            .expect("hive runs")
    }

    fn json(&self, arguments: &[String]) -> Value {
        let mut arguments = arguments.to_vec();
        arguments.extend(["--output".to_owned(), "json".to_owned()]);
        let output = self.run(&arguments);
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    }

    /// The plugin copy the app loads. Antigravity's is written by the install; the stand-ins of
    /// Claude Code and Codex keep none, so it is made here the way those apps do.
    fn app_copy(&self) -> String {
        if self.host == "antigravity" {
            return ".gemini/config/plugins/aigent-hive".to_owned();
        }
        let source = self.root.join(format!(
            ".hive/marketplaces/{}/plugins/aigent-hive",
            self.host
        ));
        let manifest = fs::read(source.join(".claude-plugin/plugin.json")).unwrap();
        let version = serde_json::from_slice::<Value>(&manifest).unwrap()["version"]
            .as_str()
            .unwrap()
            .to_owned();
        let copy = format!(
            ".{}/plugins/cache/aigent-hive/aigent-hive/{version}",
            self.host
        );
        copy_tree(&source, &self.root.join(&copy));
        copy
    }

    fn skill(&self, name: &str) -> String {
        format!(
            ".hive/marketplaces/{}/plugins/aigent-hive/skills/{name}/SKILL.md",
            self.host
        )
    }

    fn delete(&self, relative: &str) -> Vec<u8> {
        let path = self.root.join(relative);
        let bytes = fs::read(&path).unwrap_or_else(|_| panic!("{}: {relative}", self.host));
        fs::remove_file(path).unwrap();
        bytes
    }
}

fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn install_host_stand_in(bin: &Path, host: &str) {
    let (program, source) = if host == "antigravity" {
        ("agy", "agy-stub.py")
    } else {
        (host, "plugin-host-stub.py")
    };
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/native-orchestration")
        .join(source);
    let script = bin.join(format!("{program}.py"));
    fs::copy(source, &script).expect("host stand-in");
    let python = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args(["-c", "import sys;print(sys.executable)"])
        .output()
        .expect("python runs");
    let python = String::from_utf8(python.stdout).unwrap();
    let python = python.trim();
    if cfg!(windows) {
        fs::write(
            bin.join(format!("{program}.cmd")),
            format!("@\"{python}\" \"%~dp0{program}.py\" %*\r\n"),
        )
        .unwrap();
    } else {
        let launcher = bin.join(program);
        let text = fs::read_to_string(&script).unwrap();
        fs::write(&launcher, format!("#!{python}\n{text}")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

#[test]
fn setup_and_install_put_back_and_name_deleted_skills_and_directives() {
    for host in HOSTS {
        let home = Home::new(host);
        fs::write(home.root.join(OWN_FILE), "mine\n").unwrap();
        let skills = [home.skill("advisor"), home.skill("wrap-up")];
        for command in [home.setup(), home.install()] {
            let deleted = [skills[0].as_str(), skills[1].as_str(), DIRECTIVE]
                .map(|relative| (relative, home.delete(relative)));
            let result = home.json(&command);
            assert_eq!(result["exit_code"], 0, "{host} {command:?}: {result}");
            assert_eq!(
                result["data"]["restored_files"]["files"],
                json!([DIRECTIVE, skills[0], skills[1]]),
                "{host} {command:?}: {result}"
            );
            for (relative, bytes) in deleted {
                assert_eq!(
                    fs::read(home.root.join(relative)).unwrap(),
                    bytes,
                    "{host} {relative}"
                );
            }
            // The text a person reads names them too.
            home.delete(DIRECTIVE);
            let output = home.run(&command);
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(
                text.contains(&format!("Put back 1 missing Hive file(s): {DIRECTIVE}.")),
                "{host} {command:?}: {text}"
            );
        }
        assert_eq!(fs::read(home.root.join(OWN_FILE)).unwrap(), b"mine\n");
    }
}

#[test]
fn a_setup_keeps_a_changed_skill_while_it_puts_a_deleted_one_back() {
    for host in HOSTS {
        let home = Home::new(host);
        let changed = home.root.join(home.skill("advisor"));
        let mut mine = fs::read(&changed).unwrap();
        mine.extend_from_slice(b"\nMINE\n");
        fs::write(&changed, &mine).unwrap();
        let deleted = home.skill("wrap-up");
        home.delete(&deleted);
        let result = home.json(&home.setup());
        assert_eq!(result["exit_code"], 0, "{host}: {result}");
        assert_eq!(
            result["data"]["restored_files"]["files"],
            json!([deleted]),
            "{host}: {result}"
        );
        assert_eq!(fs::read(&changed).unwrap(), mine, "{host}");
    }
}

/// The step `hive update` leaves to the new program, after an older or newer one installed it.
#[test]
fn an_update_names_every_deleted_file_it_puts_back() {
    for host in HOSTS {
        let home = Home::new(host);
        let guidance = match host {
            "claude" => ".claude/CLAUDE.md",
            "codex" => ".codex/AGENTS.md",
            _ => ".gemini/GEMINI.md",
        };
        let guide = ".hive/guides/discord-usage-notifications.html";
        let skill = home.skill("advisor");
        let mut deleted = vec![DIRECTIVE, guidance, guide, skill.as_str()];
        deleted.sort_unstable();
        for relative in &deleted {
            home.delete(relative);
        }
        let update = [
            "__complete-user-update",
            "--user-root",
            home.root.to_str().unwrap(),
            "--interaction",
            "non-interactive",
            "--protocol",
            "1",
        ]
        .map(str::to_owned);
        let output = home.run(&update);
        let result: Value =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        assert_eq!(result["exit_code"], 0, "{host}: {result}");
        assert_eq!(
            result["data"]["restored_files"]["files"],
            json!(deleted),
            "{host}: {result}"
        );
        let note = result["data"]["restored_files"]["note"].as_str().unwrap();
        assert!(
            result["message"].as_str().unwrap().contains(note),
            "{host}: {result}"
        );
    }
}

#[test]
fn a_check_names_every_deleted_file_and_the_command_that_puts_it_back() {
    for host in HOSTS {
        let home = Home::new(host);
        let copy = home.app_copy();
        let check =
            ["install", "--scope", "user", "--hosts", host, "--validate"].map(str::to_owned);
        let healthy = home.json(&check);
        assert_eq!(healthy["exit_code"], 0, "{host}: {healthy}");

        let in_copy = format!("{copy}/skills/advisor/SKILL.md");
        let source = home.skill("wrap-up");
        for deleted in [
            vec![in_copy.as_str()],
            vec![DIRECTIVE, source.as_str(), in_copy.as_str()],
        ] {
            let mut deleted = deleted;
            deleted.sort_unstable();
            let bytes = deleted
                .iter()
                .map(|relative| home.delete(relative))
                .collect::<Vec<_>>();
            let result = home.json(&check);
            assert_eq!(result["exit_code"], 5, "{host}: {result}");
            assert_eq!(
                result["data"]["missing_files"],
                json!(deleted),
                "{host}: {result}"
            );
            let message = result["message"].as_str().unwrap();
            for relative in &deleted {
                assert!(message.contains(relative), "{host}: {message}");
                assert!(!home.root.join(relative).exists(), "{host}: a check wrote");
            }
            let command = format!("hive install --scope user --hosts {host} --apply");
            assert!(
                result["next_action"]
                    .as_str()
                    .is_some_and(|next| next.ends_with(&command)),
                "{host}: {result}"
            );
            for (relative, bytes) in deleted.iter().zip(bytes) {
                fs::write(home.root.join(relative), bytes).unwrap();
            }
        }
        // The named command puts Hive's own files back. Only the real Claude Code and Codex
        // copy the plugin again, so their copy is not part of this step.
        home.delete(&source);
        if host == "antigravity" {
            home.delete(&in_copy);
        }
        let repaired = home.json(&home.install());
        assert_eq!(repaired["exit_code"], 0, "{host}: {repaired}");
        let checked = home.json(&check);
        assert_eq!(checked["exit_code"], 0, "{host}: {checked}");
    }
}

/// A folder that takes no new file stops the restore. Windows has no folder permission that a
/// test can set this way.
#[cfg(unix)]
#[test]
fn a_restore_that_cannot_be_made_names_the_command_to_run() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |folder: &Path, mode| {
        fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
    };
    for host in HOSTS {
        for by_setup in [true, false] {
            let home = Home::new(host);
            let skill = home.skill("advisor");
            home.delete(&skill);
            let folder = home.root.join(&skill).parent().unwrap().to_owned();
            mode(&folder, 0o500);
            let arguments = if by_setup {
                home.setup()
            } else {
                home.install()
            };
            let result = home.json(&arguments);
            mode(&folder, 0o755);
            assert_ne!(result["exit_code"], 0, "{host} {arguments:?}: {result}");
            let command = format!("hive install --scope user --hosts {host} --apply");
            assert!(
                result["next_action"]
                    .as_str()
                    .is_some_and(|next| next.ends_with(&command)),
                "{host} {arguments:?}: {result}"
            );
            let result = home.json(&home.install());
            assert_eq!(result["exit_code"], 0, "{host}: {result}");
            assert!(home.root.join(&skill).is_file(), "{host}");
        }
    }
}
