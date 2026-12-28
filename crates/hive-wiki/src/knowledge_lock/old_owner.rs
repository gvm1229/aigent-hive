//! Whether the Hive that wrote an unowned lock marker can still run (OV170-378).
//!
//! Versions up to 0.13.1 keep neither a kernel lock nor an open file, and their marker names no
//! process. The running programs are the only proof that its writer is gone.
#[cfg(feature = "test-programs")]
use std::cell::Cell;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Process start times are whole seconds, and some file systems store times in steps of two.
const CLOCK_STEP: u64 = 2;
/// Programs that run another system. A Hive inside one can write into a folder of this computer
/// and is not among its processes.
const VIRTUAL_MACHINES: [&str; 9] = [
    "vmmem",
    "vmwp",
    "vmware-vmx",
    "virtualboxvm",
    "qemu-system",
    "prl_vm_app",
    "com.apple.virtualization",
    "com.docker.virtualization",
    "com.docker.hyperkit",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Owner {
    /// No program that could have written the marker runs.
    Gone,
    /// This process runs Hive since before the marker was written.
    Running(u32),
    /// The running programs do not tell.
    Unknown,
}

#[derive(Clone, Debug)]
struct Program {
    pid: u32,
    parent: Option<u32>,
    name: String,
    /// Unix seconds; zero when the system does not tell.
    started: u64,
    /// `hive usage …`, such as the usage monitor, which runs for days, or a program that Hive's
    /// records prove to be that monitor. No version writes unowned markers there.
    usage: bool,
}

/// The usage monitor that runs right now, of the same version as this command, as Hive's own
/// records prove it (OV170-452).
#[derive(Clone, Debug)]
pub struct OwnMonitor {
    pub pid: u32,
    /// The file name of its program, which carries its version and digest.
    pub program: String,
}

/// Reads the records below one user root.
type Records = fn(&Path) -> Option<OwnMonitor>;

thread_local! {
    static OWN_MONITOR: RefCell<Option<(PathBuf, Records)>> = const { RefCell::new(None) };
}

/// Let this command ask which running program is its own usage monitor. The system does not
/// always show a program's command line, and then only the records tell. `records` must answer
/// `None` for anything it cannot prove.
pub fn know_own_monitor(user_root: PathBuf, records: Records) {
    OWN_MONITOR.set(Some((user_root, records)));
}

/// Mark the proven monitor, and the workers it started from the same program, as programs that
/// write no unowned marker. The records are read only while some Hive is not marked already.
fn spare_own_monitor(programs: &mut [Program]) {
    if !programs
        .iter()
        .any(|program| !program.usage && is_hive(&program.name))
    {
        return;
    }
    let Some(monitor) =
        OWN_MONITOR.with_borrow(|known| known.as_ref().and_then(|(root, records)| records(root)))
    else {
        return;
    };
    let same = |name: &str| same_program(name, &monitor.program);
    let Some(started) = programs
        .iter()
        .find(|program| program.pid == monitor.pid && same(&program.name))
        .map(|program| program.started)
    else {
        return;
    };
    for program in programs {
        // One that started before the monitor took over the number of an ended parent.
        let worker =
            program.parent == Some(monitor.pid) && started != 0 && started <= program.started;
        if (program.pid == monitor.pid || worker) && same(&program.name) {
            program.usage = true;
        }
    }
}

/// Whether a listed program name is that of the file `program`. Linux shows only 15 letters.
fn same_program(name: &str, program: &str) -> bool {
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    name.eq_ignore_ascii_case(program)
        || (cfg!(target_os = "linux") && name.len() == 15 && program.starts_with(name))
}

#[cfg(feature = "test-programs")]
thread_local! {
    static LISTED: Cell<Option<&'static [(&'static str, u64)]>> = const { Cell::new(None) };
}

/// Tests name the other programs, each with its start in Unix seconds, so that this thread does
/// not read the ones of the computer. This command and the first process are always listed.
#[cfg(feature = "test-programs")]
pub fn list_other_programs(others: &'static [(&'static str, u64)]) {
    LISTED.set(Some(others));
}

#[cfg(feature = "test-programs")]
fn listed(others: &[(&str, u64)]) -> Vec<Program> {
    let this = std::process::id();
    let mut pid = 1_u32;
    [("init", 1), ("this-command", u64::MAX)]
        .iter()
        .chain(others)
        .map(|&(name, started)| {
            let number = match name {
                "init" => 1,
                "this-command" => this,
                _ => {
                    pid += 1;
                    // Never the number of this command.
                    pid + u32::from(pid >= this)
                }
            };
            Program {
                pid: number,
                parent: None,
                name: name.to_owned(),
                started,
                usage: false,
            }
        })
        .collect()
}

/// Look at the running programs now. The caller must have seen the marker before this call and
/// must check afterwards that it is still the same one.
pub(super) fn look(written: Option<SystemTime>) -> Owner {
    #[cfg(feature = "test-programs")]
    if let Some(others) = LISTED.get() {
        let written = written.and_then(seconds);
        let mut programs = listed(others);
        spare_own_monitor(&mut programs);
        return judge(&programs, std::process::id(), true, written);
    }
    let mut system = System::new();
    let kind = ProcessRefreshKind::nothing().without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let hives: Vec<Pid> = system
        .processes()
        .iter()
        .filter(|(_, process)| is_hive(&process.name().to_string_lossy()))
        .map(|(pid, _)| *pid)
        .collect();
    if !hives.is_empty() {
        // `false` keeps a program that ended meanwhile: it counts until the next look.
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&hives),
            false,
            kind.with_cmd(UpdateKind::Always),
        );
    }
    let mut programs: Vec<Program> = system
        .processes()
        .iter()
        .map(|(pid, process)| Program {
            pid: pid.as_u32(),
            parent: process.parent().map(Pid::as_u32),
            name: process.name().to_string_lossy().into_owned(),
            started: process.start_time(),
            usage: process.cmd().get(1).is_some_and(|first| {
                let first = first.to_string_lossy();
                first == "usage" || first.starts_with("__usage")
            }),
        })
        .collect();
    spare_own_monitor(&mut programs);
    judge(
        &programs,
        std::process::id(),
        sees_every_process(),
        written.and_then(seconds),
    )
}

/// The Unix second of a time that is not in the future.
fn seconds(time: SystemTime) -> Option<u64> {
    time.elapsed().ok()?;
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// Every name a Hive runs under (OV170-444): `hive` from each installer and package, `hive-…`
/// for the monitor copy, the update helper and `hive-old.exe`, `.hive-…` for a staged or set
/// aside program, and the package's own name. Linux shows only 15 letters, which the prefixes
/// cover. A name that only contains `hive`, such as `ArchiveService`, is another program.
fn is_hive(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    // Linux names a replaced program `hive (deleted)`.
    let name = name.strip_suffix(" (deleted)").unwrap_or(&name);
    matches!(name, "hive" | "hive.exe")
        || ["hive-", ".hive-", "aigent-hive"]
            .iter()
            .any(|start| name.starts_with(start))
}

fn judge(programs: &[Program], this: u32, sees_all: bool, written: Option<u64>) -> Owner {
    let above = ancestors(programs, this);
    let mut unknown = !sees_all
        || !programs.iter().any(|program| program.pid == this)
        // An ordinary account sees the first process of the system, a confined one does not.
        || (cfg!(unix) && !programs.iter().any(|program| program.pid == 1))
        || programs.iter().any(|program| {
            let name = program.name.to_ascii_lowercase();
            VIRTUAL_MACHINES.iter().any(|machine| name.starts_with(machine))
        });
    for program in programs {
        // No version starts a Hive while it holds the lock, so none above this one owns it.
        if !is_hive(&program.name)
            || program.usage
            || program.pid == this
            || above.contains(&program.pid)
        {
            continue;
        }
        match written {
            Some(written) if program.started != 0 && program.started <= written => {
                return Owner::Running(program.pid)
            }
            // It started after the marker was written. Linux counts start times from the current
            // clock, so a corrected clock moves them past the marker and proves nothing.
            Some(written)
                if program.started > written + CLOCK_STEP && !cfg!(target_os = "linux") => {}
            _ => unknown = true,
        }
    }
    if unknown {
        Owner::Unknown
    } else {
        Owner::Gone
    }
}

/// The programs that started `this`, directly or through others.
fn ancestors(programs: &[Program], this: u32) -> Vec<u32> {
    let find = |pid: u32| programs.iter().find(|program| program.pid == pid);
    let mut found = Vec::new();
    let mut child = find(this);
    while let Some(parent) = child.and_then(|child| {
        // One that started later took over the number of an ended parent.
        find(child.parent?).filter(|parent| parent.started != 0 && parent.started <= child.started)
    }) {
        if parent.pid == this || found.contains(&parent.pid) {
            break;
        }
        found.push(parent.pid);
        child = Some(parent);
    }
    found
}

/// A container and each WSL distribution list only their own processes.
#[cfg(target_os = "linux")]
fn sees_every_process() -> bool {
    use std::os::unix::fs::MetadataExt as _;
    /// `PROC_PID_INIT_INO`: the kernel gives the outermost process namespace this fixed number.
    const OUTERMOST: u64 = 0xEFFF_FFFC;
    std::fs::metadata("/proc/self/ns/pid").is_ok_and(|namespace| namespace.ino() == OUTERMOST)
}

#[cfg(not(target_os = "linux"))]
const fn sees_every_process() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WRITTEN: u64 = 1_000;

    fn program(pid: u32, parent: u32, name: &str, started: u64) -> Program {
        Program {
            pid,
            parent: Some(parent),
            name: name.to_owned(),
            started,
            usage: false,
        }
    }

    /// The first process, a shell, and this command below it.
    fn quiet() -> Vec<Program> {
        vec![
            program(1, 0, "init", 10),
            program(20, 1, "bash", 500),
            program(30, 20, "hive.exe", WRITTEN + 100),
        ]
    }

    fn with(extra: Program) -> Vec<Program> {
        let mut programs = quiet();
        programs.push(extra);
        programs
    }

    #[test]
    fn without_another_hive_the_owner_is_gone() {
        assert_eq!(judge(&quiet(), 30, true, Some(WRITTEN)), Owner::Gone);
        // Nothing that could own it runs, so its time does not matter.
        assert_eq!(judge(&quiet(), 30, true, None), Owner::Gone);
    }

    #[test]
    fn a_program_that_only_contains_the_letters_is_not_a_hive() {
        for name in [
            "ArchiveService",
            "Archive Utility",
            "The Unarchiver",
            "archiver",
            "beehive",
            "hived",
        ] {
            let other = with(program(40, 1, name, WRITTEN - 900));
            assert_eq!(
                judge(&other, 30, true, Some(WRITTEN)),
                Owner::Gone,
                "{name}"
            );
        }
    }

    #[test]
    fn a_hive_older_than_the_marker_is_the_owner() {
        for name in [
            "hive",
            "hive.exe",
            "HIVE.EXE",
            "hive (deleted)",
            "hive-direct-update-helper.exe",
            "hive-0.17.0-test.39-0123456789abcdef.exe",
            "hive-old.exe",
            "hive-claude-usage-capture",
            ".hive-install.a1B2c3",
            ".hive-replace-backup-0123456789abcdef0123456789abcdef",
            "aigent-hive",
            // The first 15 letters, as Linux shows them.
            "hive-direct-upd",
            "hive-0.13.1-012",
            ".hive-install.a",
            ".hive-replace-b",
            "hive-claude-usa",
        ] {
            for started in [WRITTEN - 900, WRITTEN] {
                assert_eq!(
                    judge(
                        &with(program(40, 1, name, started)),
                        30,
                        true,
                        Some(WRITTEN)
                    ),
                    Owner::Running(40),
                    "{name} {started}"
                );
            }
        }
    }

    #[test]
    fn a_hive_that_started_after_the_marker_is_not_the_owner_where_start_times_are_fixed() {
        let later = with(program(40, 1, "hive", WRITTEN + 50));
        let expected = if cfg!(target_os = "linux") {
            Owner::Unknown
        } else {
            Owner::Gone
        };
        assert_eq!(judge(&later, 30, true, Some(WRITTEN)), expected);
        let near = with(program(40, 1, "hive", WRITTEN + 1));
        assert_eq!(judge(&near, 30, true, Some(WRITTEN)), Owner::Unknown);
    }

    #[test]
    fn an_unreadable_time_proves_nothing_while_another_hive_runs() {
        let other = with(program(40, 1, "hive", WRITTEN + 50));
        assert_eq!(judge(&other, 30, true, None), Owner::Unknown);
        let hidden = with(program(40, 1, "hive", 0));
        assert_eq!(judge(&hidden, 30, true, Some(WRITTEN)), Owner::Unknown);
    }

    #[test]
    fn the_usage_monitor_and_the_update_that_started_this_command_are_not_owners() {
        let mut monitor = program(40, 1, "hive-0.13.1-0123456789abcdef.exe", 100);
        monitor.usage = true;
        assert_eq!(judge(&with(monitor), 30, true, Some(WRITTEN)), Owner::Gone);
        let mut updating = quiet();
        updating[1].name = "hive.exe".to_owned();
        assert_eq!(judge(&updating, 30, true, Some(WRITTEN)), Owner::Gone);
        // The number of the ended parent now belongs to a Hive that started later.
        updating[1].started = WRITTEN + 101;
        assert_ne!(judge(&updating, 30, true, None), Owner::Gone);
    }

    const MONITOR: &str = "hive-0.17.0-0123456789abcdef.exe";

    // The signature of every record reader.
    #[allow(clippy::unnecessary_wraps)]
    fn monitor(_: &Path) -> Option<OwnMonitor> {
        Some(OwnMonitor {
            pid: 40,
            program: MONITOR.to_owned(),
        })
    }

    /// What `judge` answers once the records were asked about `programs`.
    fn spared(records: Records, mut programs: Vec<Program>) -> Owner {
        know_own_monitor(PathBuf::from("root"), records);
        spare_own_monitor(&mut programs);
        OWN_MONITOR.set(None);
        judge(&programs, 30, true, Some(WRITTEN))
    }

    /// Without its command line the proven monitor and its worker still own nothing; every
    /// other program is judged as before (OV170-452).
    #[test]
    fn only_the_program_that_the_records_prove_is_spared() {
        let running = with(program(40, 1, MONITOR, 100));
        assert_eq!(spared(monitor, running.clone()), Owner::Gone);
        let mut working = running.clone();
        working.push(program(41, 40, MONITOR, 200));
        assert_eq!(spared(monitor, working), Owner::Gone);
        // No record, or a damaged one, proves nothing.
        assert_eq!(spared(|_| None, running), Owner::Running(40));
        // An earlier monitor, or another program, has the recorded number.
        for name in [
            "hive-0.13.1-0123456789abcdef.exe",
            "hive-0.17.0-fedcba9876543210.exe",
            "hive-0.17.0-0123456789abcdef.exe.old",
            "hive.exe",
        ] {
            let other = with(program(40, 1, name, 100));
            assert_eq!(spared(monitor, other), Owner::Running(40), "{name}");
        }
        // The same program that the records do not name, such as a second copy started by hand.
        let mut second = with(program(40, 1, MONITOR, 100));
        second.push(program(50, 1, MONITOR, 100));
        assert_eq!(spared(monitor, second), Owner::Running(50));
        // A child with another program, and one older than the monitor that only reuses the
        // number of an ended parent.
        for child in [
            program(41, 40, "hive-0.13.1-0123456789abcdef.exe", 200),
            program(41, 40, MONITOR, 50),
        ] {
            let mut programs = with(program(40, 1, MONITOR, 100));
            programs.push(child);
            assert_eq!(spared(monitor, programs), Owner::Running(41));
        }
    }

    #[test]
    fn linux_shows_the_first_letters_of_the_monitor_program() {
        assert_eq!(
            same_program(&MONITOR[..15], MONITOR),
            cfg!(target_os = "linux")
        );
        assert!(same_program(&format!("{MONITOR} (deleted)"), MONITOR));
    }

    #[test]
    fn a_list_that_may_miss_processes_proves_nothing() {
        assert_eq!(judge(&quiet(), 30, false, Some(WRITTEN)), Owner::Unknown);
        assert_eq!(judge(&[], 30, true, Some(WRITTEN)), Owner::Unknown);
        assert_eq!(
            judge(
                &with(program(40, 1, "vmmemWSL", 5)),
                30,
                true,
                Some(WRITTEN)
            ),
            Owner::Unknown
        );
        if cfg!(unix) {
            assert_eq!(
                judge(&quiet()[1..], 30, true, Some(WRITTEN)),
                Owner::Unknown
            );
        }
    }

    #[test]
    fn a_real_program_named_hive_is_found_until_it_ends() {
        let folder = tempfile::tempdir().unwrap();
        let (source, arguments): (std::path::PathBuf, &[&str]) = if cfg!(windows) {
            let root = std::env::var_os("SystemRoot").unwrap();
            (
                std::path::Path::new(&root).join("System32/PING.EXE"),
                &["-n", "60", "127.0.0.1"],
            )
        } else {
            ("/bin/sleep".into(), &["60"])
        };
        let copy = folder
            .path()
            .join(if cfg!(windows) { "hive.exe" } else { "hive" });
        // macOS refuses to run a copy of some system programs; there the pure tests stand alone.
        std::fs::copy(source, &copy).unwrap();
        let Ok(mut child) = std::process::Command::new(&copy)
            .args(arguments)
            .stdout(std::process::Stdio::null())
            .spawn()
        else {
            return;
        };
        std::thread::sleep(Duration::from_millis(1_100));
        if child.try_wait().unwrap().is_some() {
            return;
        }
        let written = SystemTime::now();
        let owner = look(Some(written));
        let pid = child.id();
        child.kill().unwrap();
        child.wait().unwrap();
        // Another Hive of this computer may be named first.
        assert!(matches!(owner, Owner::Running(_)), "{owner:?}");
        assert_ne!(look(Some(written)), Owner::Running(pid));
    }
}
