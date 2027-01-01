use std::fs;
use std::path::Path;

use serde_json::Value;
use xtask::package::package;

#[test]
fn the_main_package_pins_every_platform_package() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let programs = folder.path().join("programs");
    let platforms = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64", "win32-x64"];
    for platform in platforms {
        let name = if platform.starts_with("win32") { "hive.exe" } else { "hive" };
        fs::create_dir_all(programs.join(platform)).unwrap();
        fs::write(programs.join(platform).join(name), platform).unwrap();
    }
    let out = folder.path().join("npm");
    package(root, "1.2.3-test.4", &programs, &out).unwrap();

    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(out.join(name).join("package.json")).unwrap()).unwrap()
    };
    let main = read("aigent-hive");
    assert!(out.join("aigent-hive").join(main["bin"]["hive"].as_str().unwrap()).is_file());
    for platform in platforms {
        let manifest = read(platform);
        assert_eq!(
            main["optionalDependencies"][manifest["name"].as_str().unwrap()],
            "1.2.3-test.4"
        );
        assert_eq!(manifest["version"], "1.2.3-test.4");
        assert!(manifest["files"].to_string().contains("THIRD-PARTY.txt"));
        let notices = fs::read_to_string(out.join(platform).join("THIRD-PARTY.txt")).unwrap();
        for part in ["serde_json ", "clap ", "Permission is hereby granted", "Apache License"] {
            assert!(notices.contains(part), "{part}");
        }
    }
    assert!(package(root, "1.2.3-test.4", &programs, &out).is_err(), "never mixes two builds");
}

#[test]
fn a_missing_platform_stops_the_release() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let folder = tempfile::tempdir().unwrap();
    assert!(package(root, "1.0.0", folder.path(), &folder.path().join("npm")).is_err());
}
