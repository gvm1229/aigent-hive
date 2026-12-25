---
schema_version: 1
pair_id: automatic-user-projection-refresh
topic_slug: automatic-user-projection-refresh
language: en
counterpart: ../ko/automatic-user-projection-refresh.md
title: "Automatic User Projection Refresh"
summary: "The 0.9.5 direct update validates the mode-specific user-install action and records the public update version transition."
tags: [installation, migration, projection, update]
aliases: ["Post-update projection refresh"]
sources:
  - "repo:crates/hive-cli/src/update_activation.rs#sha256:05c3744e3dafd9a4272788c1435d4eed5e6c442ad6de63e6b96a3cb92f1cba13"
  - "repo:crates/hive-cli/src/user_install.rs#fn:action_name#sha256:b378be099151ced7ba6b8cc78545a863ee05474eda3e577ebaa736e8c9d9fd23"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:8ea3734d8023e1a6ac380d6bac05db98dfad6326ddc3bcfd21282fa53fc1e173"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:projection_base_files#sha256:d8088a371352cd817eaba15ca19abdfc0cdb7c0f2dc277b0dd9f3f86a976bd31"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_projection#sha256:c5250124e1e786e069cea6aced77b35d26739c848abf8e365570d480708c6353"
  - "repo:docs/research/usage-upgrade-0.13.1.md#sha256:34eef7d725766ab1de07923d443623df1dd10b4e681950db813488249db2ace4"
  - "repo:scripts/accept-public-hive.py#sha256:a7673f78fdd0493b8bdf13181dc95ccd1f956c37f1ca43204504838350e53578"
links: [interactive-binary-update, multi-host-user-install, projection-upgrade-purge]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Automatic User Projection Refresh

Existing authenticated hosts use `update --apply` and require `UpdateHiveUser`; empty installations bootstrap through `install --apply` and `InstallHiveUser`. Both validate with `ValidateHiveUser`. Public `test.14 → test.15` on M2 macOS recorded the version transition, setup, installation, validation, update check, update and final validation. The 0.13.1 updater also replaces an opted-in monitor through the new user-update executable; it preserves choice/history and reports an incomplete transition as failure.

Public 0.13.0 selected-Skill profiles authenticate complete known families; unselected Skills are optional. Settings, knowledge and history remain intact. Windows monitor handoff waits for the old reader before state conversion.
