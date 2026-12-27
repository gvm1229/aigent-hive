//! Free-space measurement and the disk floor for new automatic work (OV170-188).
//!
//! [`automatic_check`] runs inside every automatic-dispatch check: when a drive under the work
//! folder or the user root has less free space than 10% of its size, or cannot be measured, new
//! automatic work is refused. `hive storage` shows the same numbers with [`report`].

use crate::bilingual::either;
use hive_core::disk_floor::{DiskSpace, DISK_FLOOR_CODE, DISK_UNMEASURED_CODE};
use hive_core::held_lock::write_shared_file;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// Discord notices for the floor are sent at most this often per user root.
const NOTICE_INTERVAL_SECONDS: u64 = 6 * 3_600;
const NOTICE_STATE: &str = ".hive/runtime/disk-floor-notice.json";
const MAX_NOTICE_STATE_BYTES: u64 = 4 * 1024;

/// One measured drive: the mount point that holds `path` and its free and total bytes.
#[derive(Clone, Debug)]
pub(crate) struct Measured {
    pub(crate) path: PathBuf,
    pub(crate) mount_point: PathBuf,
    pub(crate) space: DiskSpace,
}

impl Measured {
    fn json(&self) -> Value {
        json!({
            "path": self.path,
            "mount_point": self.mount_point,
            "available_bytes": self.space.available_bytes,
            "total_bytes": self.space.total_bytes,
            "floor_bytes": self.space.floor_bytes(),
            "free_percent": self.space.free_percent(),
            "meets_floor": self.space.meets_floor(),
        })
    }
}

#[cfg(test)]
thread_local! {
    /// Unit tests set the measurement here instead of reading the real drive.
    static FAKE: std::cell::RefCell<Option<Result<DiskSpace, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Use `space` (or a measurement failure) for every drive on this thread until reset.
#[cfg(test)]
pub(crate) fn set_fake(space: Option<Result<DiskSpace, String>>) {
    FAKE.with(|fake| *fake.borrow_mut() = space);
}

#[cfg(test)]
fn fake() -> Option<Result<DiskSpace, String>> {
    FAKE.with(|fake| fake.borrow().clone())
}

/// Debug builds accept `HIVE_TEST_DISK_SPACE=<available>/<total>` or `unmeasured` so the
/// command-line tests can show both answers. Release builds never read it.
#[cfg(all(debug_assertions, not(test)))]
fn fake() -> Option<Result<DiskSpace, String>> {
    let value = std::env::var("HIVE_TEST_DISK_SPACE").ok()?;
    if value == "unmeasured" {
        return Some(Err("test measurement failure".to_owned()));
    }
    let (available, total) = value.split_once('/')?;
    Some(Ok(DiskSpace {
        available_bytes: available.parse().ok()?,
        total_bytes: total.parse().ok()?,
    }))
}

#[cfg(all(not(debug_assertions), not(test)))]
const fn fake() -> Option<Result<DiskSpace, String>> {
    None
}

/// The nearest existing folder of `path`, resolved, without the Windows `\\?\` prefix.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    let mut current = path;
    loop {
        if let Ok(found) = std::fs::canonicalize(current) {
            return Ok(strip_verbatim(&found));
        }
        current = current
            .parent()
            .ok_or_else(|| format!("no existing folder holds {}", path.display()))?;
    }
}

/// One single-quoted argument of a printed command, for `PowerShell` on Windows and `sh` elsewhere.
pub(crate) fn shell_quote(path: &Path) -> String {
    let value = path.to_string_lossy();
    format!(
        "'{}'",
        if cfg!(windows) {
            value.replace('\'', "''")
        } else {
            value.replace('\'', "'\"'\"'")
        }
    )
}

pub(crate) fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .filter(|rest| !rest.starts_with("UNC\\"))
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// Compare path parts; Windows drive letters and folder names ignore case.
fn same_part(left: Component<'_>, right: Component<'_>) -> bool {
    if cfg!(windows) {
        left.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
    } else {
        left == right
    }
}

fn holds(mount_point: &Path, path: &Path) -> Option<usize> {
    let mount: Vec<Component<'_>> = mount_point.components().collect();
    let mut parts = path.components();
    for part in &mount {
        if !same_part(*part, parts.next()?) {
            return None;
        }
    }
    Some(mount.len())
}

/// Measure the drive that holds `path`: the mounted drive with the longest matching mount point.
pub(crate) fn measure(path: &Path) -> Result<Measured, String> {
    if let Some(fake) = fake() {
        return fake.map(|space| Measured {
            path: strip_verbatim(path),
            mount_point: PathBuf::from("test"),
            space,
        });
    }
    let target = resolved(path)?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let disk = disks
        .list()
        .iter()
        .filter_map(|disk| holds(disk.mount_point(), &target).map(|depth| (depth, disk)))
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, disk)| disk)
        .ok_or_else(|| format!("no mounted drive holds {}", target.display()))?;
    let space = DiskSpace {
        available_bytes: disk.available_space(),
        total_bytes: disk.total_space(),
    };
    if space.total_bytes == 0 {
        return Err(format!(
            "the drive at {} reports no size",
            disk.mount_point().display()
        ));
    }
    Ok(Measured {
        path: strip_verbatim(path),
        mount_point: disk.mount_point().to_path_buf(),
        space,
    })
}

/// The drives under `paths`, one row each; a failed measurement is a row with its reason.
pub(crate) fn report(paths: &[&Path]) -> Value {
    let rows: Vec<Value> = paths
        .iter()
        .map(|path| match measure(path) {
            Ok(measured) => measured.json(),
            Err(reason) => {
                json!({"path": strip_verbatim(path), "measured": false, "reason": reason})
            }
        })
        .collect();
    json!({
        "floor_percent": hive_core::disk_floor::DISK_FLOOR_PERCENT,
        "drives": rows,
    })
}

/// The floor check before new automatic work: `Err((code, reason))` refuses it, in the language
/// `korean` is asked for only then.
pub(crate) fn automatic_check(
    paths: &[&Path],
    korean: impl Fn() -> bool,
) -> Result<(), (&'static str, String)> {
    for path in paths {
        let measured = measure(path).map_err(|reason| {
            let path = strip_verbatim(path);
            let path = path.display();
            (
                DISK_UNMEASURED_CODE,
                either(
                    korean(),
                    format!("{path} 폴더가 있는 드라이브의 여유 공간을 재지 못해({reason}) 새 자동 작업을 보류함. 직접 요청한 작업은 계속 실행"),
                    format!("free space on the drive of {path} could not be measured ({reason}), so new automatic work waits. Work you ask for directly still runs"),
                ),
            )
        })?;
        if !measured.space.meets_floor() {
            return Err((DISK_FLOOR_CODE, floor_reason(&measured, korean())));
        }
    }
    Ok(())
}

fn floor_reason(measured: &Measured, korean: bool) -> String {
    if korean {
        return format!(
            "{} 드라이브의 여유 공간은 {}바이트 중 {}바이트({}%)로, 기준 10%({}바이트)보다 적음. 새 자동 작업은 시작하지 않음. 실행 중인 작업과 직접 요청한 작업은 계속 실행. 공간을 비운 뒤(`hive storage`, `hive prune --dry-run`) 다시 시도하기",
            measured.mount_point.display(),
            measured.space.total_bytes,
            measured.space.available_bytes,
            measured.space.free_percent(),
            measured.space.floor_bytes(),
        );
    }
    format!(
        "the drive at {} has {} bytes free of {} ({}%), below the 10% floor of {} bytes, so new automatic work starts nothing. Running work goes on and work you ask for directly still runs. Free space (`hive storage`, `hive prune --dry-run`) and try again",
        measured.mount_point.display(),
        measured.space.available_bytes,
        measured.space.total_bytes,
        measured.space.free_percent(),
        measured.space.floor_bytes(),
    )
}

/// Send one Discord notice when the floor refuses work and notices are configured, at most once
/// every [`NOTICE_INTERVAL_SECONDS`]. Never fails the refusal it reports.
pub(crate) fn notify_floor(user_root: Option<&Path>, reason: &str) {
    let Some(user_root) = user_root else {
        return;
    };
    let Some(config) = crate::usage_tools::load_config(user_root) else {
        return;
    };
    let discord = &config.usage_monitor.discord;
    if !discord.enabled {
        return;
    }
    let Ok(root) = crate::user_install::open_user_root_for_setup(user_root) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    if !notice_due(&root, now) {
        return;
    }
    let korean = crate::usage_tools::korean(&config);
    let text = floor_text(reason, korean);
    let _ = send(
        discord.enabled,
        discord.channel_for(crate::user_setup::DiscordCategory::UsageMonitor),
        &text,
    );
}

/// The notice's words. `reason` is [`floor_reason`]: only its first clause, the numbers, is news
/// here; the lines around it say the rest.
fn floor_text(reason: &str, korean: bool) -> String {
    let numbers = reason
        .split_once(", so new automatic work")
        .or_else(|| reason.split_once(". 새 자동 작업은"))
        .map_or(reason, |(numbers, _)| numbers);
    let numbers = hive_core::decision::discord_excerpt(numbers, 300);
    if korean {
        format!("💾 **디스크 여유 공간 부족**\n\n📉 여유 공간이 전체의 10%보다 적음\n🤖 새 자동 작업은 시작하지 않음\n▶️ 실행 중인 작업과 직접 요청한 작업은 계속 진행\n\n🧹 정리  `hive storage` · `hive prune --dry-run`\n\n🔍 자세히\n{numbers}")
    } else {
        format!("💾 **Low disk space**\n\n📉 Free space is below 10% of the drive\n🤖 No new automatic work starts\n▶️ Running work and work you ask for go on\n\n🧹 Free space  `hive storage` · `hive prune --dry-run`\n\n🔍 Details\n{numbers}")
    }
}

#[cfg(not(test))]
fn send(enabled: bool, channel: Option<&str>, text: &str) -> crate::discord::NotificationOutcome {
    crate::discord::notify_content(enabled, channel, text)
}

/// Unit tests never reach the network.
#[cfg(test)]
fn send(enabled: bool, channel: Option<&str>, text: &str) -> crate::discord::NotificationOutcome {
    crate::discord::notify_content_with(enabled, channel, text, |_| None, |_| Err(()))
}

/// Whether the last notice is older than the interval; records `now` when it is.
fn notice_due(root: &cap_std::fs::Dir, now: u64) -> bool {
    let path = Path::new(NOTICE_STATE);
    let last = root
        .metadata(path)
        .ok()
        .filter(|metadata| metadata.is_file() && metadata.len() <= MAX_NOTICE_STATE_BYTES)
        .and_then(|_| root.read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value["last_notice_unix_seconds"].as_u64());
    if last.is_some_and(|last| now.saturating_sub(last) < NOTICE_INTERVAL_SECONDS) {
        return false;
    }
    let bytes = json!({"schema_version": 1, "last_notice_unix_seconds": now}).to_string();
    path.parent()
        .is_some_and(|parent| root.create_dir_all(parent).is_ok())
        && write_shared_file(root, path, bytes.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(available_bytes: u64, total_bytes: u64) -> DiskSpace {
        DiskSpace {
            available_bytes,
            total_bytes,
        }
    }

    #[test]
    fn the_real_drive_of_a_temporary_folder_is_measured() {
        set_fake(None);
        let folder = tempfile::tempdir().unwrap();
        let measured = measure(&folder.path().join("not-yet-created")).unwrap();
        assert!(measured.space.total_bytes > 0, "{measured:?}");
        assert!(measured.space.available_bytes <= measured.space.total_bytes);
        assert!(holds(&measured.mount_point, &resolved(folder.path()).unwrap()).is_some());
    }

    #[test]
    fn the_floor_notice_has_exact_korean_and_english_words() {
        let reason = "the drive at D:/ has 9 bytes free of 100 (9%), below the 10% floor of 10 bytes, so new automatic work starts nothing. Running work goes on";
        let numbers =
            "the drive at D\\:/ has 9 bytes free of 100 (9%), below the 10% floor of 10 bytes";
        assert_eq!(floor_text(reason, true), format!("💾 **디스크 여유 공간 부족**\n\n📉 여유 공간이 전체의 10%보다 적음\n🤖 새 자동 작업은 시작하지 않음\n▶️ 실행 중인 작업과 직접 요청한 작업은 계속 진행\n\n🧹 정리  `hive storage` · `hive prune --dry-run`\n\n🔍 자세히\n{numbers}"));
        assert_eq!(floor_text(reason, false), format!("💾 **Low disk space**\n\n📉 Free space is below 10% of the drive\n🤖 No new automatic work starts\n▶️ Running work and work you ask for go on\n\n🧹 Free space  `hive storage` · `hive prune --dry-run`\n\n🔍 Details\n{numbers}"));
        for korean in [true, false] {
            crate::usage_notice::no_measurement_failure(&floor_text(reason, korean));
        }
        // The real reason still has the clause the notice cuts at.
        let measured = Measured {
            path: "/x".into(),
            mount_point: "/".into(),
            space: space(9, 100),
        };
        for (korean, ending) in [(false, "floor of 10 bytes"), (true, "보다 적음")] {
            let text = floor_text(&floor_reason(&measured, korean), korean);
            assert!(text.ends_with(ending), "{text}");
        }
    }

    #[test]
    fn below_the_floor_refuses_and_at_the_floor_allows() {
        let folder = tempfile::tempdir().unwrap();
        set_fake(Some(Ok(space(9, 100))));
        let (code, reason) = automatic_check(&[folder.path()], || false).unwrap_err();
        assert_eq!(code, DISK_FLOOR_CODE);
        assert!(reason.contains("(9%)"), "{reason}");
        set_fake(Some(Ok(space(10, 100))));
        assert!(automatic_check(&[folder.path()], || false).is_ok());
        set_fake(None);
    }

    #[test]
    fn a_failed_measurement_holds_new_automatic_work() {
        let folder = tempfile::tempdir().unwrap();
        set_fake(Some(Err("no drive".to_owned())));
        let (code, reason) = automatic_check(&[folder.path()], || false).unwrap_err();
        assert_eq!(code, DISK_UNMEASURED_CODE);
        assert!(reason.contains("no drive"), "{reason}");
        let shown = report(&[folder.path()]);
        assert_eq!(shown["drives"][0]["measured"], false);
        set_fake(None);
    }

    #[test]
    fn report_shows_free_space_and_the_floor() {
        let folder = tempfile::tempdir().unwrap();
        set_fake(Some(Ok(space(250, 1_000))));
        let shown = report(&[folder.path()]);
        assert_eq!(shown["floor_percent"], 10);
        let drive = &shown["drives"][0];
        assert_eq!(drive["available_bytes"], 250);
        assert_eq!(drive["floor_bytes"], 100);
        assert_eq!(drive["free_percent"], 25);
        assert_eq!(drive["meets_floor"], true);
        set_fake(None);
    }

    /// Windows: the user root may arrive as `\\?\C:\...`; reports show the plain path.
    #[test]
    fn reported_paths_drop_the_windows_verbatim_prefix() {
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\Users\me")),
            PathBuf::from(r"C:\Users\me")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\?\UNC\server\share")
        );
        set_fake(Some(Ok(space(50, 100))));
        let shown = report(&[Path::new(r"\\?\C:\Users\me")]);
        set_fake(None);
        assert_eq!(shown["drives"][0]["path"], r"C:\Users\me");
    }

    #[test]
    fn mount_points_match_whole_path_parts() {
        assert_eq!(holds(Path::new("/"), Path::new("/home/user")), Some(1));
        assert_eq!(holds(Path::new("/home"), Path::new("/home/user")), Some(2));
        assert_eq!(holds(Path::new("/ho"), Path::new("/home/user")), None);
        assert_eq!(holds(Path::new("/mnt/data"), Path::new("/mnt")), None);
    }

    /// OV170-356: first notices at the same moment save the time once and lose none.
    #[test]
    fn first_notices_at_once_all_save_the_time() {
        for round in 0..100 {
            let folder = tempfile::tempdir().unwrap();
            let root =
                cap_std::fs::Dir::open_ambient_dir(folder.path(), cap_std::ambient_authority())
                    .unwrap();
            let barrier = std::sync::Barrier::new(8);
            let due = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    scope.spawn(|| {
                        barrier.wait();
                        if notice_due(&root, 1_000_000) {
                            due.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    });
                }
            });
            assert!(due.into_inner() > 0, "round {round}");
            assert!(!notice_due(&root, 1_000_001), "round {round}");
        }
    }

    #[test]
    fn notices_wait_six_hours_between_sends() {
        let folder = tempfile::tempdir().unwrap();
        let root = cap_std::fs::Dir::open_ambient_dir(folder.path(), cap_std::ambient_authority())
            .unwrap();
        assert!(notice_due(&root, 1_000_000));
        assert!(!notice_due(&root, 1_000_000 + NOTICE_INTERVAL_SECONDS - 1));
        assert!(notice_due(&root, 1_000_000 + NOTICE_INTERVAL_SECONDS));
    }
}
