---
schema_version: 1
pair_id: upgrade-usage-v0101
topic_slug: upgrade-usage-v0101
language: en
counterpart: ../ko/upgrade-usage-v0101.md
title: "Harness Upgrade and Usage Policy Repair in 0.10.1"
summary: "0.10.1 authenticates historical project state before migration and rechecks changed usage thresholds without disabling the guard."
tags: [migration, project-upgrade, usage, v0-10-1]
aliases: ["0.10.1 upgrade repair"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:fd2f79e9cf8da05b7334c18a43270037aaf9b361de01577c3fa78b4a3dadbe69"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:ecad8e40e1f1d5971e2660bf3b5030b50259b5ca2e19cf35aa4525c859a47953"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:e40a9017759beee3030f2d5174e310b9116f73a328a8907ec537873a70a3fd3e"
  - "repo:crates/hive-projection/src/lib.rs#sha256:01111aab85042b1b1e0d86a60347c087834dd449b3c176c3fb40a193b088aa67"
  - "repo:crates/hive-render/src/lib.rs#sha256:fa47d8f3c0de333f8cfc43bf4552b61a9dd77966daf3962bdc8565c263ba59c8"
  - "repo:docs/guides/installed-usage-guard.md#sha256:df936efdba635a3c0bd6d6d3f095d9997f0e67e2fda5e539585ebbad800db0b0"
  - "repo:docs/releases/0.10.3.md#sha256:94a75051e50352ff04de8e649b8382db81ee5b6b2ea95276203bdddeedcc2ea8"
  - "repo:harness/project-bases/registry.yml#sha256:6e9425b04b25538acca9e51671d3218789a5d42a44c89a79d9e97c69f06246d3"
links: [historical-project-base-coverage, installed-usage-guard, skill-retirement-migration, usage-guard-thresholds]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Harness Upgrade and Usage Policy Repair in 0.10.1

- Project upgrade: authenticate historical full base, migrate state, then render current output.
- Skill selection: allow declared lifecycle merges; reject duplicates, unknown ids, and tamper.
- `0.9.5`: `iterative-execution|ralph-loop` becomes one `verified-workflow`.
- Registry: exact project/user digests and generated published-prerelease overlay chains, including frozen `v0.10.0` release bytes.
- Usage halt: bind the effective policy digest and recheck a changed threshold in the same session.
- Recheck: remove the exact old halt on allow; replace it on limited or unknown; no guard disable.
- The old same-process recovery limit was superseded by 0.10.3 remeasurement; 0.11.0 reset acknowledgement is separate.
