---
schema_version: 1
pair_id: install-wide-knowledge-capture
topic_slug: install-wide-knowledge-capture
language: en
counterpart: ../ko/install-wide-knowledge-capture.md
title: "Install-wide knowledge capture"
summary: "Hive user-level capture and recall apply in every selected-host project immediately after installation, without project setup."
tags: [capture, knowledge, retrieval, user-root]
aliases: ["Setup-independent knowledge", "Unregistered project recall"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:6b3cbbbde49815cb1e5a62a35566eaaf0982f2a92685f9988751768bb5cebaa1"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:cd4823d7221f8ea4b5257862fcd7516c3d8809aff5bd1385128016b675c5bf29"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:2ff79ccccc8f40997431da1bebe9bc0054d4de2a06dc09c88a4eb4777e693217"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:08c17096899f5a5646610411448219f10c57346813d6ff29dee44d377ec87214"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:32751fee5efe10c49c10c596aee923308c60014561aed058225ae5aec9be7407"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:44fcfa9e2c19c626eb8a7885afcaeb6405b454748e62349c1459958d4180236c"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:99366ef0f5a56a87c7ce58d6ebf115c2ce22287c8f7c851a6eb907a59b5acb5c"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:479c090ba8898c3f1f565004dcd4ac23577c87d8060f4c4ce11a241891b03044"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d263c84680b1b11fc49175ee181955a2b18fd90e819b1929212fd818b176e3fd"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Install-wide knowledge capture

Global Wiki guidance reviews turns in every selected-host folder. Project setup, a harness, marker or attached collection is unnecessary for safe user-root capture. Unregistered retrieval excludes private and confidential knowledge. Capture is foreground, agent-reviewed, normalized and bounded; no raw-prompt recorder. Observed exhaustion defers capture and lint without another tool call until a new request receives fresh allowed usage. The archived 0.9.1 Windows evidence covers automatic capture and fresh-session recall.
