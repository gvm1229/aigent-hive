//! What is still on the computer after a removal, and why (OV170-360).
//!
//! The JSON result and the text a person reads come from the same list. Only Hive's own folders
//! and the copies the host apps made of Hive's plugin are looked at. Those copies belong to the
//! apps, so removal names them and leaves them alone.
use std::fmt::Write as _;
use std::path::Path;

use serde_json::{json, Value};

/// Hive folders that hold the user's own material, and what a reinstall needs.
const KEPT: [&str; 7] = [
    ".hive/knowledge",
    ".hive/config",
    ".hive/history",
    ".hive/backups",
    ".hive/quarantine",
    ".hive/runtime/usage-monitor",
    "hive-backups",
];
/// Retained removal programs, one folder per removal.
pub(super) const HELPERS: &str = ".hive/maintenance/uninstall";
/// More files than any plugin copy has; the count stops there.
const MAX_FILES: u64 = 20_000;

/// Files and bytes under a folder. Links are not followed.
fn measure(folder: &Path, files: &mut u64, bytes: &mut u64) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if *files >= MAX_FILES {
            return;
        }
        if kind.is_dir() {
            measure(&entry.path(), files, bytes);
        } else if kind.is_file() {
            *files += 1;
            *bytes += entry.metadata().map_or(0, |metadata| metadata.len());
        }
    }
}

/// Whether Claude Code marked every version folder in the cache as one it no longer uses.
fn orphaned(cache: &Path) -> bool {
    let versions = std::fs::read_dir(cache.join("aigent-hive"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    !versions.is_empty()
        && versions
            .iter()
            .all(|version| version.join(".orphaned_at").is_file())
}

fn item(kind: &str, paths: &[&str], size: Option<(u64, u64)>, text: [&str; 3]) -> Value {
    let [what, why, ends] = text;
    json!({"kind": kind, "paths": paths, "files": size.map(|size| size.0),
        "bytes": size.map(|size| size.1), "what": what, "why": why, "goes_away": ends})
}

fn measured(user_root: &Path, relative: &str) -> Option<(u64, u64)> {
    let (mut files, mut bytes) = (0, 0);
    measure(&user_root.join(relative), &mut files, &mut bytes);
    (files > 0).then_some((files, bytes))
}

/// Lists what is left. `program` is a program file nobody could prove to be Hive's to remove.
pub(super) fn list(user_root: &Path, program: Option<&str>, ko: bool) -> Vec<Value> {
    let mut items = host_copies(user_root, ko);
    items.extend(hive_files(user_root, program, ko));
    items
}

/// The copies of Hive's plugin that belong to the host apps.
fn host_copies(user_root: &Path, ko: bool) -> Vec<Value> {
    let mut items = Vec::new();
    let claude = ".claude/plugins/cache/aigent-hive";
    if let Some(size) = measured(user_root, claude) {
        let text = match (ko, orphaned(&user_root.join(claude))) {
            (true, true) => [
                "Claude Code가 만든 옛 Hive 플러그인 사본",
                "Claude Code의 파일이라 Hive가 지우지 않습니다. Claude Code가 더 쓰지 않는다고 표시한 사본입니다.",
                "Claude Code가 14일 뒤 스스로 지웁니다. 다른 플러그인이 하나도 없으면 다음 플러그인을 설치할 때까지 남습니다.",
            ],
            (true, false) => [
                "Claude Code가 만든 Hive 플러그인 사본",
                "Claude Code의 파일이라 Hive가 지우지 않습니다.",
                "등록은 풀렸습니다. 언제 지우는지는 Claude Code가 정합니다.",
            ],
            (false, true) => [
                "Old copy of the Hive plugin made by Claude Code",
                "It belongs to Claude Code, so Hive does not delete it. Claude Code marked it as no longer used.",
                "Claude Code deletes it after 14 days. If no other plugin is installed, it stays until you install one.",
            ],
            (false, false) => [
                "Copy of the Hive plugin made by Claude Code",
                "It belongs to Claude Code, so Hive does not delete it.",
                "It is no longer registered. Claude Code decides when to delete it.",
            ],
        };
        items.push(item("host-plugin-copy", &[claude], Some(size), text));
    }
    for (host, path) in [
        ("Codex", ".codex/plugins/cache/aigent-hive"),
        ("Antigravity", ".gemini/config/plugins/aigent-hive"),
    ] {
        let Some(size) = measured(user_root, path) else {
            continue;
        };
        let text = if ko {
            [
                format!("{host}가 만든 Hive 플러그인 사본"),
                format!("{host}의 파일이라 Hive가 지우지 않습니다."),
                format!("등록은 풀렸습니다. 언제 지우는지는 {host}가 정합니다."),
            ]
        } else {
            [
                format!("Copy of the Hive plugin made by {host}"),
                format!("It belongs to {host}, so Hive does not delete it."),
                format!("It is no longer registered. {host} decides when to delete it."),
            ]
        };
        let text = [text[0].as_str(), text[1].as_str(), text[2].as_str()];
        items.push(item("host-plugin-copy", &[path], Some(size), text));
    }
    items
}

/// What Hive itself leaves.
fn hive_files(user_root: &Path, program: Option<&str>, ko: bool) -> Vec<Value> {
    let mut items = Vec::new();
    if let Some(size) = measured(user_root, HELPERS) {
        let text = if ko {
            [
                "제거를 마무리하는 Hive 프로그램 사본",
                "실행 중인 프로그램 대신 마지막 단계를 끝내고, 결과를 다시 확인하거나 이어서 제거할 때 씁니다.",
                "자동으로 지워지지 않습니다. 제거가 끝난 뒤에는 이 폴더를 지워도 됩니다.",
            ]
        } else {
            [
                "Copy of the Hive program that finishes the removal",
                "It runs the last step in place of the program in use, and checks or resumes the removal later.",
                "It is not deleted automatically. Once the removal has finished, this folder can be deleted.",
            ]
        };
        items.push(item("removal-program", &[HELPERS], Some(size), text));
    }
    if let Some(program) = program {
        let text = if ko {
            [
                "Hive 프로그램",
                "npm이나 Hive 설치 프로그램으로 설치했는지 확인하지 못해 지우지 않았습니다.",
                "설치할 때 쓴 방법으로 지워야 합니다.",
            ]
        } else {
            [
                "The Hive program",
                "Hive could not confirm that npm or its own installer put it there, so it was not deleted.",
                "It has to be removed the way it was installed.",
            ]
        };
        items.push(item("program", &[program], None, text));
    }
    let kept = KEPT
        .into_iter()
        .filter(|path| user_root.join(path).exists())
        .collect::<Vec<_>>();
    if !kept.is_empty() {
        let text = if ko {
            [
                "지식, 설정, 기록, 백업",
                "사용자의 자료입니다. 다시 설치하면 이어서 씁니다.",
                "직접 지울 때까지 남습니다.",
            ]
        } else {
            [
                "Knowledge, settings, history and backups",
                "They are your material. A new installation uses them again.",
                "They stay until you delete them.",
            ]
        };
        items.push(item("user-data", &kept, None, text));
    }
    items
}

/// The list as a person reads it: every fact of the JSON result.
pub(crate) fn lines(data: &Value, ko: bool) -> String {
    let items = data["remaining"].as_array().map_or(&[][..], Vec::as_slice);
    if items.is_empty() {
        return String::new();
    }
    let mut text = if ko {
        "\n남은 항목:"
    } else {
        "\nStill there:"
    }
    .to_owned();
    for item in items {
        let field = |name: &str| item[name].as_str().unwrap_or_default();
        let paths = item["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let size = item["files"].as_u64().map_or_else(String::new, |files| {
            let tenths = item["bytes"].as_u64().unwrap_or(0).div_ceil(100_000);
            let size = format!("{}.{} MB", tenths / 10, tenths % 10);
            if ko {
                format!(" (파일 {files}개, {size})")
            } else {
                let noun = if files == 1 { "file" } else { "files" };
                format!(" ({files} {noun}, {size})")
            }
        });
        write!(
            text,
            "\n- {}: {paths}{size}. {} {}",
            field("what"),
            field("why"),
            field("goes_away")
        )
        .expect("formatting a String");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn every_leftover_is_named_with_its_place_reason_and_end() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(list(root.path(), None, true), Vec::<Value>::new());
        assert_eq!(lines(&json!({"remaining": []}), true), "");
        let version = root
            .path()
            .join(".claude/plugins/cache/aigent-hive/aigent-hive/0.17.0");
        for (path, bytes) in [
            (version.join("skills/a.md"), 10),
            (version.join(".orphaned_at"), 1),
            (root.path().join(HELPERS).join("id/hive.exe"), 52_000_000),
            (root.path().join(".hive/knowledge/a.md"), 1),
            (root.path().join(".codex/plugins/cache/aigent-hive/a.md"), 1),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::File::create(path).unwrap().set_len(bytes).unwrap();
        }
        for (ko, expected) in [
            (true, ["파일 2개", "14일", "52.0 MB", "지워도", "직접 지울"]),
            (
                false,
                [
                    "2 files",
                    "14 days",
                    "52.0 MB",
                    "can be deleted",
                    "you delete",
                ],
            ),
        ] {
            let data = json!({"remaining": list(root.path(), Some("C:/hive.exe"), ko)});
            let text = lines(&data, ko);
            for item in data["remaining"].as_array().unwrap() {
                for field in ["what", "why", "goes_away"] {
                    assert!(text.contains(item[field].as_str().unwrap()), "{text}");
                }
                for path in item["paths"].as_array().unwrap() {
                    assert!(text.contains(path.as_str().unwrap()), "{text}");
                }
            }
            for part in expected {
                assert!(text.contains(part), "{part}: {text}");
            }
        }
        // A copy Claude Code still uses gets no promise about its end.
        fs::remove_file(version.join(".orphaned_at")).unwrap();
        let data = json!({"remaining": list(root.path(), None, false)});
        assert!(!lines(&data, false).contains("14 days"));
    }
}
