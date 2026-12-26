//! Linux: one systemd user unit per Hive user root.
//!
//! The unit in `~/.config/systemd/user` is wanted by `default.target`, so the user's systemd
//! starts the monitor at login, keeps one instance and starts it again after a failed exit
//! (`Restart=on-failure`, one minute apart, at most four starts in ten minutes). A computer
//! without a systemd user session gets no entry and a reason; nothing else is used instead.
use super::{create_new, failure, read_entry, Host, Spec};
use crate::run::AdapterError;
use serde_json::{json, Value};
use std::path::PathBuf;

const SYSTEMCTL: &str = "systemctl";
pub(in crate::usage_monitor) const NO_SESSION: &str =
    "this user has no systemd user session (systemctl --user cannot reach it)";
pub(in crate::usage_monitor) const NO_SYSTEMCTL: &str =
    "systemctl could not be run (no systemd on this computer)";
const PATH_OPEN: &str = "Environment=\"PATH=";
const PATH_CLOSE: &str = "\"\nRestart=on-failure\n";

pub(in crate::usage_monitor) fn unit_name(key: &str) -> String {
    format!("aigent-hive-usage-monitor-{key}.service")
}

fn folder(host: &Host<'_>) -> PathBuf {
    host.config_home
        .clone()
        .unwrap_or_else(|| host.home.join(".config"))
        .join("systemd/user")
}

pub(in crate::usage_monitor) fn path(host: &Host<'_>, key: &str) -> PathBuf {
    folder(host).join(unit_name(key))
}

/// The link `systemctl --user enable` makes for `WantedBy=default.target`.
fn wanted_link(host: &Host<'_>, key: &str) -> PathBuf {
    folder(host)
        .join("default.target.wants")
        .join(unit_name(key))
}

/// One quoted word of a unit file. `%` and `$` would otherwise be expanded by systemd.
fn quote(text: &str, command: bool) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            '$' if command => quoted.push_str("$$"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

/// The exact bytes of the unit file Hive writes.
pub(in crate::usage_monitor) fn render(spec: &Spec, search_path: Option<&str>) -> String {
    let saved = search_path.map(|value| {
        let quoted = quote(value, false);
        quoted[1..quoted.len() - 1].to_owned()
    });
    render_raw(spec, saved.as_deref())
}

fn render_raw(spec: &Spec, escaped_path: Option<&str>) -> String {
    let command = spec
        .argv
        .iter()
        .map(|argument| quote(argument, true))
        .collect::<Vec<_>>()
        .join(" ");
    let mut text = format!(
        "# Aigent Hive version-bound usage monitor\n[Unit]\nDescription=Aigent Hive usage monitor\n\
StartLimitIntervalSec=600\nStartLimitBurst=4\n\n[Service]\nType=simple\nExecStart={command}\n"
    );
    if let Some(search_path) = escaped_path {
        text.push_str(PATH_OPEN);
        text.push_str(search_path);
        text.push_str("\"\n");
    }
    text.push_str("Restart=on-failure\nRestartSec=60\n\n[Install]\nWantedBy=default.target\n");
    text
}

/// A saved value that cannot leave its quotes or its line.
fn closed(value: &str) -> bool {
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                if characters.next().is_none() {
                    return false;
                }
            }
            '"' | '\n' | '\r' => return false,
            _ => {}
        }
    }
    true
}

/// Whether `text` is the file Hive writes for `spec`. Only the saved `PATH` value may differ.
pub(in crate::usage_monitor) fn owned(text: &str, spec: &Spec) -> bool {
    let saved = text.split_once(PATH_OPEN).and_then(|(_, rest)| {
        rest.split_once(PATH_CLOSE)
            .map(|(value, _)| value)
            .filter(|value| closed(value))
    });
    render_raw(spec, saved) == text
}

/// Why this user has no systemd session that can hold a unit, or `None`.
pub(super) fn unavailable(host: &Host<'_>) -> Option<&'static str> {
    if host.home.as_os_str().is_empty() || host.uid.is_empty() {
        return Some(super::UNKNOWN_USER);
    }
    let probe = (host.run)(&[SYSTEMCTL, "--user", "is-system-running"]);
    if probe.code.is_none() {
        return Some(NO_SYSTEMCTL);
    }
    // `degraded` means another unit failed; the user's systemd itself answers.
    if matches!(
        probe.stdout.trim(),
        "running" | "degraded" | "starting" | "initializing"
    ) {
        None
    } else {
        Some(NO_SESSION)
    }
}

/// The first word a `systemctl --user <query> <unit>` prints, whatever its exit code.
fn answer(host: &Host<'_>, query: &str, spec: &Spec) -> Result<String, AdapterError> {
    let shown = host.run(&[SYSTEMCTL, "--user", query, &unit_name(&spec.key)])?;
    Ok(shown
        .stdout
        .split_whitespace()
        .next()
        .unwrap_or("unknown")
        .to_owned())
}

fn enabled(host: &Host<'_>, spec: &Spec) -> Result<bool, AdapterError> {
    Ok(answer(host, "is-enabled", spec)? == "enabled")
}

fn manage(host: &Host<'_>, arguments: &[&str]) -> Result<bool, AdapterError> {
    let mut command = vec![SYSTEMCTL, "--user"];
    command.extend(arguments);
    Ok(host.run(&command)?.success())
}

pub(super) fn register(host: &Host<'_>, spec: &Spec, reuse: bool) -> Result<Value, AdapterError> {
    if let Some(reason) = unavailable(host) {
        return Err(failure(reason));
    }
    let file = path(host, &spec.key);
    let unit = unit_name(&spec.key);
    if let Some(entry) = read_entry(host, &file)? {
        if reuse && entry.is_ok_and(|text| owned(&text, spec)) && enabled(host, spec)? {
            return Ok(json!({"registered":true,"reused":true}));
        }
        return Err(failure(
            "autostart entry already exists; disable the owned monitor before replacing it",
        ));
    }
    create_new(&file, &render(spec, host.search_path.as_deref()))?;
    let registered = manage(host, &["daemon-reload"]).and_then(|reloaded| {
        Ok(reloaded && manage(host, &["enable", &unit])? && enabled(host, spec)?)
    });
    if !matches!(registered, Ok(true)) {
        // Nothing may stay behind from a registration that did not finish.
        let _ = manage(host, &["disable", &unit]);
        let _ = std::fs::remove_file(wanted_link(host, &spec.key));
        let _ = std::fs::remove_file(&file);
        let _ = manage(host, &["daemon-reload"]);
        registered?;
        return Err(failure("systemd did not enable the monitor unit"));
    }
    Ok(json!({"registered":true}))
}

pub(super) fn start(host: &Host<'_>, spec: &Spec) -> Result<Value, AdapterError> {
    let owned_entry = read_entry(host, &path(host, &spec.key))?
        .and_then(Result::ok)
        .is_some_and(|text| owned(&text, spec));
    if !owned_entry || !enabled(host, spec)? {
        return Err(failure(
            "owned autostart entry is absent, disabled, or changed; no start",
        ));
    }
    if matches!(
        answer(host, "is-active", spec)?.as_str(),
        "active" | "activating"
    ) {
        return Ok(json!({"started":true,"reused":true}));
    }
    let unit = unit_name(&spec.key);
    // Clear an earlier start limit, so a person's explicit start is not refused by it.
    let _ = manage(host, &["reset-failed", &unit])?;
    if !manage(host, &["start", &unit])? {
        return Err(failure("systemd did not start the monitor unit"));
    }
    Ok(json!({"started":true,"reused":false}))
}

pub(super) fn inspect(host: &Host<'_>, spec: &Spec) -> Result<Value, AdapterError> {
    let Some(entry) = read_entry(host, &path(host, &spec.key))? else {
        return Ok(json!({"present":false}));
    };
    Ok(
        json!({"present":true,"owned":entry.is_ok_and(|text| owned(&text, spec)),
        "enabled":enabled(host, spec)?,"state":answer(host, "is-active", spec)?}),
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
    let unit = unit_name(&spec.key);
    // Without a reachable user systemd nothing runs the unit; only its files are left.
    if unavailable(host).is_none() && !manage(host, &["disable", "--now", &unit])? {
        return Err(failure(
            "systemd did not stop and disable the monitor unit; no removal",
        ));
    }
    let link = wanted_link(host, &spec.key);
    if std::fs::symlink_metadata(&link).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        std::fs::remove_file(&link).map_err(|_| failure("cannot remove the autostart link"))?;
    }
    std::fs::remove_file(&file).map_err(|_| failure("cannot remove the autostart entry"))?;
    let _ = manage(host, &["daemon-reload"])?;
    let _ = manage(host, &["reset-failed", &unit])?;
    Ok(json!({"removed":true}))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{host, ran, request, KEY};
    use super::super::{dispatch, Kind, Ran};
    use super::*;
    use std::cell::RefCell;

    const EXECUTABLE: &str = "/home/u ser/.hive/runtime/usage-monitor/bin/hive-0.17.0-100%$x.exe";

    /// A stand-in user systemd: whether it answers, and the unit's enabled and active state.
    struct Systemd {
        state: RefCell<&'static str>,
        enabled: RefCell<bool>,
        active: RefCell<&'static str>,
        refuse: RefCell<Option<&'static str>>,
        calls: RefCell<Vec<String>>,
        folder: PathBuf,
    }

    impl Systemd {
        fn new(home: &std::path::Path) -> Self {
            Self {
                state: RefCell::new("running"),
                enabled: RefCell::new(false),
                active: RefCell::new("inactive"),
                refuse: RefCell::new(None),
                calls: RefCell::new(Vec::new()),
                folder: home.join(".config/systemd/user"),
            }
        }

        fn run(&self, arguments: &[&str]) -> Ran {
            assert_eq!(&arguments[..2], [SYSTEMCTL, "--user"]);
            let reachable = *self.state.borrow() != "offline";
            let unit = unit_name(KEY);
            match arguments[2] {
                "is-system-running" => ran(i32::from(!reachable), *self.state.borrow()),
                _ if !reachable => ran(1, ""),
                "is-enabled" => {
                    let text = if *self.enabled.borrow() {
                        "enabled"
                    } else if self.folder.join(&unit).is_file() {
                        "disabled"
                    } else {
                        "not-found"
                    };
                    ran(i32::from(text != "enabled"), &format!("{text}\n"))
                }
                "is-active" => ran(
                    i32::from(*self.active.borrow() != "active"),
                    &format!("{}\n", self.active.borrow()),
                ),
                operation => {
                    self.calls.borrow_mut().push(arguments[2..].join(" "));
                    if *self.refuse.borrow() == Some(operation) {
                        return ran(1, "");
                    }
                    let link = self.folder.join("default.target.wants").join(&unit);
                    match operation {
                        "daemon-reload" | "reset-failed" => {}
                        "enable" => {
                            assert!(self.folder.join(&unit).is_file());
                            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
                            #[cfg(unix)]
                            std::os::unix::fs::symlink(self.folder.join(&unit), &link).unwrap();
                            *self.enabled.borrow_mut() = true;
                        }
                        "start" => *self.active.borrow_mut() = "active",
                        "disable" => {
                            let _ = std::fs::remove_file(&link);
                            *self.enabled.borrow_mut() = false;
                            if arguments.contains(&"--now") {
                                *self.active.borrow_mut() = "inactive";
                            }
                        }
                        other => panic!("unexpected systemctl {other}"),
                    }
                    ran(0, "")
                }
            }
        }
    }

    fn files(folder: &std::path::Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut pending = vec![folder.to_path_buf()];
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(next).into_iter().flatten().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    pending.push(entry.path());
                } else {
                    found.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        found
    }

    #[test]
    fn the_unit_starts_at_login_keeps_one_instance_and_restarts_after_failure() {
        let spec = Spec::parse(&request("register", EXECUTABLE)).unwrap();
        let text = render(&spec, Some("/opt/50%/\"q\"/bin:/usr/bin"));
        assert_eq!(
            text,
            "# Aigent Hive version-bound usage monitor\n\
[Unit]\nDescription=Aigent Hive usage monitor\nStartLimitIntervalSec=600\nStartLimitBurst=4\n\n\
[Service]\nType=simple\n\
ExecStart=\"/home/u ser/.hive/runtime/usage-monitor/bin/hive-0.17.0-100%%$$x.exe\" \"usage\" \"monitor\" \"run\" \"--user-root\" \"/home/u ser\" \"--output\" \"json\"\n\
Environment=\"PATH=/opt/50%%/\\\"q\\\"/bin:/usr/bin\"\n\
Restart=on-failure\nRestartSec=60\n\n[Install]\nWantedBy=default.target\n"
        );
        assert!(owned(&text, &spec));
        assert!(owned(&render(&spec, None), &spec));
        // Another saved search path is still Hive's file; any other difference is not.
        assert!(owned(&render(&spec, Some("/elsewhere")), &spec));
        for foreign in [
            text.replace("on-failure", "always"),
            text.replace("hive-0.17.0", "hive-0.16.0"),
            text.replace("/usr/bin\"\n", "/usr/bin\" \"LD_PRELOAD=/evil\"\n"),
            text.replace("/usr/bin\"\n", "/usr/bin\"\nExecStartPre=/evil\n"),
            text.replace("/usr/bin\"\n", "/usr/bin\\\"\n"),
            format!("{text}\n"),
        ] {
            assert!(!owned(&foreign, &spec), "{foreign}");
        }
    }

    #[test]
    fn register_start_inspect_and_unregister_follow_the_systemd_state() {
        let home = tempfile::tempdir().unwrap();
        let systemd = Systemd::new(home.path());
        let manager = |arguments: &[&str]| systemd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Systemd, &host, &request(operation, EXECUTABLE));
        let unit = unit_name(KEY);
        let file = systemd.folder.join(&unit);

        assert_eq!(call("inspect-task").unwrap(), json!({"present":false}));
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
        assert!(call("start").is_err());
        assert!(systemd.calls.borrow().is_empty());

        assert_eq!(call("register").unwrap(), json!({"registered":true}));
        assert!(file.is_file());
        assert_eq!(
            *systemd.calls.borrow(),
            ["daemon-reload".to_owned(), format!("enable {unit}")],
            "registration starts nothing"
        );
        assert_eq!(
            call("inspect-task").unwrap(),
            json!({"present":true,"owned":true,"enabled":true,"state":"inactive"})
        );
        // An exact second registration is refused unless the caller allows reuse.
        assert!(call("register").is_err());
        let mut again = request("register", EXECUTABLE);
        again["allow_existing_exact"] = json!(true);
        assert_eq!(
            dispatch(Kind::Systemd, &host, &again).unwrap(),
            json!({"registered":true,"reused":true})
        );

        systemd.calls.borrow_mut().clear();
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":false})
        );
        assert_eq!(
            *systemd.calls.borrow(),
            [format!("reset-failed {unit}"), format!("start {unit}")]
        );
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":true})
        );
        assert_eq!(call("inspect-task").unwrap()["state"], "active");
        // Three failed restarts ended the unit; an explicit start clears the limit first.
        *systemd.active.borrow_mut() = "failed";
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":false})
        );

        systemd.calls.borrow_mut().clear();
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
        assert_eq!(systemd.calls.borrow()[0], format!("disable --now {unit}"));
        assert_eq!(
            files(&systemd.folder),
            Vec::<String>::new(),
            "no file remains"
        );
        assert_eq!(*systemd.active.borrow(), "inactive");
        // Disable, then enable again: the same steps work a second time.
        assert_eq!(call("register").unwrap(), json!({"registered":true}));
        assert_eq!(
            call("start").unwrap(),
            json!({"started":true,"reused":false})
        );
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
        assert_eq!(files(&systemd.folder), Vec::<String>::new());
    }

    #[test]
    fn an_entry_hive_did_not_write_is_reported_and_never_started_or_removed() {
        let home = tempfile::tempdir().unwrap();
        let systemd = Systemd::new(home.path());
        let manager = |arguments: &[&str]| systemd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Systemd, &host, &request(operation, EXECUTABLE));
        let file = path(&host, KEY);
        create_new(&file, "[Service]\nExecStart=/usr/bin/other\n").unwrap();
        *systemd.enabled.borrow_mut() = true;
        assert_eq!(
            call("inspect-task").unwrap(),
            json!({"present":true,"owned":false,"enabled":true,"state":"inactive"})
        );
        for operation in ["register", "start", "unregister"] {
            assert!(call(operation).is_err(), "{operation}");
        }
        let mut again = request("register", EXECUTABLE);
        again["allow_existing_exact"] = json!(true);
        assert!(dispatch(Kind::Systemd, &host, &again).is_err());
        assert!(systemd.calls.borrow().is_empty());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "[Service]\nExecStart=/usr/bin/other\n"
        );
        // A symbolic link at the entry path is never followed.
        #[cfg(unix)]
        {
            std::fs::remove_file(&file).unwrap();
            let spec = Spec::parse(&request("register", EXECUTABLE)).unwrap();
            let elsewhere = home.path().join("elsewhere.service");
            std::fs::write(&elsewhere, render(&spec, None)).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
            assert_eq!(call("inspect-task").unwrap()["owned"], false);
            assert!(call("unregister").is_err());
            assert!(elsewhere.is_file());
        }
    }

    #[test]
    fn a_registration_that_systemd_refuses_leaves_no_file() {
        let home = tempfile::tempdir().unwrap();
        for step in ["daemon-reload", "enable"] {
            let systemd = Systemd::new(home.path());
            *systemd.refuse.borrow_mut() = Some(step);
            let manager = |arguments: &[&str]| systemd.run(arguments);
            let host = host(home.path(), &manager);
            assert!(dispatch(Kind::Systemd, &host, &request("register", EXECUTABLE)).is_err());
            assert_eq!(files(&systemd.folder), Vec::<String>::new(), "{step}");
        }
        // A unit a person disabled is reported and never started.
        let systemd = Systemd::new(home.path());
        let manager = |arguments: &[&str]| systemd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Systemd, &host, &request(operation, EXECUTABLE));
        call("register").unwrap();
        *systemd.enabled.borrow_mut() = false;
        assert_eq!(call("inspect-task").unwrap()["enabled"], false);
        assert!(call("start").is_err());
        // A stop that systemd refuses keeps the entry.
        *systemd.enabled.borrow_mut() = true;
        *systemd.refuse.borrow_mut() = Some("disable");
        assert!(call("unregister").is_err());
        assert!(path(&host, KEY).is_file());
    }

    #[test]
    fn without_a_systemd_user_session_nothing_is_written_and_owned_files_can_still_go() {
        let home = tempfile::tempdir().unwrap();
        let systemd = Systemd::new(home.path());
        let manager = |arguments: &[&str]| systemd.run(arguments);
        let host = host(home.path(), &manager);
        let call =
            |operation: &str| dispatch(Kind::Systemd, &host, &request(operation, EXECUTABLE));
        call("register").unwrap();
        *systemd.state.borrow_mut() = "offline";
        assert_eq!(
            unavailable(&host),
            Some("this user has no systemd user session (systemctl --user cannot reach it)")
        );
        systemd.calls.borrow_mut().clear();
        assert_eq!(call("unregister").unwrap(), json!({"removed":true}));
        assert_eq!(files(&systemd.folder), Vec::<String>::new());
        assert!(!systemd
            .calls
            .borrow()
            .iter()
            .any(|call| call.starts_with("disable")));
        let failure = call("register").unwrap_err();
        assert!(failure.message().contains("no systemd user session"));
        assert_eq!(files(&systemd.folder), Vec::<String>::new());
        for state in ["degraded", "starting"] {
            *systemd.state.borrow_mut() = state;
            assert_eq!(unavailable(&host), None, "{state}");
        }
        let missing = |_: &[&str]| Ran::default();
        let host = super::super::tests::host(home.path(), &missing);
        assert_eq!(
            unavailable(&host),
            Some("systemctl could not be run (no systemd on this computer)")
        );
        let mut custom = super::super::tests::host(home.path(), &missing);
        custom.config_home = Some(home.path().join("xdg"));
        assert_eq!(
            path(&custom, KEY),
            home.path().join("xdg/systemd/user").join(unit_name(KEY))
        );
    }
}
