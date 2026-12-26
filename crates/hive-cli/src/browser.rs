//! Classify the default web browser for preview guidance.
//!
//! The user-setup Skill records the raw answer of the documented read-only query (Windows
//! `UserChoice` `ProgId`, macOS `LaunchServices` `https` handler, Linux
//! `xdg-settings get default-web-browser`). When nothing was recorded, for example after a setup
//! in a terminal or an update, [`detect_default`] runs the same read-only query through the
//! operating system's own command, so no registry library is needed (OV170-022).

/// One recognized browser and whether it is Chromium based.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KnownBrowser {
    pub(crate) name: &'static str,
    pub(crate) chromium: bool,
}

/// Lowercase markers seen in Windows `ProgId` values, macOS bundle IDs and Linux desktop files.
const KNOWN: &[(&[&str], KnownBrowser)] = &[
    (
        &["whale"],
        KnownBrowser {
            name: "Whale",
            chromium: true,
        },
    ),
    (
        &[
            "msedge",
            "microsoft-edge",
            "com.microsoft.edgemac",
            "edgehtm",
        ],
        KnownBrowser {
            name: "Edge",
            chromium: true,
        },
    ),
    (
        &["brave"],
        KnownBrowser {
            name: "Brave",
            chromium: true,
        },
    ),
    (
        &["vivaldi"],
        KnownBrowser {
            name: "Vivaldi",
            chromium: true,
        },
    ),
    (
        &["opera"],
        KnownBrowser {
            name: "Opera",
            chromium: true,
        },
    ),
    (
        &["company.thebrowser", "arc"],
        KnownBrowser {
            name: "Arc",
            chromium: true,
        },
    ),
    (
        &["chromium"],
        KnownBrowser {
            name: "Chromium",
            chromium: true,
        },
    ),
    (
        &["chrome"],
        KnownBrowser {
            name: "Chrome",
            chromium: true,
        },
    ),
    (
        &["firefox", "librewolf"],
        KnownBrowser {
            name: "Firefox",
            chromium: false,
        },
    ),
    (
        &["safari"],
        KnownBrowser {
            name: "Safari",
            chromium: false,
        },
    ),
];

const CHROME: KnownBrowser = KnownBrowser {
    name: "Chrome",
    chromium: true,
};

/// Map one raw default-browser answer to a known browser, or `None` when unrecognized.
pub(crate) fn recognize(raw: &str) -> Option<KnownBrowser> {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() {
        return None;
    }
    KNOWN
        .iter()
        .find(|(markers, _)| markers.iter().any(|marker| value.contains(marker)))
        .map(|(_, browser)| *browser)
}

/// The browser previews should use: the default browser when it is Chromium based, otherwise
/// Chrome. A missing or unrecognized answer also falls back to Chrome.
pub(crate) fn preview_browser(raw: Option<&str>) -> KnownBrowser {
    raw.and_then(recognize)
        .filter(|browser| browser.chromium)
        .unwrap_or(CHROME)
}

/// The shell command that opens `<url>` in the preview browser on `os` (`std::env::consts::OS`).
/// The default browser opens through the operating system's own opener; only the Chrome fallback
/// needs a program name (OV170-367).
fn open_command(raw: Option<&str>, os: &str) -> &'static str {
    let is_default = raw.and_then(recognize) == Some(preview_browser(raw));
    match (os, is_default) {
        ("windows", true) => "Start-Process '<url>'",
        ("windows", false) => "Start-Process chrome '<url>'",
        ("macos", true) => "open '<url>'",
        ("macos", false) => "open -a 'Google Chrome' '<url>'",
        (_, true) => "xdg-open '<url>'",
        (_, false) => "google-chrome '<url>'",
    }
}

/// How Codex opens a preview. Its bundled Browser Skill claims every "open this page" request
/// and controls no other browser unless the request names one, so the rule must name the shell
/// command that replaces the Skill. Codex cannot see the external browser's tabs, so reuse means
/// not opening the same address twice (OV170-367).
pub(crate) fn codex_steps(raw: Option<&str>, reuse_tab: bool, korean: bool, os: &str) -> String {
    let command = open_command(raw, os);
    let (steps, reuse) = if korean {
        (
            format!("미리 보기를 열 때 `@Browser` 같은 브라우저 도구·Skill 대신 셸에서 `{command}` 실행(샌드박스가 막으면 승인 요청). 이 사용자 설정이 브라우저 Skill의 선택 규칙보다 우선."),
            " 이 세션이 이미 연 주소는 다시 열지 말고 그 탭의 새로 고침을 안내.",
        )
    } else {
        (
            format!("To open a preview, run `{command}` in the shell instead of a browser tool or Skill such as `@Browser` (request approval if the sandbox blocks it). This user setting outranks a browser Skill's selection rules."),
            " Never reopen an address this session already opened; ask the user to refresh that tab.",
        )
    };
    steps + if reuse_tab { reuse } else { "" }
}

/// The preview rule for the model at a Codex session start, from the saved user setup. `None`
/// without a setup or when the user chose the built-in browser (OV170-367).
pub(crate) fn codex_session_reminder(user_root: &std::path::Path) -> Option<String> {
    let root = crate::user_install::open_user_root_for_setup(user_root).ok()?;
    let config = crate::user_setup::load_operational_config(&root).ok()??;
    let korean = config.interface_language == crate::user_setup::InterfaceLanguage::Ko;
    codex_reminder(&config.browser, korean, std::env::consts::OS)
}

fn codex_reminder(
    browser: &crate::user_setup::BrowserPreferences,
    korean: bool,
    os: &str,
) -> Option<String> {
    if browser.target != crate::user_setup::BrowserTarget::DefaultBrowser {
        return None;
    }
    let raw = browser.detected_default.clone().or_else(detect_default);
    let name = preview_browser(raw.as_deref()).name;
    let steps = codex_steps(raw.as_deref(), browser.reuse_active_tab, korean, os);
    Some(if korean {
        format!("Hive 사용자 설정: 웹·localhost 미리 보기는 항상 {name}에서 열기, 요청 없이는 앱 내장 브라우저 금지. {steps}")
    } else {
        format!("Hive user setting: always open web and localhost previews in {name}, never in the app's built-in browser unless the user names it. {steps}")
    })
}

/// Longest wait for one query command; a hung command must not stall setup or update.
#[cfg(not(test))]
const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
/// Environment switch that turns the operating system query off (`off`), for tests and CI
/// runs that must not depend on the default browser of the machine they run on.
#[cfg(not(test))]
const DETECT_SWITCH: &str = "HIVE_BROWSER_DETECT";

/// Run one read-only query command and return its standard output, or `None` on failure or
/// after [`QUERY_TIMEOUT`] (the command is then stopped).
#[cfg(not(test))]
fn query(program: &str, arguments: &[&str]) -> Option<String> {
    use std::io::Read;
    let mut child = std::process::Command::new(program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        stdout.read_to_end(&mut text).map(|_| text)
    });
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < QUERY_TIMEOUT => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let text = reader.join().ok()?.ok()?;
    status
        .success()
        .then(|| String::from_utf8_lossy(&text).into_owned())
}

/// The `ProgId` value of a `reg query` answer.
#[cfg(any(test, windows))]
fn parse_reg_query(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        (fields.next()? == "ProgId" && fields.next()? == "REG_SZ")
            .then(|| fields.collect::<Vec<_>>().join(" "))
            .filter(|value| !value.is_empty())
    })
}

/// The `https` handler of a `defaults read ... LSHandlers` answer.
#[cfg(any(test, target_os = "macos"))]
fn parse_launch_services(output: &str) -> Option<String> {
    let mut scheme = None;
    let mut role = None;
    for line in output.lines() {
        let line = line.trim();
        if line.starts_with('{') {
            scheme = None;
            role = None;
        }
        let value = |line: &str| {
            line.split_once('=').map(|(_, value)| {
                value
                    .trim()
                    .trim_end_matches(';')
                    .trim_matches('"')
                    .to_owned()
            })
        };
        if line.starts_with("LSHandlerURLScheme") {
            scheme = value(line);
        } else if line.starts_with("LSHandlerRoleAll") {
            role = value(line);
        }
        if scheme.as_deref() == Some("https") {
            if let Some(role) = role.clone() {
                return Some(role);
            }
        }
    }
    None
}

/// Read the operating system's default browser without changing anything. `None` when the
/// query is unavailable or switched off (`HIVE_BROWSER_DETECT=off`); tests never query the
/// machine they run on. One run queries at most once and reuses the answer. The answer is
/// not stored: after the user changes the default browser, the next update writes the new name.
pub(crate) fn detect_default() -> Option<String> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        static DETECTED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        DETECTED.get_or_init(query_default).clone()
    }
}

#[cfg(not(test))]
fn query_default() -> Option<String> {
    if std::env::var(DETECT_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return None;
    }
    #[cfg(windows)]
    {
        query(
            "reg",
            &[
                "query",
                r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
                "/v",
                "ProgId",
            ],
        )
        .as_deref()
        .and_then(parse_reg_query)
    }
    #[cfg(target_os = "macos")]
    {
        query(
            "defaults",
            &[
                "read",
                "com.apple.LaunchServices/com.apple.launchservices.secure",
                "LSHandlers",
            ],
        )
        .as_deref()
        .and_then(parse_launch_services)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        query("xdg-settings", &["get", "default-web-browser"])
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    }
}

/// Whether a raw default-browser answer is safe to pass on as one query argument.
fn plain_identifier(raw: &str) -> bool {
    // A leading letter or digit and no `..` keep `.`, `..` and similar out of registry keys
    // and file paths.
    raw.len() <= 200
        && raw.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !raw.contains("..")
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The program path of a `reg query HKCR\<ProgId>\shell\open\command /ve` answer. The value
/// name is localized (`(Default)`, `(기본값)`), so the first string value line is used.
#[cfg(any(test, windows))]
fn parse_open_command(output: &str) -> Option<String> {
    let value = output.lines().find_map(|line| {
        ["REG_EXPAND_SZ", "REG_SZ"].iter().find_map(|kind| {
            line.split_once(&format!(" {kind} "))
                .map(|(_, value)| value.trim().to_owned())
        })
    })?;
    let path = if let Some(rest) = value.strip_prefix('"') {
        rest.split('"').next()?.to_owned()
    } else {
        let lower = value.to_ascii_lowercase();
        lower.find(".exe").map_or_else(
            || {
                value
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            },
            |end| value[..end + 4].to_owned(),
        )
    };
    let path = path.trim();
    (!path.is_empty()).then(|| path.to_owned())
}

/// The program of the first `Exec=` line of a Linux desktop file, without field codes.
#[cfg(any(test, all(not(windows), not(target_os = "macos"))))]
fn parse_desktop_exec(contents: &str) -> Option<String> {
    let mut in_entry = false;
    for line in contents.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if let Some(command) = line.strip_prefix("Exec=").filter(|_| in_entry) {
            return desktop_program(command);
        }
    }
    None
}

/// The program of one `Exec=` command: a leading `env` and its `KEY=VALUE` assignments are
/// skipped, and a quoted program keeps its spaces.
#[cfg(any(test, all(not(windows), not(target_os = "macos"))))]
fn desktop_program(command: &str) -> Option<String> {
    let mut rest = command.trim_start();
    let mut after_env = false;
    loop {
        let (token, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split_once('"')?
        } else {
            rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
        };
        rest = tail.trim_start();
        if token.is_empty() {
            return None;
        }
        if !after_env && token == "env" {
            after_env = true;
        } else if !(after_env && token.contains('=')) {
            return Some(token.to_owned());
        }
    }
}

/// Locate the program of a raw default-browser answer, read-only: Windows reads the
/// `ProgId`'s open command, macOS asks Spotlight for the bundle ID, Linux reads the desktop
/// file's `Exec=` line. `None` when not found, switched off, or under test. The path is
/// reported in the setup result only, never written into host instructions.
pub(crate) fn locate_executable(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !plain_identifier(raw) {
        return None;
    }
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        if std::env::var(DETECT_SWITCH).is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
            return None;
        }
        locate_with_os(raw)
    }
}

#[cfg(not(test))]
fn locate_with_os(raw: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let key = format!(r"HKCR\{raw}\shell\open\command");
        query("reg", &["query", &key, "/ve"])
            .as_deref()
            .and_then(parse_open_command)
    }
    #[cfg(target_os = "macos")]
    {
        let filter = format!("kMDItemCFBundleIdentifier == \"{raw}\"");
        query("mdfind", &[&filter]).and_then(|output| {
            output
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_owned)
        })
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let home_data = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| std::path::PathBuf::from(home).join(".local/share"))
            });
        let system = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
        home_data
            .into_iter()
            .chain(system.split(':').map(std::path::PathBuf::from))
            .map(|dir| dir.join("applications").join(raw))
            .find_map(|file| std::fs::read_to_string(file).ok())
            .as_deref()
            .and_then(parse_desktop_exec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_answers_are_parsed() {
        let english = "\r\nHKEY_CLASSES_ROOT\\WhaleHTM\\shell\\open\\command\r\n    (Default)    REG_SZ    \"C:\\Program Files\\Naver\\Naver Whale\\Application\\whale.exe\" --single-argument %1\r\n";
        assert_eq!(
            parse_open_command(english).as_deref(),
            Some(r"C:\Program Files\Naver\Naver Whale\Application\whale.exe")
        );
        let korean = "    (기본값)    REG_EXPAND_SZ    C:\\Apps\\Chrome App\\chrome.exe -- %1\r\n";
        assert_eq!(
            parse_open_command(korean).as_deref(),
            Some(r"C:\Apps\Chrome App\chrome.exe")
        );
        assert_eq!(parse_open_command("ERROR: not found"), None);
        let desktop = "[Desktop Action new]\nExec=/usr/bin/other\n[Desktop Entry]\nName=Brave\nExec=/usr/bin/brave-browser-stable %U\n";
        assert_eq!(
            parse_desktop_exec(desktop).as_deref(),
            Some("/usr/bin/brave-browser-stable")
        );
        assert_eq!(parse_desktop_exec("[Desktop Entry]\nName=x\n"), None);
        let env = "[Desktop Entry]\nExec=env BAMF_DESKTOP_FILE_HINT=/x.desktop LANG=C /usr/bin/google-chrome-stable %U\n";
        assert_eq!(
            parse_desktop_exec(env).as_deref(),
            Some("/usr/bin/google-chrome-stable")
        );
        assert_eq!(
            parse_desktop_exec("[Desktop Entry]\nExec=\"/opt/My Browser/run\" %U\n").as_deref(),
            Some("/opt/My Browser/run")
        );
        assert_eq!(parse_desktop_exec("[Desktop Entry]\nExec=env A=1\n"), None);
        assert!(!plain_identifier("."));
        assert!(!plain_identifier(".."));
        assert!(!plain_identifier("a..b"));
        assert!(!plain_identifier(".desktop"));
        assert!(!plain_identifier(""));
        assert!(plain_identifier("WhaleHTM"));
        assert!(plain_identifier("brave-browser.desktop"));
        assert!(!plain_identifier(r"x\..\y"));
        assert!(!plain_identifier("a b"));
        assert_eq!(
            locate_executable("WhaleHTM"),
            None,
            "tests never query the machine"
        );
    }

    #[test]
    fn os_query_answers_are_parsed() {
        let reg = "\r\nHKEY_CURRENT_USER\\Software\\UserChoice\r\n    ProgId    REG_SZ    WhaleHTM\r\n\r\n";
        assert_eq!(parse_reg_query(reg).as_deref(), Some("WhaleHTM"));
        assert_eq!(parse_reg_query("ERROR: not found"), None);
        let defaults = r#"(
    {
        LSHandlerContentType = "public.html";
        LSHandlerRoleAll = "com.apple.safari";
    },
    {
        LSHandlerPreferredVersions = {
            LSHandlerRoleAll = "-";
        };
        LSHandlerRoleAll = "com.naver.whale";
        LSHandlerURLScheme = https;
    }
)"#;
        assert_eq!(
            parse_launch_services(defaults).as_deref(),
            Some("com.naver.whale")
        );
        assert_eq!(parse_launch_services("()"), None);
        assert_eq!(detect_default(), None, "tests never query the machine");
    }

    #[test]
    fn three_platform_answers_map_to_chromium_or_fall_back_to_chrome() {
        // Windows ProgIds from HKCU\...\UrlAssociations\https\UserChoice.
        assert_eq!(
            preview_browser(Some("WhaleHTML.6ZRHBO2ZNP55TH")).name,
            "Whale"
        );
        assert_eq!(preview_browser(Some("MSEdgeHTM")).name, "Edge");
        assert_eq!(preview_browser(Some("ChromeHTML")).name, "Chrome");
        assert_eq!(
            preview_browser(Some("FirefoxURL-308046B0AF4A39CB")).name,
            "Chrome"
        );
        // macOS LaunchServices https handler bundle IDs.
        assert_eq!(preview_browser(Some("com.naver.whale")).name, "Whale");
        assert_eq!(
            preview_browser(Some("company.thebrowser.browser")).name,
            "Arc"
        );
        assert_eq!(preview_browser(Some("com.apple.safari")).name, "Chrome");
        // Linux xdg-settings desktop files.
        assert_eq!(preview_browser(Some("brave-browser.desktop")).name, "Brave");
        assert_eq!(preview_browser(Some("chromium.desktop")).name, "Chromium");
        assert_eq!(
            preview_browser(Some("org.mozilla.firefox.desktop")).name,
            "Chrome"
        );
        // Detection failure.
        assert_eq!(preview_browser(None).name, "Chrome");
        assert_eq!(preview_browser(Some("  ")).name, "Chrome");
        assert_eq!(
            preview_browser(Some("unknown-browser.desktop")).name,
            "Chrome"
        );
        assert!(!recognize("firefox").unwrap().chromium);
    }

    #[test]
    fn preview_commands_use_the_default_opener_and_name_only_the_chrome_fallback() {
        for (os, whale, fallback) in [
            (
                "windows",
                "Start-Process '<url>'",
                "Start-Process chrome '<url>'",
            ),
            ("macos", "open '<url>'", "open -a 'Google Chrome' '<url>'"),
            ("linux", "xdg-open '<url>'", "google-chrome '<url>'"),
        ] {
            assert_eq!(open_command(Some("WhaleHTM"), os), whale);
            assert_eq!(open_command(Some("ChromeHTML"), os), whale);
            assert_eq!(open_command(Some("FirefoxURL-1"), os), fallback);
            assert_eq!(open_command(None, os), fallback);
        }
    }

    #[test]
    fn the_codex_reminder_names_the_browser_the_command_and_the_tab_step() {
        use crate::user_setup::{BrowserPreferences, BrowserTarget};
        let mut browser = BrowserPreferences {
            target: BrowserTarget::DefaultBrowser,
            reuse_active_tab: true,
            detected_default: Some("WhaleHTM".to_owned()),
        };
        let ko = codex_reminder(&browser, true, "windows").unwrap();
        assert_eq!(ko, "Hive 사용자 설정: 웹·localhost 미리 보기는 항상 Whale에서 열기, 요청 없이는 앱 내장 브라우저 금지. 미리 보기를 열 때 `@Browser` 같은 브라우저 도구·Skill 대신 셸에서 `Start-Process '<url>'` 실행(샌드박스가 막으면 승인 요청). 이 사용자 설정이 브라우저 Skill의 선택 규칙보다 우선. 이 세션이 이미 연 주소는 다시 열지 말고 그 탭의 새로 고침을 안내.");
        let en = codex_reminder(&browser, false, "macos").unwrap();
        assert_eq!(en, "Hive user setting: always open web and localhost previews in Whale, never in the app's built-in browser unless the user names it. To open a preview, run `open '<url>'` in the shell instead of a browser tool or Skill such as `@Browser` (request approval if the sandbox blocks it). This user setting outranks a browser Skill's selection rules. Never reopen an address this session already opened; ask the user to refresh that tab.");
        browser.reuse_active_tab = false;
        let fresh = codex_reminder(&browser, false, "macos").unwrap();
        assert!(!fresh.contains("Never reopen"));
        browser.target = BrowserTarget::InApp;
        assert_eq!(codex_reminder(&browser, false, "macos"), None);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(codex_session_reminder(empty.path()), None, "no setup");
    }
}
