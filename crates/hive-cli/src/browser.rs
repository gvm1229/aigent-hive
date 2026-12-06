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

/// Run one read-only query command and return its standard output, or `None`.
#[cfg(not(test))]
fn query(program: &str, arguments: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The `ProgId` value of a `reg query` answer.
fn parse_reg_query(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        (fields.next()? == "ProgId" && fields.next()? == "REG_SZ")
            .then(|| fields.collect::<Vec<_>>().join(" "))
            .filter(|value| !value.is_empty())
    })
}

/// The `https` handler of a `defaults read ... LSHandlers` answer.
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
/// query is unavailable; tests never query the machine they run on.
pub(crate) fn detect_default() -> Option<String> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(all(not(test), windows))]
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
    #[cfg(all(not(test), target_os = "macos"))]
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
    #[cfg(all(not(test), not(windows), not(target_os = "macos")))]
    {
        query("xdg-settings", &["get", "default-web-browser"])
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
