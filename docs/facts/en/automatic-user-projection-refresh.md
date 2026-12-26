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
  - "repo:crates/hive-cli/src/update_activation.rs#sha256:3ac22785c2b663de39622483880ce136c1b3a65486bd5872b3d5deb3d4175664"
  - "repo:crates/hive-cli/src/user_install.rs#fn:action_name#sha256:b378be099151ced7ba6b8cc78545a863ee05474eda3e577ebaa736e8c9d9fd23"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:d3725cff994b08241a3d6c1363bf39be3a893e94eacf5e3c1f81cad5b3b325c3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:projection_base_files#sha256:80ad9aa3e7ef1f48219b47dca2d1145cb9671767ec3e9b2e8871932ccf229792"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_projection#sha256:c5250124e1e786e069cea6aced77b35d26739c848abf8e365570d480708c6353"
  - "repo:docs/research/usage-upgrade-0.13.1.md#sha256:34eef7d725766ab1de07923d443623df1dd10b4e681950db813488249db2ace4"
  - "repo:scripts/accept-public-hive.py#sha256:a7673f78fdd0493b8bdf13181dc95ccd1f956c37f1ca43204504838350e53578"
links: [interactive-binary-update, multi-host-user-install, projection-upgrade-purge]
reviewed_revision: "git:f9a891655ff47acbdc14aff7f8577a9b28217c7e"
status: active
---

# Automatic User Projection Refresh

Existing authenticated hosts use `update --apply` and require `UpdateHiveUser`; empty installations bootstrap through `install --apply` and `InstallHiveUser`. Both validate with `ValidateHiveUser`. Public `test.14 → test.15` on M2 macOS recorded the version transition, setup, installation, update and final validation. Since 0.13.1 the new user-update executable also replaces an opted-in monitor and preserves choice/history. Since 0.17.0 a monitor that stays off gives a notice, not a failed update.

Public 0.13.0 selected-Skill profiles authenticate complete known families; unselected Skills are optional. Settings, knowledge and history remain intact. Windows monitor handoff waits for the old reader before state conversion.
