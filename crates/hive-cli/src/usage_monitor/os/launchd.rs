//! macOS: one launchd user agent per Hive user root.
//!
//! The property list in `~/Library/LaunchAgents` makes launchd start the monitor at each
//! graphical login (`RunAtLoad`), keep one instance per label and start it again after a
//! failed exit (`KeepAlive` with `SuccessfulExit` false, at most once a minute).
use super::{create_new, failure, read_entry, Host, Spec};
use crate::run::AdapterError;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

const LAUNCHCTL: &str = "/bin/launchctl";
pub(in crate::usage_monitor) const NO_SESSION: &str =
    "this user has no graphical login session (launchd gui domain)";
pub(in crate::usage_monitor) const NO_LAUNCHCTL: &str = "launchctl could not be run";
const PATH_OPEN: &str =
    "\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>PATH</key>\n\t\t<string>";
const PATH_CLOSE: &str = "</string>\n\t</dict>\n";

pub(in crate::usage_monitor) fn label(key: &str) -> String {
    format!("com.aigent-hive.usage-monitor.{key}")
}

pub(in crate::usage_monitor) fn path(host: &Host<'_>, key: &str) -> PathBuf {
    host.home
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", label(key)))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The exact bytes of the property list Hive writes.
pub(in crate::usage_monitor) fn render(spec: &Spec, search_path: Option<&str>) -> String {
    render_raw(spec, search_path.map(escape).as_deref())
}

fn render_raw(spec: &Spec, escaped_path: Option<&str>) -> String {
    use std::fmt::Write as _;
    let mut text = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<!-- Aigent Hive version-bound usage monitor -->\n\
<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n",
    );
    let _ = writeln!(text, "\t<string>{}</string>", escape(&label(&spec.key)));
    text.push_str("\t<key>ProgramArguments</key>\n\t<array>\n");
    for argument in &spec.argv {
        let _ = writeln!(text, "\t\t<string>{}</string>", escape(argument));
    }
    text.push_str(
        "\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n\t<key>KeepAlive</key>\n\t<dict>\n\
\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n\t<key>ThrottleInterval</key>\n\
\t<integer>60</integer>\n\t<key>ProcessType</key>\n\t<string>Background</string>\n",
    );
    if let Some(search_path) = escaped_path {
        text.push_str(PATH_OPEN);
        text.push_str(search_path);
        text.push_str(PATH_CLOSE);
    }
    text.push_str("</dict>\n</plist>\n");
    text
}

/// Whether `text` is the file Hive writes for `spec`. Only the saved `PATH` value may differ.
pub(in crate::usage_monitor) fn owned(text: &str, spec: &Spec) -> bool {
    let saved = text.split_once(PATH_OPEN).and_then(|(_, rest)| {
        rest.split_once(PATH_CLOSE)
            .map(|(value, _)| value)
            .filter(|value| !value.contains('<'))
    });
    render_raw(spec, saved) == text
}

fn domain(host: &Host<'_>) -> String {
    format!("gui/{}", host.uid)
}

fn service(host: &Host<'_>, spec: &Spec) -> String {
    format!("{}/{}", domain(host), label(&spec.key))
}

/// Why this user has no launchd session that can hold an agent, or `None`.
pub(super) fn unavailable(host: &Host<'_>) -> Option<&'static str> {
    if host.home.as_os_str().is_empty() || host.uid.is_empty() {
        return Some(super::UNKNOWN_USER);
    }
    let probe = (host.run)(&[LAUNCHCTL, "print", &domain(host)]);
    if probe.code.is_none() {
        Some(NO_LAUNCHCTL)
    } else if probe.success() {
        None
    } else {
        Some(NO_SESSION)
    }
}

/// `launchctl print-disabled` names a label a person turned off as `disabled` or `true`.
fn disabled(host: &Host<'_>, spec: &Spec) -> Result<bool, AdapterError> {
    let listed = host.run(&[LAUNCHCTL, "print-disabled", &domain(host)])?;
    let name = format!("\"{}\"", label(&spec.key));
    Ok(listed.stdout.lines().any(|line| {
        line.trim()
            .strip_prefix(&name)
            .and_then(|rest| rest.trim().strip_prefix("=>"))
            .is_some_and(|state| matches!(state.trim(), "disabled" | "true"))
    }))
}

/// `Some(running)` when launchd holds the agent.
fn loaded(host: &Host<'_>, spec: &Spec) -> Result<Option<bool>, AdapterError> {
    let shown = host.run(&[LAUNCHCTL, "print", &service(host, spec)])?;
    Ok(shown.success().then(|| {
        shown
            .stdout
            .lines()
            .any(|line| line.trim() == "state = running")
    }))
}

pub(super) fn register(host: &Host<'_>, spec: &Spec, reuse: bool) -> Result<Value, AdapterError> {
    if let Some(reason) = unavailable(host) {
        return Err(failure(reason));
    }
    let file = path(host, &spec.key);
    if let Some(entry) = read_entry(host, &file)? {
        if reuse && entry.is_ok_and(|text| owned(&text, spec)) && !disabled(host, spec)? {
            return Ok(json!({"registered":true,"reused":true}));
        }
        return Err(failure(
            "autostart entry already exists; disable the owned monitor before replacing it",
        ));
    }
    // A person turned this exact label off earlier; this consented registration turns it on.
    if disabled(host, spec)?
        && !host
            .run(&[LAUNCHCTL, "enable", &service(host, spec)])?
            .success()
    {
        return Err(failure("cannot enable the monitor agent in launchd"));
    }
    create_new(&file, &render(spec, host.search_path.as_deref()))?;
    Ok(json!({"registered":true}))
}

pub(super) fn start(host: &Host<'_>, spec: &Spec) -> Result<Value, AdapterError> {
    let file = path(host, &spec.key);
    let owned_entry = read_entry(host, &file)?
        .and_then(Result::ok)
        .is_some_and(|text| owned(&text, spec));
    if !owned_entry || disabled(host, spec)? {
        return Err(failure(
            "owned autostart entry is absent, disabled, or changed; no start",
        ));
    }
    let file_text = file.to_string_lossy().into_owned();
    // launchd may still be removing an earlier agent with this label; give it a moment.
    for attempt in 0..4 {
        match loaded(host, spec)? {
            Some(true) => return Ok(json!({"started":true,"reused":attempt == 0})),
            Some(false) => {
                if host
                    .run(&[LAUNCHCTL, "kickstart", &service(host, spec)])?
                    .success()
                {
                    return Ok(json!({"started":true,"reused":false}));
                }
            }
            None => {
                // `RunAtLoad` starts the agent as soon as launchd holds it.
                if host
                    .run(&[LAUNCHCTL, "bootstrap", &domain(host), &file_text])?
                    .success()
                {
                    return Ok(json!({"started":true,"reused":false}));
                }
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
    Err(failure("launchd did not start the monitor agent"))
}

pub(super) fn inspect(host: &Host<'_>, spec: &Spec) -> Result<Value, AdapterError> {
    let Some(entry) = read_entry(host, &path(host, &spec.key))? else {
        return Ok(json!({"present":false}));
    };
    let state = match loaded(host, spec)? {
        Some(true) => "Running",
        Some(false) => "Ready",
        None => "NotLoaded",
    };
    Ok(
        json!({"present":true,"owned":entry.is_ok_and(|text| owned(&text, spec)),
        "enabled":!disabled(host, spec)?,"state":state}),
    )
}

pub(super) fn unregister(host: &Host<'_>, spec: &Spec) -> Result<Value, AdapterError> {
    let file = path(host, &spec.key);
    let Some(entry) = read_entry(host, &file)? else {
        return Ok(json!({"removed":true}));
    };
    if !entry.is_ok_and(|text| owned(&text, spec)) {
        return Err(failure("owned autostart entry differs; no removal"));
    }
    if loaded(host, spec)?.is_some() {
        // The answer of `bootout` is not relied on: launchd may finish it a moment later.
        let _ = host.run(&[LAUNCHCTL, "bootout", &service(host, spec)])?;
        let mut waits = 0;
        while loaded(host, spec)?.is_some() {
            waits += 1;
            if waits > 40 {
                return Err(failure("launchd still holds the monitor agent; no removal"));
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
    std::fs::remove_file(&file).map_err(|_| failure("cannot remove the autostart entry"))?;
    Ok(json!({"removed":true}))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{host, ran, request, KEY};
    use super::super::{dispatch, Kind, Ran};
    use super::*;
    use std::cell::RefCell;

    const EXECUTABLE: &str = "/Users/u ser/.hive/runtime/usage-monitor/bin/hive-0.17.0-a&b.exe";

    /// A stand-in launchd: which labels it holds, runs and has turned off.
    #[derive(Default)]
    struct Launchd {
        loaded: RefCell<bool>,
        running: RefCell<bool>,
        disabled: RefCell<bool>,
        session: RefCell<bool>,
        slow_bootout: RefCell<u32>,
        calls: RefCell<Vec<String>>,
    }

    impl Launchd {
        fn with_session() -> Self {
            let launchd = Self::default();
            *launchd.session.borrow_mut() = true;
            launchd
        }

        fn run(&self, arguments: &[&str]) -> Ran {
            assert_eq!(arguments[0], LAUNCHCTL);
            let service = format!("/{}", label(KEY));
            match arguments[1] {
                "print" if arguments[2].ends_with(&service) => {
                    if *self.slow_bootout.borrow() > 0 {
                        *self.slow_bootout.borrow_mut() -= 1;
                        return ran(0, "\tstate = not running\n");
                    }
                    if !*self.loaded.borrow() {
                        return ran(113, "");
                    }
                    let state = if *self.running.borrow() {
                        "running"
                    } else {
                        "not running"
                    };
                    ran(
                        0,
                        &format!("{} = {{\n\tstate = {state}\n}}\n", arguments[2]),
                    )
                }
                "print" => ran(if *self.session.borrow() { 0 } else { 125 }, ""),
                "print-disabled" => {
                    let state = if *self.disabled.borrow() {
                        "disabled"
                    } else {
                        "enabled"
                    };
                    ran(
                        0,
                        &format!("disabled services = {{\n\t\"com.other\" => disabled\n\t\"{}\" => {state}\n}}\n", label(KEY)),
                    )
                }
                operation => {
                    self.calls.borrow_mut().push(operation.to_owned());
                    match operation {
                        "bootstrap" => {
                            assert!(std::path::Path::new(arguments[3]).is_file());
                            *self.loaded.borrow_mut() = true;
                            *self.running.borrow_mut() = true;
                        }
                        "kickstart" => *self.running.borrow_mut() = true,
                        "bootout" => {
                            *self.loaded.borrow_mut() = false;
                            *self.running.borrow_mut() = false;
                        }
                        "enable" => *self.disabled.borrow_mut() = false,
                        other => panic!("unexpected launchctl {other}"),
                    }
                    ran(0, "")
                }
            }
        }
    }

    #[test]
    fn the_property_list_starts_at_login_keeps_one_instance_and_restarts_after_failure() {
        let spec = Spec::parse(&request("register", EXECUTABLE)).unwrap();
        let text = render(&spec, Some("/opt/a&b/bin:/usr/bin"));
        assert_eq!(
            text,
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<!-- Aigent Hive version-bound usage monitor -->\n\
<plist version=\"1.0\">\n<dict>\n\
\t<key>Label</key>\n\t<string>com.aigent-hive.usage-monitor.{KEY}</string>\n\
\t<key>ProgramArguments</key>\n\t<array>\n\
\t\t<string>/Users/u ser/.hive/runtime/usage-monitor/bin/hive-0.17.0-a&amp;b.exe</string>\n\
\t\t<string>usage</string>\n\t\t<string>monitor</string>\n\t\t<string>run</string>\n\
\t\t<string>--user-root</string>\n\t\t<string>/home/u ser</string>\n\
\t\t<string>--output</string>\n\t\t<string>json</string>\n\t</array>\n\
\t<key>RunAtLoad</key>\n\t<true/>\n\
\t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n\
\t<key>ThrottleInterval</key>\n\t<integer>60</integer>\n\
\t<key>ProcessType</key>\n\t<string>Background</string>\n\
\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>PATH</key>\n\
\t\t<string>/opt/a&amp;b/bin:/usr/bin</string>\n\t</dict>\n\
</dict>\n</plist>\n"
            )
        );
        assert!(owned(&text, &spec));
        assert!(owned(&render(&spec, None), &spec));
        // Another saved search path is still Hive's file; any other difference is not.
        assert!(owned(&render(&spec, Some("/elsewhere")), &spec));
        for foreign in [
            text.replace("<false/>", "<true/>"),
            text.replace("hive-0.17.0", "hive-0.16.0"),
            text.replace("/usr/bin</string>", "/usr/bin</string><key>x</key><string>y</string>"),
            text.replace("/usr/bin</string>", "/usr/bin</string>\n\t\t<key>DYLD_INSERT_LIBRARIES</key>\n\t\t<string>/evil</string>"),
            format!("{text}\n"),
        ] {
            assert!(!owned(&foreign, &spec));
        }
    }

    #[test]
    fn register_start_inspect_and_unregister_follow_the_launchd_state() {
        let home = tempfile::tempdir().unwrap();
        let launchd = Launchd::with_session();
        let manager = |arguments: &[&str]| launchd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Launchd, &host, &request(operation, EXECUTABLE));
        let file = home.path().join(format!(
            "Library/LaunchAgents/com.aigent-hive.usage-monitor.{KEY}.plist"
        ));

        assert_eq!(call("inspect-task").unwrap(), json!({"present":false}));
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
        assert!(call("start").is_err());

        assert_eq!(call("register").unwrap(), json!({"registered":true}));
        assert!(file.is_file());
        assert!(
            launchd.calls.borrow().is_empty(),
            "registration starts nothing"
        );
        assert_eq!(
            call("inspect-task").unwrap(),
            json!({"present":true,"owned":true,"enabled":true,"state":"NotLoaded"})
        );
        // An exact second registration is refused unless the caller allows reuse.
        assert!(call("register").is_err());
        let mut again = request("register", EXECUTABLE);
        again["allow_existing_exact"] = json!(true);
        assert_eq!(
            dispatch(Kind::Launchd, &host, &again).unwrap(),
            json!({"registered":true,"reused":true})
        );

        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":false})
        );
        assert_eq!(*launchd.calls.borrow(), ["bootstrap"]);
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":true})
        );
        assert_eq!(call("inspect-task").unwrap()["state"], "Running");
        // The monitor ended itself after a pause: launchd still holds it, so start it again.
        *launchd.running.borrow_mut() = false;
        assert_eq!(call("inspect-task").unwrap()["state"], "Ready");
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":false})
        );
        assert_eq!(*launchd.calls.borrow(), ["bootstrap", "kickstart"]);

        *launchd.slow_bootout.borrow_mut() = 2;
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
        assert_eq!(launchd.calls.borrow().last().unwrap(), "bootout");
        assert!(!file.exists());
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            0,
            "no file remains"
        );
        // Disable, then enable again: the same steps work a second time.
        assert_eq!(call("register").unwrap(), json!({"registered":true}));
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":false})
        );
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
    }

    #[test]
    fn an_entry_hive_did_not_write_is_reported_and_never_started_or_removed() {
        let home = tempfile::tempdir().unwrap();
        let launchd = Launchd::with_session();
        *launchd.loaded.borrow_mut() = true;
        let manager = |arguments: &[&str]| launchd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Launchd, &host, &request(operation, EXECUTABLE));
        let file = path(&host, KEY);
        create_new(&file, "<plist><dict><key>Label</key></dict></plist>\n").unwrap();
        assert_eq!(
            call("inspect-task").unwrap(),
            json!({"present":true,"owned":false,"enabled":true,"state":"Ready"})
        );
        for operation in ["register", "start", "unregister"] {
            assert!(call(operation).is_err(), "{operation}");
        }
        let mut again = request("register", EXECUTABLE);
        again["allow_existing_exact"] = json!(true);
        assert!(dispatch(Kind::Launchd, &host, &again).is_err());
        assert!(launchd.calls.borrow().is_empty());
        assert!(file.is_file() && *launchd.loaded.borrow());
        // The same label for another executable is another program's entry too.
        std::fs::remove_file(&file).unwrap();
        let other = Spec::parse(&request("register", "/Users/other/hive.exe")).unwrap();
        create_new(&file, &render(&other, None)).unwrap();
        assert!(call("unregister").is_err());
        assert!(file.is_file());
    }

    #[test]
    fn a_label_turned_off_in_launchd_is_reported_and_a_new_registration_turns_it_on() {
        let home = tempfile::tempdir().unwrap();
        let launchd = Launchd::with_session();
        let manager = |arguments: &[&str]| launchd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Launchd, &host, &request(operation, EXECUTABLE));
        call("register").unwrap();
        *launchd.disabled.borrow_mut() = true;
        assert_eq!(call("inspect-task").unwrap()["enabled"], false);
        assert!(call("start").is_err());
        assert!(launchd.calls.borrow().is_empty());
        call("unregister").unwrap();
        call("register").unwrap();
        assert_eq!(*launchd.calls.borrow(), ["enable"]);
        assert_eq!(call("inspect-task").unwrap()["enabled"], true);
    }

    #[test]
    fn without_a_graphical_login_session_nothing_is_written() {
        let home = tempfile::tempdir().unwrap();
        let launchd = Launchd::default();
        let manager = |arguments: &[&str]| launchd.run(arguments);
        let host = host(home.path(), &manager);
        assert_eq!(
            unavailable(&host),
            Some("this user has no graphical login session (launchd gui domain)")
        );
        let failure = dispatch(Kind::Launchd, &host, &request("register", EXECUTABLE)).unwrap_err();
        assert!(failure.message().contains("no graphical login session"));
        assert!(!home.path().join("Library").exists());
        let missing = |_: &[&str]| Ran::default();
        let host = super::super::tests::host(home.path(), &missing);
        assert_eq!(unavailable(&host), Some("launchctl could not be run"));
        let mut unknown = super::super::tests::host(home.path(), &manager);
        unknown.uid.clear();
        assert!(unavailable(&unknown).unwrap().contains("unknown"));
    }
}
