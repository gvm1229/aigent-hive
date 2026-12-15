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
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:0dd02c027172b17778033b0d34f05137e64873c259c2dced8ac877df36c747ac"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:233db24dd74b835f7b5c385476f83fc54fe2a42939a742ec8c10de769a8c8e73"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:a04c074c7c0ab8ab11b3963d8add08edf913e2326832624bbe5830c8d6d48648"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:065aec8c612d17267583b0b612b447545aa0d4c5c0449d316ddf7859392197d5"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:0148f982ce8836fec96f9903659ff3cdc6e5e59780b390a9a40efe6ee421546a"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:44fcfa9e2c19c626eb8a7885afcaeb6405b454748e62349c1459958d4180236c"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:a4218679553f08a70441494f7e251b4fb661bf1873fc6275d812d08c5917264a"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:ee13608375e09d1e5f974cc43e2ddf1e3989a7eae51b5adf4dd4a84a448dc44b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Install-wide knowledge capture

Global Wiki guidance reviews turns in every selected-host folder. Project setup, a harness, marker or attached collection is unnecessary for safe user-root capture. Unregistered retrieval excludes private and confidential knowledge. Capture is foreground, agent-reviewed, normalized and bounded; no raw-prompt recorder. Observed exhaustion defers capture and lint without another tool call until a new request receives fresh allowed usage. The archived 0.9.1 Windows evidence covers automatic capture and fresh-session recall.
