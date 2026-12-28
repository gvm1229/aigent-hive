//! Host programs too old for a Hive feature (OV170-248): which version is needed, and the
//! host's own update command run only after the user's yes.
//!
//! The versions live in `hive_core::host_requirements`. Setup, `hive update` and a new session
//! say it once per host, screen, current version and needed version; `hive doctor` always shows
//! everything. An unknown version, an unselected host and a feature that is turned off say
//! nothing. Reading versions and telling the user never uses the network and never holds work.
//!
//! Only a terminal copy can be read (`<host> --version`). The desktop apps and IDE extensions
//! carry their own copy whose version no official interface reports to other programs, so those
//! screens are listed as unknown and raise no notice.

use crate::run::FileSnapshot;
use crate::usage_tools::{korean, load_config, now, reading};
use crate::user_install::parse_three_part_version;
use crate::user_setup::{SelectedHost, UserSetupConfig};
use crate::{emit_action_result, ActionResult};
use hive_core::host_requirements::{
    ceiling, minimum, version_text, Host, HostFeature, HostRequirement, HostVersion, Surface,
    HOST_REQUIREMENTS,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const STATE: &str = ".hive/runtime/host-versions/notices.json";
const MAX_STATE_BYTES: usize = 64 * 1024;
/// Old combinations beyond this many are forgotten, oldest first.
const MAX_ENTRIES: usize = 64;
const LATER_SECONDS: u64 = 7 * 24 * 60 * 60;
/// A slow host program must not hold up a new session.
const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
const UPDATE_TIMEOUT: Duration = Duration::from_mins(30);
const DETAIL_CHARS: usize = 1_500;
pub(crate) const USAGE: &str = "hive host update --host <codex|claude|antigravity> [--confirm|--later|--never-ask] [--user-root <dir>] [--output json]";

pub(crate) const fn core_host(host: SelectedHost) -> Host {
    match host {
        SelectedHost::Codex => Host::Codex,
        SelectedHost::Claude => Host::Claude,
        SelectedHost::Antigravity => Host::Antigravity,
    }
}

const fn selected_host(host: Host) -> SelectedHost {
    match host {
        Host::Codex => SelectedHost::Codex,
        Host::Claude => SelectedHost::Claude,
        Host::Antigravity => SelectedHost::Antigravity,
    }
}

fn update_command(host: Host) -> String {
    let (program, argument) = host.update_command();
    format!("{program} {argument}")
}

/// What the user chose, as far as it decides which features count.
#[derive(Clone, Debug, Default)]
struct Facts {
    selected: Vec<Host>,
    usage_on: bool,
    /// The older way to measure works on any version.
    claude_status_line: bool,
    /// `disableAllHooks` stops plugin code whatever the version is.
    claude_plugin_blocked: bool,
    never_ask: Vec<Host>,
}

impl Facts {
    fn read(user_root: &Path, config: &UserSetupConfig) -> Self {
        let claude = crate::user_setup::claude_measurement_settings(user_root);
        Self {
            selected: config
                .selected_hosts
                .iter()
                .copied()
                .map(core_host)
                .collect(),
            usage_on: config.usage_monitor.enabled,
            claude_status_line: claude
                .as_ref()
                .is_some_and(|claude| claude.status_line_connected),
            claude_plugin_blocked: claude.is_some_and(|claude| claude.hooks_disabled),
            never_ask: config
                .host_updates
                .never_ask
                .iter()
                .copied()
                .map(core_host)
                .collect(),
        }
    }

    /// Whether a newer version would bring this feature back for this user.
    fn counts(&self, row: &HostRequirement) -> bool {
        let claude = row.host == Host::Claude;
        match row.feature {
            HostFeature::Install | HostFeature::CustomAgents | HostFeature::SessionHooks => true,
            HostFeature::UsageMeasurement => {
                self.usage_on
                    && !(claude
                        && (self.claude_plugin_blocked
                            || (self.claude_status_line && row.surface == Surface::Terminal)))
            }
            HostFeature::PluginNotices => !self.claude_plugin_blocked,
            // Hive cannot tell a gateway account from the outside; `hive doctor` lists it.
            HostFeature::SpendLimit => false,
        }
    }
}

/// One copy of a host program and the version it reports.
#[derive(Clone, Copy, Debug)]
struct Screen {
    host: Host,
    surface: Surface,
    current: HostVersion,
}

#[derive(Clone, Debug)]
enum Problem {
    TooOld {
        /// The highest minimum among the missing features.
        needed: HostVersion,
        missing: Vec<&'static HostRequirement>,
    },
    /// Newer than any version this Hive was checked with.
    TooNew,
}

#[derive(Clone, Debug)]
struct Gap {
    screen: Screen,
    problem: Problem,
}

impl Gap {
    fn key(&self) -> String {
        let needed = match &self.problem {
            Problem::TooOld { needed, .. } => version_text(*needed),
            Problem::TooNew => "newer-hive".to_owned(),
        };
        format!(
            "{}/{}/{}/{needed}",
            self.screen.host.as_str(),
            self.screen.surface.as_str(),
            version_text(self.screen.current)
        )
    }

    /// Hive can run the update itself: only a terminal copy has an update command.
    fn updatable(&self) -> bool {
        self.screen.surface == Surface::Terminal && matches!(self.problem, Problem::TooOld { .. })
    }

    fn line(&self, korean: bool) -> String {
        let Screen {
            host,
            surface,
            current,
        } = self.screen;
        let current = version_text(current);
        let name = screen_name(host, surface, korean);
        let Problem::TooOld { needed, missing } = &self.problem else {
            let limit = version_text(ceiling(host));
            return if korean {
                format!("Aigent Hive: {name} {current}: 지금 Hive가 확인한 범위({limit} 미만)보다 새 버전입니다. 호스트가 아닌 Hive를 갱신하세요: `hive update`")
            } else {
                format!("Aigent Hive: {name} {current} is newer than this Hive was checked with (below {limit}). Update Hive, not the host: `hive update`")
            };
        };
        let features = missing
            .iter()
            .map(|row| {
                format!(
                    "{}({})",
                    row.feature.label(korean),
                    row.effect(korean).trim_end_matches('.')
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let needed = version_text(*needed);
        match (surface, korean) {
            (Surface::Terminal, true) => format!("Aigent Hive: {name} {current}에서 작동하지 않는 기능: {features}. {needed} 이상이 필요합니다. 갱신 명령: `{}`", update_command(host)),
            (Surface::Terminal, false) => format!("Aigent Hive: {name} {current} is too old for: {features}. Version {needed} or later is needed. Update with `{}`", update_command(host)),
            (_, true) => format!("Aigent Hive: {name} {current}에서 작동하지 않는 기능: {features}. {needed} 이상이 필요합니다. 앱의 업데이트 확인 메뉴로 갱신한 뒤 앱을 다시 시작하세요"),
            (_, false) => format!("Aigent Hive: {name} {current} is too old for: {features}. Version {needed} or later is needed. Update it from the app's own update menu, then restart the app"),
        }
    }
}

fn screen_name(host: Host, surface: Surface, korean: bool) -> String {
    let surface = match (surface, korean) {
        (Surface::Terminal, true) => "터미널",
        (Surface::Terminal, false) => "terminal",
        (Surface::Desktop, true) => "데스크톱 앱",
        (Surface::Desktop, false) => "desktop app",
        (Surface::Ide, _) => "IDE",
    };
    format!("{}({surface})", host.label())
}

/// Every screen of a selected host that is too old for a feature in use, or too new for Hive.
fn gaps(facts: &Facts, screens: &[Screen]) -> Vec<Gap> {
    screens
        .iter()
        .filter(|screen| facts.selected.contains(&screen.host))
        .filter_map(|screen| {
            let problem = if screen.current >= ceiling(screen.host) {
                Problem::TooNew
            } else {
                let missing = HOST_REQUIREMENTS
                    .iter()
                    .filter(|row| (row.host, row.surface) == (screen.host, screen.surface))
                    .filter(|row| row.minimum.is_some_and(|needed| screen.current < needed))
                    .filter(|row| facts.counts(row))
                    .collect::<Vec<_>>();
                let needed = missing.iter().filter_map(|row| row.minimum).max()?;
                Problem::TooOld { needed, missing }
            };
            Some(Gap {
                screen: *screen,
                problem,
            })
        })
        .collect()
}

/// What Hive needs from the host programs; tests replace it.
trait Programs: Sync {
    fn version(&self, host: Host) -> Option<String>;
    /// Run the host's own update command to its end.
    fn update(&self, host: Host) -> Result<(), String>;
}

struct Installed;

impl Programs for Installed {
    fn version(&self, host: Host) -> Option<String> {
        crate::user_install::installed_host_version(selected_host(host), VERSION_TIMEOUT)
    }

    fn update(&self, host: Host) -> Result<(), String> {
        let (program, argument) = host.update_command();
        let program = launcher(program).ok_or_else(|| format!("{program} is not on PATH"))?;
        run_to_end(&program, argument, UPDATE_TIMEOUT)
    }
}

fn version_of(programs: &dyn Programs, host: Host) -> Option<HostVersion> {
    parse_three_part_version(&programs.version(host)?).ok()
}

/// The readable screens: the terminal copy of each host, asked at the same time.
fn terminal_screens(programs: &dyn Programs, hosts: &[Host]) -> Vec<Screen> {
    std::thread::scope(|scope| {
        let asked = hosts
            .iter()
            .map(|host| (*host, scope.spawn(move || version_of(programs, *host))))
            .collect::<Vec<_>>();
        asked
            .into_iter()
            .filter_map(|(host, version)| {
                Some(Screen {
                    host,
                    surface: Surface::Terminal,
                    current: version.join().ok()??,
                })
            })
            .collect()
    })
}

/// Which combinations were told and asked, and until when the user put one off.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Record {
    schema_version: u32,
    #[serde(default)]
    shown: BTreeMap<String, u64>,
    #[serde(default)]
    asked: BTreeMap<String, u64>,
    #[serde(default)]
    later: BTreeMap<String, u64>,
}

impl Record {
    fn may_ask(&self, key: &str, now: u64) -> bool {
        match self.later.get(key) {
            Some(until) => *until <= now,
            None => !self.asked.contains_key(key),
        }
    }
}

/// Change the record; `false` when it could not be stored. A damaged record starts over.
fn change<T>(user_root: &Path, work: impl FnOnce(&mut Record) -> Option<T>) -> Option<T> {
    let root = reading::open_root(user_root)?;
    let path = PathBuf::from(STATE);
    let snapshot = root.snapshot_bounded(&path, MAX_STATE_BYTES).ok()?;
    let mut record = match &snapshot {
        FileSnapshot::File(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        FileSnapshot::Missing => Record::default(),
    };
    let outcome = work(&mut record)?;
    record.schema_version = 1;
    for entries in [&mut record.shown, &mut record.asked, &mut record.later] {
        while entries.len() > MAX_ENTRIES {
            let oldest = entries.iter().min_by_key(|(_, at)| **at)?.0.clone();
            entries.remove(&oldest);
        }
    }
    let mut bytes = serde_json::to_vec(&record).ok()?;
    bytes.push(b'\n');
    root.publish_runtime(&path, &snapshot, &bytes)
        .ok()
        .filter(|stored| *stored)
        .map(|_| outcome)
}

/// What to tell now. Claimed before it is shown: when the record cannot be written nothing is
/// said, so a notice never repeats and work goes on.
#[derive(Debug, Default)]
struct Due {
    lines: Vec<String>,
    offers: Vec<Gap>,
}

/// `ask` is true where the user can answer now. A question not asked here waits for the next
/// session.
fn claim(user_root: &Path, found: Vec<Gap>, ask: &dyn Fn(Host) -> bool, ko: bool) -> Due {
    if found.is_empty() {
        return Due::default();
    }
    let now = now();
    change(user_root, |record| {
        let mut due = Due::default();
        for gap in found {
            let key = gap.key();
            let told = record.shown.contains_key(&key);
            let offer = gap.updatable() && ask(gap.screen.host) && record.may_ask(&key, now);
            if !told || offer {
                due.lines.push(gap.line(ko));
                record.shown.insert(key.clone(), now);
            }
            if offer {
                record.later.remove(&key);
                record.asked.insert(key, now);
                due.offers.push(gap);
            }
        }
        (!due.lines.is_empty()).then_some(due)
    })
    .unwrap_or_default()
}

fn due(user_root: &Path, programs: &dyn Programs, can_answer: bool) -> (Due, bool) {
    let Some(config) = load_config(user_root) else {
        return (Due::default(), false);
    };
    let facts = Facts::read(user_root, &config);
    let ko = korean(&config);
    let found = gaps(&facts, &terminal_screens(programs, &facts.selected));
    let ask = |host: Host| can_answer && !facts.never_ask.contains(&host);
    (claim(user_root, found, &ask, ko), ko)
}

/// The versions one offer names, such as `Codex 0.140.0 → 0.147.0`.
fn offer_name(gap: &Gap, ko: bool) -> String {
    let needed = match &gap.problem {
        Problem::TooOld { needed, .. } => version_text(*needed),
        Problem::TooNew => String::new(),
    };
    let label = gap.screen.host.label();
    let current = version_text(gap.screen.current);
    if ko {
        format!("{label} {current} → {needed} 이상")
    } else {
        format!("{label} {current} → {needed} or later")
    }
}

/// What the user must know before saying yes.
fn before_yes(hosts: impl Iterator<Item = Host>, ko: bool) -> String {
    let mut text = if ko {
        "새 버전은 호스트를 다시 시작한 뒤 적용됩니다.".to_owned()
    } else {
        "The new version applies after you restart the host.".to_owned()
    };
    if hosts.into_iter().any(|host| host == Host::Codex) {
        text.push_str(if ko {
            " `codex update`는 배경 서버를 다시 시작해 진행 중인 Codex 작업을 끊을 수 있습니다."
        } else {
            " `codex update` may restart the background server and interrupt running Codex work."
        });
    }
    text
}

/// The question an agent asks with its host's choice tool.
fn agent_question(offers: &[Gap], ko: bool) -> String {
    let names = offers
        .iter()
        .map(|gap| offer_name(gap, ko))
        .collect::<Vec<_>>()
        .join(", ");
    // One command for each host, each ready to run as it is written (OV170-405).
    let commands = |command: fn(&str) -> String| {
        offers
            .iter()
            .map(|gap| format!("`{}`", command(gap.screen.host.as_str())))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (confirm, later, never) = (
        commands(|host| format!("hive host update --host {host} --confirm --output json")),
        commands(|host| format!("hive host update --host {host} --later --output json")),
        commands(|host| format!("hive host update --host {host} --never-ask --output json")),
    );
    let note = before_yes(offers.iter().map(|gap| gap.screen.host), ko);
    if ko {
        format!("에이전트가 할 일: 호스트의 선택형 질문 도구로 한 번만 \"제가 자동으로 업데이트할까요?\"라고 물으세요. 대상: {names}. 대상이 여러 개면 한 질문에 묶고 호스트마다 고르게 하세요. 질문에 함께 적을 내용: {note} 선택지와 실행할 명령(호스트마다 하나): \"지금 업데이트\"(권장) {confirm}, \"나중에\" {later}, \"이 호스트는 묻지 않기\" {never}. 사용자의 \"지금 업데이트\" 없이 --confirm 실행 금지.")
    } else {
        format!("For the agent: ask once with the host's choice tool, \"Shall I update it for you?\" Covers: {names}. Put several hosts into one question and let the user choose per host. Say with it: {note} Choices and commands (one for each host): \"Update now\" (recommended) {confirm}, \"Later\" {later}, \"Do not ask for this host\" {never}. Never run --confirm without the user's \"Update now\".")
    }
}

/// The notice for a new session, with the question for the agent where Hive may offer it.
pub(crate) fn session_start(user_root: &Path) -> Option<String> {
    session_start_with(user_root, &Installed)
}

fn session_start_with(user_root: &Path, programs: &dyn Programs) -> Option<String> {
    let (due, ko) = due(user_root, programs, true);
    let mut lines = due.lines;
    if !due.offers.is_empty() {
        lines.push(agent_question(&due.offers, ko));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The notice lines for the end of `hive update`; the question waits for a person or a session.
pub(crate) fn update_lines(user_root: &Path) -> Vec<String> {
    let mut lines = due(user_root, &Installed, false).0.lines;
    lines.extend(crate::codex_hook_trust::claim(user_root));
    lines
}

/// Record a notice under `key`; `false` when it was told before or cannot be recorded.
pub(crate) fn claim_once(user_root: &Path, key: &str) -> bool {
    change(user_root, |record| {
        record
            .shown
            .insert(key.to_owned(), now())
            .is_none()
            .then_some(())
    })
    .is_some()
}

/// After a finished setup nobody can answer: the notice only.
pub(crate) fn after_setup(user_root: &Path, result: &mut ActionResult) {
    if result.exit_code != 0 {
        return;
    }
    let lines = update_lines(user_root);
    if !lines.is_empty() {
        add(result, &lines);
    }
}

fn add(result: &mut ActionResult, lines: &[String]) {
    for line in lines {
        let _ = write!(result.message, "\n{line}");
    }
    result.data.get_or_insert_with(|| json!({}))["host_version_notice"] = json!(lines);
}

/// At the end of `hive setup` or `hive update` in a terminal: the notice and the question. What
/// the chosen updates did joins the result; a failed one never fails the finished command.
pub(crate) fn ask_in_terminal(
    user_root: &Path,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    result: &mut ActionResult,
) {
    if result.exit_code != 0 {
        return;
    }
    // The hook notice (OV170-402) has no question. An update claimed it before this point, and
    // the answers below replace the version lines, so it is carried over.
    let told = result
        .data
        .as_ref()
        .and_then(|data| data["host_version_notice"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|line| crate::codex_hook_trust::is_notice(line))
        .map(str::to_owned);
    ask_with(user_root, &Installed, reader, writer, result);
    let fresh = told.is_none();
    if let Some(line) = told.or_else(|| crate::codex_hook_trust::claim(user_root)) {
        carry(result, &line, fresh);
    }
}

/// Add one line to the notices of a result; a new one also joins the message.
fn carry(result: &mut ActionResult, line: &str, fresh: bool) {
    if fresh {
        let _ = write!(result.message, "\n{line}");
    }
    let notice = &mut result.data.get_or_insert_with(|| json!({}))["host_version_notice"];
    if !notice.is_array() {
        *notice = json!([]);
    }
    if let Some(lines) = notice.as_array_mut() {
        if !lines.iter().any(|known| known == line) {
            lines.push(json!(line));
        }
    }
}

fn ask_with(
    user_root: &Path,
    programs: &dyn Programs,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    result: &mut ActionResult,
) {
    let (due, ko) = due(user_root, programs, true);
    if due.lines.is_empty() {
        return;
    }
    if due.offers.is_empty() {
        add(result, &due.lines);
        return;
    }
    let mut outcome = due.lines.clone();
    if let Some(answer) = question(&due, ko, reader, writer) {
        // The question already showed the notice.
        outcome.clear();
        for (gap, choice) in due.offers.iter().zip(answer) {
            let host = gap.screen.host;
            let done = match choice {
                Choice::Now => {
                    let command = update_command(host);
                    let _ = writeln!(
                        writer,
                        "{}",
                        if ko {
                            format!("`{command}` 실행 중입니다. 몇 분 걸릴 수 있습니다.")
                        } else {
                            format!("Running `{command}`. This can take a few minutes.")
                        }
                    );
                    run_update(user_root, host, programs, ko)
                }
                Choice::Later => put_off(user_root, host, programs, ko),
                Choice::Never => never_ask(user_root, host, ko),
            };
            outcome.push(done.message);
        }
    }
    add(result, &outcome);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Choice {
    Now,
    Later,
    Never,
}

/// One answer per offer; `None` when the input ended. Only an explicit `1` updates.
fn question(
    due: &Due,
    ko: bool,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
) -> Option<Vec<Choice>> {
    let hosts = due
        .offers
        .iter()
        .map(|gap| gap.screen.host)
        .collect::<Vec<_>>();
    let mut text = format!("\n{}\n", due.lines.join("\n"));
    text.push_str(if ko {
        "\n제가 자동으로 업데이트할까요?\n"
    } else {
        "\nShall I update it for you?\n"
    });
    for gap in &due.offers {
        let _ = writeln!(text, "  - {}", offer_name(gap, ko));
    }
    let _ = writeln!(text, "  {}", before_yes(hosts.iter().copied(), ko));
    text.push_str(if ko {
        "    1. 지금 업데이트 (권장)\n    2. 나중에 (7일 뒤 다시 질문)\n    3. 이 호스트는 묻지 않기\n"
    } else {
        "    1. Update now (recommended)\n    2. Later (ask again in 7 days)\n    3. Do not ask for this host\n"
    });
    if hosts.len() > 1 {
        text.push_str(if ko {
            "  번호만 쓰면 모두에 적용합니다. 호스트마다 고르려면 `codex=1 claude=2`처럼 입력하세요. 적지 않은 호스트는 나중에로 둡니다.\n"
        } else {
            "  A number alone covers all of them. To choose per host, enter `codex=1 claude=2`; a host you leave out counts as later.\n"
        });
    }
    let mut prompt = text.as_str();
    loop {
        write!(writer, "{prompt}> ").ok()?;
        writer.flush().ok()?;
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if let Some(choices) = parse_choices(&line, &hosts) {
            return Some(choices);
        }
        prompt = if ko {
            "1, 2, 3 가운데 하나를 입력하세요.\n"
        } else {
            "Enter 1, 2 or 3.\n"
        };
    }
}

fn parse_choices(line: &str, hosts: &[Host]) -> Option<Vec<Choice>> {
    let choice = |text: &str| match text {
        "1" => Some(Choice::Now),
        "2" => Some(Choice::Later),
        "3" => Some(Choice::Never),
        _ => None,
    };
    let line = line.trim();
    // Enter alone is no yes.
    if line.is_empty() {
        return Some(vec![Choice::Later; hosts.len()]);
    }
    if let Some(all) = choice(line) {
        return Some(vec![all; hosts.len()]);
    }
    let mut choices = vec![Choice::Later; hosts.len()];
    for part in line
        .split([' ', ','])
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (host, picked) = part.split_once('=')?;
        let index = hosts.iter().position(|item| item.as_str() == host)?;
        choices[index] = choice(picked)?;
    }
    Some(choices)
}

/// The text a refused connection adds to its cause: which side to update, and how.
pub(crate) fn unsupported_hint(host: SelectedHost, version: HostVersion) -> String {
    let host = core_host(host);
    let needed = minimum(host, Surface::Terminal, HostFeature::Install);
    if version < needed {
        format!(
            "version {} or later is needed; update it with `{}`, then run the Hive command again",
            version_text(needed),
            update_command(host)
        )
    } else {
        "this version is newer than this Hive was checked with; update Hive with `hive update`"
            .to_owned()
    }
}

/// Everything `hive doctor` shows: each selected host, its version and each feature's minimum.
pub(crate) fn doctor_report(user_root: &Path) -> Value {
    report_with(user_root, &Installed)
}

fn report_with(user_root: &Path, programs: &dyn Programs) -> Value {
    let Some(config) = load_config(user_root) else {
        return json!({"configured": false, "hosts": [], "lines": [], "notices": []});
    };
    let facts = Facts::read(user_root, &config);
    let ko = korean(&config);
    let screens = terminal_screens(programs, &facts.selected);
    let found = gaps(&facts, &screens);
    let mut lines = Vec::new();
    let mut hosts = Vec::new();
    for host in Host::ALL
        .into_iter()
        .filter(|host| facts.selected.contains(host))
    {
        for surface in [Surface::Terminal, Surface::Desktop, Surface::Ide] {
            let rows = HOST_REQUIREMENTS
                .iter()
                .filter(|row| (row.host, row.surface) == (host, surface))
                .collect::<Vec<_>>();
            if rows.is_empty() {
                continue;
            }
            let current = screens
                .iter()
                .find(|screen| (screen.host, screen.surface) == (host, surface))
                .map(|screen| screen.current);
            lines.push(doctor_line(host, surface, current, &rows, ko));
            hosts.push(json!({
                "host": host.as_str(),
                "surface": surface.as_str(),
                "current_version": current.map(version_text),
                "update_command": (surface == Surface::Terminal).then(|| update_command(host)),
                "automatic_update": if surface == Surface::Terminal {
                    json!({"state": "supported"})
                } else {
                    json!({"state": "unsupported",
                        "reason": "the app updates its own copy; no terminal command does"})
                },
                "never_ask": facts.never_ask.contains(&host),
                "requirements": rows.iter().map(|row| json!({
                    "feature": row.feature.as_str(),
                    "minimum_version": row.minimum.map(version_text),
                    "state": state(row, current),
                    "in_use": facts.counts(row),
                    "evidence": row.evidence,
                })).collect::<Vec<_>>(),
            }));
        }
    }
    json!({
        "configured": true,
        "hosts": hosts,
        "lines": lines,
        "notices": found.iter().map(|gap| gap.line(ko)).collect::<Vec<_>>(),
    })
}

fn state(row: &HostRequirement, current: Option<HostVersion>) -> &'static str {
    match (row.minimum, current) {
        (None, _) => "unverified",
        (Some(_), None) => "unknown-version",
        (Some(needed), Some(current)) if current < needed => "too-old",
        _ => "met",
    }
}

fn doctor_line(
    host: Host,
    surface: Surface,
    current: Option<HostVersion>,
    rows: &[&HostRequirement],
    ko: bool,
) -> String {
    let current_text = match (current, ko) {
        (Some(version), _) => version_text(version),
        (None, true) => "버전 확인 못함".to_owned(),
        (None, false) => "version unknown".to_owned(),
    };
    let features = rows
        .iter()
        .map(|row| {
            let label = row.feature.label(ko);
            let needed = row.minimum.map_or_default(version_text);
            match (state(row, current), ko) {
                ("unverified", true) => format!("{label} 최소 버전 미확인"),
                ("unverified", false) => format!("{label}: minimum not verified"),
                ("too-old", true) => format!("{label} {needed} 이상(부족)"),
                ("too-old", false) => format!("{label} {needed}+ (too old)"),
                (_, true) => format!("{label} {needed} 이상"),
                (_, false) => format!("{label} {needed}+"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{} {current_text}: {features}",
        screen_name(host, surface, ko)
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Preview,
    Confirm,
    Later,
    NeverAsk,
}

struct Arguments {
    host: Host,
    mode: Mode,
    user_root: PathBuf,
}

fn parse_host(text: &str) -> Option<Host> {
    Host::ALL.into_iter().find(|host| host.as_str() == text)
}

/// Whether the parser of `hive host` accepts the arguments. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    parse(arguments).map(drop)
}

fn parse(arguments: &[String]) -> Result<Arguments, String> {
    if arguments.first().map(String::as_str) != Some("update") {
        return Err(format!("only the update action exists: {USAGE}"));
    }
    let (mut host, mut mode, mut user_root) = (None, None, None);
    let mut rest = arguments[1..].iter();
    while let Some(option) = rest.next() {
        let picked = match option.as_str() {
            "--confirm" => Some(Mode::Confirm),
            "--later" => Some(Mode::Later),
            "--never-ask" => Some(Mode::NeverAsk),
            _ => None,
        };
        if let Some(picked) = picked {
            if mode.replace(picked).is_some() {
                return Err("choose only one of --confirm, --later and --never-ask".to_owned());
            }
            continue;
        }
        let value = rest
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("missing value for {option}"))?;
        match option.as_str() {
            "--host" if host.is_none() => {
                host = Some(
                    parse_host(value)
                        .ok_or_else(|| "--host must be codex, claude or antigravity".to_owned())?,
                );
            }
            "--user-root" if user_root.is_none() => user_root = Some(PathBuf::from(value)),
            "--output" if value == "json" => {}
            _ => return Err(format!("unsupported option: {option}; {USAGE}")),
        }
    }
    let user_root = match user_root {
        Some(root) => root,
        None => crate::user_install::resolve_user_root_path()?,
    };
    if !user_root.is_absolute() {
        return Err("--user-root must be absolute".to_owned());
    }
    Ok(Arguments {
        host: host.ok_or_else(|| format!("--host is required: {USAGE}"))?,
        mode: mode.unwrap_or(Mode::Preview),
        user_root,
    })
}

pub(crate) fn run(arguments: &[String]) -> ExitCode {
    let result = match parse(arguments) {
        Ok(arguments) => execute(&arguments, &Installed),
        Err(message) => finished("error", 2, "hive.input", message, json!({})),
    };
    emit_action_result(&result)
}

fn finished(
    status: &'static str,
    exit_code: u8,
    code: &'static str,
    message: String,
    data: Value,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "UpdateHostProgram",
        status,
        exit_code,
        code,
        message,
        changed_paths: Vec::new(),
        evidence: Vec::new(),
        next_action: None,
        data: Some(data),
    }
}

fn execute(arguments: &Arguments, programs: &dyn Programs) -> ActionResult {
    let host = arguments.host;
    let Some(config) = load_config(&arguments.user_root) else {
        return finished(
            "error",
            2,
            "hive.host-update-not-configured",
            "global Hive setup is required first; run `hive setup --scope user`".to_owned(),
            json!({"host": host.as_str()}),
        );
    };
    let ko = korean(&config);
    if !config.selected_hosts.contains(&selected_host(host)) {
        return finished(
            "error",
            2,
            "hive.host-update-not-selected",
            pick(
                ko,
                format!(
                    "{}는 Hive 설정에서 고른 호스트가 아니어서 갱신하지 않았습니다.",
                    host.label()
                ),
                format!(
                    "{} is not a host you selected for Hive, so nothing was updated.",
                    host.label()
                ),
            ),
            json!({"host": host.as_str()}),
        );
    }
    let root = &arguments.user_root;
    match arguments.mode {
        Mode::Preview => preview(root, host, programs, ko),
        Mode::Confirm => run_update(root, host, programs, ko),
        Mode::Later => put_off(root, host, programs, ko),
        Mode::NeverAsk => never_ask(root, host, ko),
    }
}

fn pick(ko: bool, korean: String, english: String) -> String {
    if ko {
        korean
    } else {
        english
    }
}

/// The gap of the terminal copy now, and its version.
fn terminal_gap(
    user_root: &Path,
    host: Host,
    programs: &dyn Programs,
) -> (Option<HostVersion>, Option<Gap>) {
    let current = version_of(programs, host);
    let gap = current.and_then(|current| {
        let config = load_config(user_root)?;
        let screen = Screen {
            host,
            surface: Surface::Terminal,
            current,
        };
        gaps(&Facts::read(user_root, &config), &[screen]).pop()
    });
    (current, gap)
}

fn facts_of(host: Host, before: Option<HostVersion>, gap: Option<&Gap>) -> Value {
    let needed = gap.and_then(|gap| match &gap.problem {
        Problem::TooOld { needed, .. } => Some(version_text(*needed)),
        Problem::TooNew => None,
    });
    json!({
        "host": host.as_str(),
        "command": update_command(host),
        "version_before": before.map(version_text),
        "version_needed": needed,
        "command_ran": false,
    })
}

/// The result when there is nothing the host's update command would solve.
fn nothing_to_update(
    host: Host,
    before: Option<HostVersion>,
    gap: Option<&Gap>,
    ko: bool,
) -> Option<ActionResult> {
    let data = facts_of(host, before, gap);
    let Some(current) = before else {
        return Some(finished(
            "unsupported",
            4,
            "hive.host-update-version-unknown",
            pick(
                ko,
                format!(
                    "{}의 버전을 읽지 못해 갱신이 필요한지 알 수 없습니다. 아무것도 실행하지 않았습니다. 직접 갱신하려면 `{}`",
                    host.label(),
                    update_command(host)
                ),
                format!(
                    "The version of {} could not be read, so nothing was run. To update it yourself: `{}`",
                    host.label(),
                    update_command(host)
                ),
            ),
            data,
        ));
    };
    match gap {
        Some(gap) if gap.updatable() => None,
        Some(gap) => Some(finished(
            "success",
            0,
            "hive.host-update-not-needed",
            gap.line(ko),
            data,
        )),
        None => Some(finished(
            "success",
            0,
            "hive.host-update-not-needed",
            pick(
                ko,
                format!(
                    "{} {}: Hive가 쓰는 기능에 충분해 갱신하지 않았습니다.",
                    host.label(),
                    version_text(current)
                ),
                format!(
                    "{} {} is new enough for every Hive feature you use; nothing was run.",
                    host.label(),
                    version_text(current)
                ),
            ),
            data,
        )),
    }
}

fn preview(user_root: &Path, host: Host, programs: &dyn Programs, ko: bool) -> ActionResult {
    let (before, gap) = terminal_gap(user_root, host, programs);
    if let Some(result) = nothing_to_update(host, before, gap.as_ref(), ko) {
        return result;
    }
    let gap = gap.expect("an updatable gap");
    let data = facts_of(host, before, Some(&gap));
    let message = format!("{}\n{}", gap.line(ko), before_yes([host].into_iter(), ko));
    let mut result = finished("success", 0, "hive.host-update-preview", message, data);
    result.next_action = Some(format!(
        "hive host update --host {} --confirm",
        host.as_str()
    ));
    result
}

/// Run the update the user just agreed to. The yes covers this one run and is stored nowhere.
fn run_update(user_root: &Path, host: Host, programs: &dyn Programs, ko: bool) -> ActionResult {
    let (before, gap) = terminal_gap(user_root, host, programs);
    if let Some(result) = nothing_to_update(host, before, gap.as_ref(), ko) {
        return result;
    }
    let gap = gap.expect("an updatable gap");
    let mut data = facts_of(host, before, Some(&gap));
    let needed = data["version_needed"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let before = version_text(gap.screen.current);
    let label = host.label();
    let command = update_command(host);
    let ran = programs.update(host);
    data["command_ran"] = json!(true);
    let after = version_of(programs, host);
    data["version_after"] = json!(after.map(version_text));
    let after_text = after.map_or_else(
        || pick(ko, "확인 못함".to_owned(), "unknown".to_owned()),
        version_text,
    );
    if let Err(reason) = ran {
        data["error"] = json!(reason);
        return finished(
            "error",
            1,
            "hive.host-update-failed",
            pick(
                ko,
                format!("{label} 갱신에 실패했습니다. 지금 버전: {after_text}. 원래 오류: {reason}\n직접 실행할 명령: `{command}`. Hive와 하던 작업은 계속 쓸 수 있습니다."),
                format!("Updating {label} failed. Version now: {after_text}. Original error: {reason}\nTo run it yourself: `{command}`. Hive and your work go on."),
            ),
            data,
        );
    }
    let Some(after) = after else {
        return finished(
            "verification-failed",
            5,
            "hive.host-update-unverified",
            pick(
                ko,
                format!("`{command}`는 끝났지만 {label}의 새 버전을 읽지 못했습니다. `hive doctor`로 다시 확인하세요."),
                format!("`{command}` finished, but the new {label} version could not be read. Check again with `hive doctor`."),
            ),
            data,
        );
    };
    let screen = Screen {
        current: after,
        ..gap.screen
    };
    let still = load_config(user_root)
        .and_then(|config| gaps(&Facts::read(user_root, &config), &[screen]).pop());
    if let Some(still) = still {
        return finished(
            "verification-failed",
            5,
            "hive.host-update-still-old",
            pick(
                ko,
                format!("`{command}`는 끝났지만 {label}는 아직 부족합니다({before} → {after_text}, {needed} 이상 필요). {}", still.line(ko)),
                format!("`{command}` finished, but {label} still falls short ({before} → {after_text}, {needed} or later needed). {}", still.line(ko)),
            ),
            data,
        );
    }
    finished(
        "success",
        0,
        "hive.host-updated",
        pick(
            ko,
            format!("{label}를 갱신했습니다({before} → {after_text}, 필요한 {needed} 충족). 열려 있는 {label}를 다시 시작하면 적용됩니다."),
            format!("Updated {label} ({before} → {after_text}; {needed} was needed). Restart any open {label} to use it."),
        ),
        data,
    )
}

fn put_off(user_root: &Path, host: Host, programs: &dyn Programs, ko: bool) -> ActionResult {
    let (before, gap) = terminal_gap(user_root, host, programs);
    if let Some(result) = nothing_to_update(host, before, gap.as_ref(), ko) {
        return result;
    }
    let gap = gap.expect("an updatable gap");
    let until = now() + LATER_SECONDS;
    let stored = change(user_root, |record| {
        record.later.insert(gap.key(), until);
        Some(())
    });
    if stored.is_none() {
        return not_stored(host, ko);
    }
    let mut data = facts_of(host, before, Some(&gap));
    data["ask_again_at_unix"] = json!(until);
    let label = host.label();
    let mut result = finished(
        "success",
        0,
        "hive.host-update-later",
        pick(
            ko,
            format!("{label} 갱신을 미뤘습니다. 같은 버전이면 7일 동안 묻지 않습니다."),
            format!("The {label} update waits. Hive does not ask for 7 days while the version stays the same."),
        ),
        data,
    );
    result.changed_paths.push(STATE.to_owned());
    result
}

fn not_stored(host: Host, ko: bool) -> ActionResult {
    finished(
        "error",
        1,
        "hive.host-update-answer-not-stored",
        pick(
            ko,
            "답을 저장하지 못했습니다. 다른 작업에는 영향이 없습니다.".to_owned(),
            "The answer could not be stored. Other work is not affected.".to_owned(),
        ),
        json!({"host": host.as_str()}),
    )
}

fn never_ask(user_root: &Path, host: Host, ko: bool) -> ActionResult {
    match crate::user_setup::set_host_update_question(user_root, &[selected_host(host)], false) {
        Ok(changed) => {
            let mut result = finished(
                "success",
                0,
                "hive.host-update-never-ask",
                pick(
                    ko,
                    format!(
                        "앞으로 {} 갱신을 묻지 않습니다. 다시 묻게 하려면 `hive setup --scope user --host-update-ask {}`",
                        host.label(),
                        host.as_str()
                    ),
                    format!(
                        "Hive no longer asks about updating {}. To be asked again: `hive setup --scope user --host-update-ask {}`",
                        host.label(),
                        host.as_str()
                    ),
                ),
                json!({"host": host.as_str(), "command_ran": false}),
            );
            result.changed_paths = changed;
            result
        }
        Err(error) => {
            let mut result = not_stored(host, ko);
            result.data.get_or_insert_with(|| json!({}))["error"] = json!(error);
            result
        }
    }
}

/// `hive setup --scope user --host-update-ask <host|all>`: undo "do not ask for this host".
pub(crate) fn handles_setup(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|argument| argument == "--host-update-ask")
}

pub(crate) fn run_setup(arguments: &[String]) -> ExitCode {
    let result = ask_again(arguments)
        .unwrap_or_else(|message| finished("error", 2, "hive.input", message, json!({})));
    emit_action_result(&result)
}

fn ask_again(arguments: &[String]) -> Result<ActionResult, String> {
    let (mut scope, mut hosts, mut root) = (None, None, None);
    let mut rest = arguments.iter();
    while let Some(option) = rest.next() {
        let value = rest
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("missing value for {option}"))?;
        match option.as_str() {
            "--scope" => scope = Some(value.as_str()),
            "--user-root" => root = Some(PathBuf::from(value)),
            "--host-update-ask" if value == "all" => hosts = Some(Host::ALL.to_vec()),
            "--host-update-ask" => {
                hosts = Some(vec![parse_host(value).ok_or_else(|| {
                    "--host-update-ask must be codex, claude, antigravity or all".to_owned()
                })?]);
            }
            "--output" if value == "json" => {}
            _ => return Err(format!("unsupported option: {option}")),
        }
    }
    if scope != Some("user") {
        return Err("--host-update-ask needs --scope user".to_owned());
    }
    let root = match root {
        Some(root) => root,
        None => crate::user_install::resolve_user_root_path()?,
    };
    if !root.is_absolute() {
        return Err("--user-root must be absolute".to_owned());
    }
    let hosts = hosts.ok_or("--host-update-ask needs a host")?;
    let names = hosts.iter().map(|host| host.as_str()).collect::<Vec<_>>();
    let selected = hosts.iter().copied().map(selected_host).collect::<Vec<_>>();
    let changed = crate::user_setup::set_host_update_question(&root, &selected, true)?;
    let ko = load_config(&root).is_some_and(|config| korean(&config));
    let mut result = finished(
        "success",
        0,
        "hive.host-update-ask-again",
        pick(
            ko,
            "호스트 버전이 부족하면 갱신할지 다시 묻습니다.".to_owned(),
            "Hive asks again about updating a host that is too old.".to_owned(),
        ),
        json!({"hosts": names, "command_ran": false}),
    );
    result.changed_paths = changed;
    Ok(result)
}

/// The program a person's shell would start for `program`. `usage::qualify_program` looks behind
/// npm's launcher for the native file, but `codex update` learns from that launcher how it was
/// installed, so an update must go through it.
pub(crate) fn launcher(program: &str) -> Option<PathBuf> {
    #[cfg(test)]
    if ["codex", "claude", "agy"].contains(&program) {
        return None;
    }
    launcher_in(program, &std::env::var_os("PATH")?)
}

fn launcher_in(program: &str, search_path: &std::ffi::OsStr) -> Option<PathBuf> {
    let names = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .map(|extension| format!("{program}.{extension}"))
            .to_vec()
    } else {
        vec![program.to_owned()]
    };
    std::env::split_paths(search_path)
        // A relative entry would run a file of whatever folder this command starts in.
        .filter(|directory| directory.is_absolute())
        .flat_map(|directory| {
            names
                .iter()
                .map(move |name| directory.join(name))
                .collect::<Vec<_>>()
        })
        .find(|candidate| runnable(candidate))
}

fn runnable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    metadata.is_file()
}

/// Run one fixed command without input, outside any project folder. Output goes to a file: a
/// background server the command starts may keep a pipe open long after the command ended.
fn run_to_end(program: &Path, argument: &str, timeout: Duration) -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
    let log = folder.path().join("output.txt");
    let output = std::fs::File::create(&log).map_err(|error| error.to_string())?;
    let errors = output.try_clone().map_err(|error| error.to_string())?;
    let mut command = Command::new(program);
    command
        .arg(argument)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors);
    // An agent inside an npm Codex passes these on; Codex would take another copy's for its own.
    for name in [
        "CODEX_MANAGED_BY_NPM",
        "CODEX_MANAGED_BY_PNPM",
        "CODEX_MANAGED_BY_BUN",
        "CODEX_MANAGED_BY_VITE_PLUS",
        "CODEX_MANAGED_PACKAGE_ROOT",
    ] {
        command.env_remove(name);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "stopped after {} minutes without finishing. {}",
                    timeout.as_secs() / 60,
                    tail(&log)
                ));
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    if status.success() {
        return Ok(());
    }
    Err(format!("{status}. {}", tail(&log)).trim_end().to_owned())
}

/// The end of what the command printed, where its error is.
fn tail(log: &Path) -> String {
    let text = std::fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let text = text.trim();
    let skip = text.chars().count().saturating_sub(DETAIL_CHARS);
    text.chars().skip(skip).collect()
}

#[cfg(test)]
#[path = "host_update_tests.rs"]
mod tests;
