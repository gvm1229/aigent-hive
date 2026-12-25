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
  - "repo:crates/hive-cli/src/usage_control.rs#fn:native_usage_direction#sha256:06f829d626d1c7f580afda93a1f4dfeacfe7ca409b701c950c32a58c56bef3ac"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:parse_host_threshold#sha256:59d8f026e964173f1923e8ded6e8ed563a624ac01128c9f9dac37815995219b4"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:set_host_threshold#sha256:1917914bf14c7a3b540f99f901be842cb753c56189b49f2e3b29dfd672e84e33"
  - "repo:crates/hive-cli/src/usage_control/antigravity.rs#sha256:d7a184975588a7920d2a39fa9e63d9f51ce7a73d2b95ed765deb2b7db75b9e62"
  - "repo:crates/hive-cli/src/user_setup/setup_engine/host_windows.rs#sha256:49eb9af81a8d853678bc58dd0de89790c5deb26212d945a6f8ead4963b1b8dee"
  - "repo:crates/hive-core/src/preferences.rs#sha256:2d1fea50fb62354572463b22618bbb6b568fe94b0eadb5d5e8d411b68a7d3894"
links: [usage-sensor-policy, usage-thresholds]
reviewed_revision: "git:9c19940d54e90822e384a95b9482071620324e98"
status: active
---

# Host Usage Directions

`HOST_USAGE_SENSORS` is the shared source for each host's native percentage direction, supported windows and sensor version range. Claude accepts used percentage; the CLI stores its inverse as remaining percentage. Codex and Antigravity accept remaining percentage. A host threshold update needs an existing `host_windows` entry and changes only selected guarded windows. Used thresholds below 50 require `--confirm`. Antigravity callback versions from 1.1.18 up to but excluding 3.0.0 are accepted, supporting both `five-hour` and `weekly` pools. Captured 1.2.17 and 1.5.21 callback fixtures are verified.
