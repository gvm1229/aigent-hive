//! OV170-361: a file of the user in the knowledge folders never stops an install, for any host.
//! It keeps its bytes and its place, unless Hive needs exactly that place.
use super::*;

const NOTE: &str = ".hive/knowledge/Wiki/my-note.md";

fn apply(home: &Path, host: UserHost) -> Result<ActionResult, InstallError> {
    let arguments = args(home, host, UserMode::Apply);
    if host == UserHost::Antigravity {
        execute(
            UserOperation::Install,
            &arguments,
            &AntigravityRunner::new(home),
        )
    } else {
        let runner = StatefulHostRunner::new(home, HostSabotage::None);
        execute(UserOperation::Install, &arguments, &runner)
    }
}

fn home_for(host: UserHost) -> tempfile::TempDir {
    let temporary = tempdir().expect("tempdir");
    write_operational_setup(temporary.path(), &[host.as_str()]);
    temporary
}

#[test]
fn a_user_note_stops_no_install_on_any_host() {
    let notes: [&[u8]; 4] = [
        b"# My note\n",
        b"",
        b"---\nid: [a\n---\n",
        b"\xb3\xbb\x00\xff",
    ];
    for host in EVERY_HOST {
        for bytes in notes {
            let temporary = home_for(host);
            let home = temporary.path();
            let note = home.join(NOTE);
            fs::create_dir_all(note.parent().unwrap()).unwrap();
            fs::write(&note, bytes).unwrap();
            let _ = hive_wiki::left_out::take_left_out_notes();
            let mut result = apply(home, host)
                .unwrap_or_else(|error| panic!("{host:?} {bytes:?}: {}", error.message()));
            assert_eq!(fs::read(&note).unwrap(), bytes, "{host:?}");
            assert_eq!(result.next_action, None, "{host:?}: nothing to do");
            assert!(home
                .join(hive_wiki::shared::SHARED_INDEX_RELATIVE)
                .is_file());
            knowledge_files::attach(true, &mut result);
            assert!(result.message.contains(NOTE), "{}", result.message);
            let notes = &result.data.as_ref().unwrap()["left_out_notes"];
            assert_eq!(notes["count"], 1, "{notes}");
            assert_eq!(notes["files"][0]["path"], NOTE);
        }
    }
}

#[test]
fn an_item_in_the_place_of_a_hive_file_moves_unchanged() {
    for host in EVERY_HOST {
        for blocked in [
            ".hive/knowledge/Wiki/index.md",
            ".hive/knowledge/Raw/README.md",
            ".hive/knowledge/Schema",
            ".hive/knowledge/Wiki",
            ".hive/knowledge/Claims",
            ".hive/knowledge",
        ] {
            let label = format!("{host:?} {blocked}");
            let temporary = home_for(host);
            let home = temporary.path();
            let item = home.join(blocked);
            fs::create_dir_all(item.parent().unwrap()).unwrap();
            // A folder in the place of a file, and a file in the place of a folder.
            let inside = if Path::new(blocked).extension().is_some() {
                fs::create_dir(&item).unwrap();
                "/inside.txt"
            } else {
                ""
            };
            fs::write(home.join(format!("{blocked}{inside}")), b"mine").unwrap();
            let _ = hive_wiki::left_out::take_left_out_notes();
            let root = open_user_root(home).expect("root");
            user_edits::settle(home, &root).unwrap_or_else(|error| panic!("{label}: {error}"));
            apply(home, host).unwrap_or_else(|error| panic!("{label}: {}", error.message()));
            let moved = hive_wiki::left_out::take_left_out_notes();
            assert_eq!(moved.len(), 1, "{label}: {moved:?}");
            assert_eq!(moved[0].path, blocked, "{label}");
            let kept = moved[0].moved_to.as_deref().expect("moved");
            assert!(kept.starts_with(hive_wiki::left_out::KEPT_RELATIVE));
            assert_eq!(
                fs::read(home.join(format!("{kept}{inside}"))).unwrap(),
                b"mine",
                "{label}"
            );
            assert!(home.join(".hive/knowledge/Wiki/index.md").is_file());
        }
    }
}

/// While the wiki is off, Hive needs no place in the knowledge folder and moves nothing.
#[test]
fn nothing_moves_while_the_wiki_is_off() {
    let temporary = home_for(UserHost::Claude);
    let home = temporary.path();
    let setup = home.join(".hive/config/user-setup.yml");
    let text = fs::read_to_string(&setup).unwrap();
    let off = text.replacen("enabled: true", "enabled: false", 1);
    assert_ne!(text, off);
    fs::write(&setup, off).unwrap();
    fs::write(home.join(".hive/knowledge"), b"mine").unwrap();
    let root = open_user_root(home).expect("root");
    user_edits::settle(home, &root).expect("settle");
    assert_eq!(fs::read(home.join(".hive/knowledge")).unwrap(), b"mine");
}
