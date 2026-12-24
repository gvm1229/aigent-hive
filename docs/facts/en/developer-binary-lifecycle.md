---
schema_version: 1
pair_id: developer-binary-lifecycle
topic_slug: developer-binary-lifecycle
language: en
counterpart: ../ko/developer-binary-lifecycle.md
title: "Developer Binary Lifecycle"
summary: "Global developer replacement is retired; authenticated Windows recovery preserves data while restoring ordinary stable updates."
tags: [development, installation, version]
aliases: ["Dev install", "Local developer build"]
sources:
  - "repo:crates/hive-cli/build.rs#sha256:8c32479b0154b77a6911b00f45f6a8172800d7727b975fd99ac95761797a4603"
  - "repo:crates/hive-cli/src/main.rs#sha256:0429ce65f34ce2460fe5e8bcfbd483e9158922ba3ce015c54e5b98c4b2038f1e"
  - "repo:crates/hive-cli/src/user_install.rs#fn:developer_authenticated_user_inventory#sha256:a90861a65f61d9a9aaacc04bc92f1d9dcc961f51a4f632b35acb022519b031ae"
  - "repo:docs/research/developer-install-recovery.md#sha256:5c32aca721c85f231944b29ec3bb741104199a38de315c250625bb310fbb0de6"
  - "repo:scripts/dev-install.sh#sha256:49d7e923900b37bf30b8678e150bfb7f21ad4427876da5031b46aac04df8560e"
  - "repo:scripts/recover-dev-install.py#sha256:128ee7d1aa5dbd883f963df2ec9eb1449771d4343bda1deef1e94161d7bf964b"
links: [interactive-binary-update, source-development, version-policy]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Developer Binary Lifecycle

Source development uses a sandbox binary and an isolated user root. Global developer replacement and its legacy monitor deployment are refused before writes. Existing binary-only rollback cannot restore changed user projections. The Windows recovery tool authenticates the source CLI and stages only generated package files and ownership records in a reversible backup. Official CLIs recreate the projection and update the npm package. Actual 0.13.0 validation and interactive update passed; knowledge, settings and records were preserved. Public releases retain ownership checks. Same-version local dev projection authentication remains limited to matching live managed bytes.
