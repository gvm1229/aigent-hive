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
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:6c05e322c1409b66c8a4c6b73fd2bc8acdf3270bd6b3aec72ddaa16975bcb0dc"
  - "repo:crates/hive-cli/src/usage_control/antigravity.rs#sha256:9aa9f910fb315eeb2b8fc7b26e3aba595819edb195fe30e0ba6ba0b353b8047c"
  - "repo:crates/hive-cli/src/user_setup/setup_engine/host_windows.rs#sha256:abb4f33fd2f59b37dff1ccb65648442c64049fe381447a54fa3bbc0578048486"
  - "repo:crates/hive-core/src/preferences.rs#sha256:19c1b433e0f823668550e5b6c9488b6721053c81d79b1bf1a422d53a818d362c"
links: [usage-guard-thresholds, usage-sensor-policy]
reviewed_revision: "git:9c19940d54e90822e384a95b9482071620324e98"
status: active
---

# Host Usage Directions

`HOST_USAGE_SENSORS` is the shared source for each host's native percentage direction, supported windows and sensor version range. Claude accepts used percentage; the CLI stores its inverse as remaining percentage. Codex and Antigravity accept remaining percentage. A host threshold update needs an existing `host_windows` entry and changes only selected guarded windows. Used thresholds below 50 require `--confirm`. Antigravity callback versions from 1.1.18 up to but excluding 3.0.0 are accepted, supporting both `five-hour` and `weekly` pools. Captured 1.2.17 and 1.5.21 callback fixtures are verified.
