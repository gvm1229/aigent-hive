---
schema_version: 1
pair_id: host-usage-directions
topic_slug: host-usage-directions
language: en
counterpart: ../ko/host-usage-directions.md
title: "Host Usage Directions"
summary: "One host sensor table sets accepted percentage direction, guarded windows and supported versions."
tags: [guard, sensor, usage]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:e440deda9f49a6c0b2b8b037598908ba69ff9af4f17702f9bff5f89e28f19db4"
  - "repo:crates/hive-cli/src/usage_control/antigravity.rs#sha256:208a00d24264856f10212ff56f2caf3dc67ee8a74e7462f44f50d81098065482"
  - "repo:crates/hive-cli/src/user_setup/setup_engine/host_windows.rs#sha256:abb4f33fd2f59b37dff1ccb65648442c64049fe381447a54fa3bbc0578048486"
  - "repo:crates/hive-core/src/preferences.rs#sha256:aabd15cf9067c3993397072cb9ff97d46d7fe60cb7cc9d23dad5d6dcf32c7d34"
links: [usage-guard-thresholds, usage-sensor-policy]
reviewed_revision: "git:9c19940d54e90822e384a95b9482071620324e98"
status: active
---

# Host Usage Directions

`HOST_USAGE_SENSORS` is the shared source for each host's native percentage direction, supported windows and sensor version range. Claude accepts used percentage; the CLI stores its inverse as remaining percentage. Codex and Antigravity accept remaining percentage. A host threshold update needs an existing `host_windows` entry and changes only selected guarded windows. Used thresholds below 50 require `--confirm`. Antigravity callback versions from 1.1.18 up to but excluding 3.0.0 are accepted, supporting both `five-hour` and `weekly` pools. Captured 1.2.17 and 1.5.21 callback fixtures are verified.
