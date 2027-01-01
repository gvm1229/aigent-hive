//! Lays out the npm packages: one per platform with the program, and one that picks among them.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::licences::third_party;

const NOTICES: &str = "THIRD-PARTY.txt";

/// npm's name, then the `os` and `cpu` npm matches against.
const PLATFORMS: [(&str, &str, &str); 5] = [
    ("darwin-arm64", "darwin", "arm64"),
    ("darwin-x64", "darwin", "x64"),
    ("linux-arm64", "linux", "arm64"),
    ("linux-x64", "linux", "x64"),
    ("win32-x64", "win32", "x64"),
];

const LAUNCHER: &str = r#"#!/usr/bin/env node
"use strict";
const { spawnSync } = require("node:child_process");
const platform = `${process.platform}-${process.arch}`;
const file = process.platform === "win32" ? "hive.exe" : "hive";
let program;
try {
  program = require.resolve(`@aigent-hive/${platform}/bin/${file}`);
} catch {
  console.error(`hive: no program for ${platform}. Reinstall without --omit=optional.`);
  process.exit(1);
}
const result = spawnSync(program, process.argv.slice(2), { stdio: "inherit" });
if (result.error) console.error(`hive: ${result.error.message}`);
process.exit(result.status ?? 1);
"#;

/// Reads `<programs>/<platform>/hive[.exe]` and writes npm package folders to `out`.
pub fn package(root: &Path, version: &str, programs: &Path, out: &Path) -> Result<(), String> {
    if out.exists() {
        return Err(format!("{} already exists", out.display()));
    }
    let licences = third_party(root)?;
    let mut optional = Map::new();
    for (platform, os, cpu) in PLATFORMS {
        let file = if os == "win32" { "hive.exe" } else { "hive" };
        let folder = out.join(platform);
        let program = folder.join("bin").join(file);
        make(&folder.join("bin"))?;
        copy(&programs.join(platform).join(file), &program)?;
        executable(&program)?;
        fs::write(folder.join(NOTICES), &licences).map_err(|e| e.to_string())?;
        let name = format!("@aigent-hive/{platform}");
        optional.insert(name.clone(), json!(version));
        let text = "The Aigent Hive program for one platform. Install `aigent-hive` instead.";
        finish(
            root,
            &folder,
            manifest(
                &name,
                version,
                text,
                json!({"os": [os], "cpu": [cpu], "files": ["bin", NOTICES]}),
            ),
        )?;
    }
    let folder = out.join("aigent-hive");
    make(&folder.join("bin"))?;
    let launcher = folder.join("bin/hive.cjs");
    fs::write(&launcher, LAUNCHER).map_err(|e| e.to_string())?;
    executable(&launcher)?;
    copy(&root.join("README.md"), &folder.join("README.md"))?;
    let extra = json!({
        "bin": {"hive": "bin/hive.cjs"},
        "engines": {"node": ">=18"},
        "optionalDependencies": optional,
    });
    let text = "A small harness for Claude Code, Codex and Antigravity";
    finish(root, &folder, manifest("aigent-hive", version, text, extra))
}

fn manifest(name: &str, version: &str, description: &str, extra: Value) -> Value {
    let mut fields = json!({
        "name": name,
        "version": version,
        "description": description,
        "license": "Apache-2.0",
        "repository": {"type": "git", "url": "git+https://github.com/gvm1229/aigent-hive.git"},
        "files": ["bin"],
    });
    let extra = extra.as_object().expect("extra fields are an object").clone();
    fields.as_object_mut().expect("the manifest is an object").extend(extra);
    fields
}

fn finish(root: &Path, folder: &Path, manifest: Value) -> Result<(), String> {
    copy(&root.join("LICENSE"), &folder.join("LICENSE"))?;
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    fs::write(folder.join("package.json"), text + "\n").map_err(|e| e.to_string())
}

fn make(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fs::copy(from, to).map(|_| ()).map_err(|e| format!("{}: {e}", from.display()))
}

/// npm keeps the file mode, and build artifacts lose it on the way.
#[cfg(unix)]
fn executable(file: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn executable(_: &Path) -> Result<(), String> {
    Ok(())
}
