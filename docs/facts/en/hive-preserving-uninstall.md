---
schema_version: 1
pair_id: hive-preserving-uninstall
topic_slug: hive-preserving-uninstall
language: en
counterpart: ../ko/hive-preserving-uninstall.md
title: "Hive Preserving Uninstall"
summary: "Confirmed removal stops the owned monitor and preserves settings, knowledge, registrations and history."
tags: [bootstrap, onboarding, preservation, uninstall]
aliases: ["clean reinstall", "hive uninstall"]
sources:
  - "repo:crates/hive-cli/src/user_install.rs#fn:execute_uninstall_after_checks#sha256:b00de7fa67a80cc77018762f9c7f9a0c8c3ab6edb4655b4e1219a4f783f15b32"
  - "repo:crates/hive-cli/src/user_install.rs#fn:parse_uninstall#sha256:8f83be04280729cc0b6b433922e67daf1abf71e22e153e89f8b90706d7738eb1"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:uninstall_projection_paths#sha256:3179d36c50f020837f7da3f0c49a6b485af42dac0542c9df2802d374af781d9e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:verified_uninstall_projection_paths#sha256:c7254539b7d2c0a6963aca0ebd162c154b7454777d2fbf102a77f6a29734a6ac"
  - "repo:docs/archive/plans/cli-uninstall-0.14.0.md#sha256:2aff21e4cbebc76df071534d81e4567bfb78b6d22787ce987a119419d48bddd1"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:38b61ed35a07f2b2eb3d48bd4ea3e81375b70eb0687d020c1289506b17061895"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:c0bef8122a52745038e9f3ee77139afa94c7083ae49e6f6eb2287ae1cfe80513"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:9ccb68942d899f4527d47090487b537934406b58980af98b962d3deb24404a40"
links: [global-onboarding, knowledge-preservation, release-verification]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Hive Preserving Uninstall

0.14.0 previews and confirms removal, stops the owned monitor first and preserves knowledge, preferences, project registrations, history and foreign bytes. Unknown ownership stays pending. Isolated OS removal and Windows Codex/monitor recovery passed; public14 artifacts remain separate.

From 0.17.0, files the user added to an app's Hive plugin copy (Codex, Claude Code) are saved
under `.hive/backups/user-edits/` before the app drops that copy, and the result names them.

Earlier cleanup scope and test.19 Mac findings (44 empty agents leaves and an empty transaction folder), their exact fixture and 0.9.1 Windows zero-leftover evidence remain in [UOS-021–022](../../archive/plans/foundations/user-onboarding-shared-index.md). Authenticated empty ancestors are pruned leaf-first. Keep `.hive/dev-install` as developer rollback state. In 0.12.1, an enabled monitor required owned-task disable before uninstall.
