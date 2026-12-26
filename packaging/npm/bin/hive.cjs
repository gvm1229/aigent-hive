#!/usr/bin/env node
"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

const packages = Object.freeze({
  "darwin-arm64": "@aigent-hive/darwin-arm64",
  "darwin-x64": "@aigent-hive/darwin-x64",
  "linux-arm64": "@aigent-hive/linux-arm64",
  "linux-x64": "@aigent-hive/linux-x64",
  "win32-x64": "@aigent-hive/win32-x64",
});

const platformKey = `${process.platform}-${process.arch}`;
const packageName = packages[platformKey];
if (!packageName) {
  process.stderr.write(
    `aigent-hive does not support ${process.platform}/${process.arch}\n`,
  );
  process.exit(4);
}

// `hive update` writes this note beside the packages while npm replaces them (OV170-363,
// crates/hive-cli/src/update_activation/turn.rs).
const updateNote = path.resolve(__dirname, "..", "..", ".aigent-hive-update.json");
const UPDATE_WAIT = 60_000;
// `npm install -g` started by hand and older versions leave no note.
const OTHER_WAIT = 5_000;
// EX_TEMPFAIL: nothing ran, and the same command works in a moment.
const TRY_AGAIN = 75;

function updating() {
  let processId;
  try {
    processId = JSON.parse(fs.readFileSync(updateNote, "utf8")).process_id;
  } catch {
    return false;
  }
  if (!Number.isInteger(processId) || processId <= 0) {
    return false;
  }
  try {
    process.kill(processId, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
}

// Starts the native program. `missing` or `error`: it did not start, so it is safe to try again.
function start() {
  let manifest;
  try {
    manifest = require.resolve(`${packageName}/package.json`);
  } catch {
    return { missing: true };
  }
  const executable = path.join(
    path.dirname(manifest),
    "bin",
    process.platform === "win32" ? "hive.exe" : "hive",
  );
  return spawnSync(executable, process.argv.slice(2), {
    stdio: "inherit",
    windowsHide: true,
  });
}

const started = Date.now();
let result = start();
let updated = false;
while (result.missing || result.error) {
  updated = updating();
  if (Date.now() - started >= (updated ? UPDATE_WAIT : OTHER_WAIT)) {
    break;
  }
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
  result = start();
}
if (updated && (result.missing || result.error)) {
  process.stderr.write(
    "aigent-hive is being updated by another `hive update`; run this command again in a moment\n",
  );
  process.exit(TRY_AGAIN);
}
if (result.missing) {
  process.stderr.write(
    `the native ${packageName} package is missing; reinstall aigent-hive\n`,
  );
  process.exit(5);
}
if (result.error) {
  process.stderr.write(`failed to start the native hive binary: ${result.error.message}\n`);
  process.exit(5);
}
if (result.signal) {
  process.stderr.write(`the native hive binary stopped on signal ${result.signal}\n`);
  process.exit(1);
}
process.exit(result.status ?? 1);
