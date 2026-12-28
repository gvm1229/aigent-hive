//! OV170-450 with the real program: a setup and an install put deleted Hive files back, name
//! them, and keep what the user changed. The host programs are the update matrix's stand-ins.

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
