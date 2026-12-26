//! OV170-344: whatever sits in Hive's plugin folder, an update finishes for every host, nothing
//! that was there is lost, and an earlier edit of the user stays in place.
use super::*;

const EARLIER_EDIT: &str = "skills/user-setup/SKILL.md";

/// Moved-aside files, by content.
fn quarantined(home: &Path) -> Vec<Vec<u8>> {
    let mut pending = vec![home.join(".hive/quarantine")];
    let mut found = Vec::new();
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let kind = entry.file_type().expect("kind");
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() && entry.metadata().expect("size").len() < 1024 {
                found.push(fs::read(entry.path()).expect("moved file"));
            } else if kind.is_file() {
                // The huge file is there; its content is not read.
                found.push(Vec::new());
            }
        }
    }
    found
}

/// Updates a 0.16.1 home whose hosts were damaged by `damage`, twice.
/// `note` is what was moved aside, if anything. With `loaded`, Antigravity has its own copy.
fn update_after(label: &str, loaded: bool, note: Option<&[u8]>, damage: impl Fn(&Path, UserHost)) {
    let clean = installed_0_16_1_everywhere();
    update_every_host(clean.path());
    let temporary = installed_0_16_1_everywhere();
    let home = temporary.path();
    let file = |host, relative: &str| home.join(plugin_file(host, relative));
    if loaded {
        AntigravityRunner::copy_tree(
            &home.join(ANTIGRAVITY_SOURCE_RELATIVE),
            &home.join(ANTIGRAVITY_STAGE_RELATIVE),
        );
    }
    let edits = EVERY_HOST.map(|host| append(&file(host, EARLIER_EDIT), "my line"));
    let root = open_user_root(home).expect("root");
    user_edits::settle(home, &root).expect("the earlier edit is listed");
    for host in EVERY_HOST {
        damage(home, host);
    }

    let settled = user_edits::settle(home, &root)
        .unwrap_or_else(|error| panic!("{label}: the damage stopped the update: {error}"));
    let moved = settled
        .recovered
        .iter()
        .filter(|entry| matches!(entry, record_recovery::Recovered::PluginFolder(_)))
        .count();
    assert_eq!(moved > 0, note.is_some(), "{label}");
    if let Some(note) = note {
        assert!(quarantined(home).contains(&note.to_vec()), "{label}");
        let text = record_recovery::sentence(&settled.recovered, true);
        assert!(text.contains(".hive/quarantine/"), "{label}: {text}");
    }
    for _ in 0..2 {
        update_every_host(home);
        for (host, edited) in EVERY_HOST.into_iter().zip(&edits) {
            let expected = fs::read(clean.path().join(plugin_file(host, PRODUCT_UPDATE)));
            assert_eq!(
                fs::read(file(host, PRODUCT_UPDATE)).expect("Skill"),
                expected.expect("clean Skill"),
                "{label} {host:?}"
            );
            assert_eq!(
                &fs::read(file(host, EARLIER_EDIT)).expect("edited Skill"),
                edited,
                "{label} {host:?}: the earlier edit is gone"
            );
        }
        let again = user_edits::settle(home, &root).expect("settle again");
        assert!(again.recovered.is_empty(), "{label}: settled once");
    }
}

fn folder_with_a_note(path: &Path) {
    fs::create_dir(path).expect("folder");
    fs::write(path.join("note.txt"), b"mine").expect("note");
}

#[test]
fn a_folder_in_the_place_of_a_file_never_stops_the_update() {
    update_after("Skill", true, Some(b"mine"), |home, host| {
        let path = home.join(plugin_file(host, PRODUCT_UPDATE));
        fs::remove_file(&path).expect("remove");
        folder_with_a_note(&path);
    });
}

#[test]
fn a_file_in_the_place_of_a_folder_never_stops_the_update() {
    for (place, loaded) in [("skills", true), ("", true), ("", false)] {
        update_after("folder", loaded, Some(b"mine"), |home, host| {
            let path = home.join(plugin_file(host, place));
            let path = path.components().collect::<PathBuf>();
            fs::remove_dir_all(&path).expect("remove");
            fs::write(&path, b"mine").expect("file");
        });
    }
}

#[test]
fn a_file_in_the_place_of_every_plugin_folder_never_stops_the_update() {
    update_after("all", false, Some(b"mine"), |home, host| {
        if host == UserHost::Antigravity {
            let path = home.join(".hive/marketplaces");
            fs::remove_dir_all(&path).expect("remove");
            fs::write(&path, b"mine").expect("file");
        }
    });
}

#[test]
fn a_deleted_plugin_folder_is_installed_again_without_any_copy() {
    update_after("deleted", false, None, |home, host| {
        // Every edited file stays: deleting an edited file ends the edit.
        let skills = home.join(plugin_file(host, "skills"));
        for entry in fs::read_dir(home.join(plugin_file(host, ""))).expect("plugin") {
            let path = entry.expect("entry").path();
            if path.is_file() {
                fs::remove_file(&path).expect("remove");
            } else if path != skills {
                fs::remove_dir_all(&path).expect("remove");
            }
        }
    });
}

#[test]
fn a_huge_file_never_stops_the_update() {
    update_after("huge", true, Some(b""), |home, host| {
        let path = home.join(plugin_file(host, PRODUCT_UPDATE));
        let file = fs::File::create(&path).expect("huge file");
        file.set_len(MAX_USER_FILE_BYTES + 1).expect("size");
    });
}

#[cfg(unix)]
#[test]
fn a_link_never_stops_the_update_and_its_target_stays() {
    let outside = tempdir().expect("outside");
    fs::write(outside.path().join("SKILL.md"), b"target").expect("target");
    update_after("link", true, Some(b"mine"), |home, host| {
        let path = home.join(plugin_file(host, PRODUCT_UPDATE));
        fs::remove_file(&path).expect("remove");
        std::os::unix::fs::symlink(outside.path().join("SKILL.md"), &path).expect("link");
        let folder = home.join(plugin_file(host, "bin"));
        let _ = fs::remove_dir_all(&folder);
        fs::write(&folder, b"mine").expect("file");
    });
    assert_eq!(
        fs::read(outside.path().join("SKILL.md")).expect("target"),
        b"target"
    );
}

/// The host could not load these, so Hive's Skill comes back and the old bytes stay listed.
#[test]
fn a_skill_that_is_no_text_any_more_is_replaced_and_kept_in_the_backup() {
    for content in [b"{{{ damaged \x00\xff".as_slice(), b"", &[0; 32]] {
        update_after("content", true, None, |home, host| {
            fs::write(home.join(plugin_file(host, PRODUCT_UPDATE)), content).expect("damage");
        });
    }
}
