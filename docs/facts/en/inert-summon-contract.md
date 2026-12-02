---
schema_version: 1
pair_id: inert-summon-contract
topic_slug: inert-summon-contract
language: en
counterpart: ../ko/inert-summon-contract.md
title: "Inert Summon Contract"
summary: "Signed Prepare binds host capabilities without enabling worker execution."
tags: [orchestration, roster]
aliases: []
sources:
  - "repo:crates/hive-cli/src/orchestration.rs#sha256:bd252c5454ed7a152bab69ab0f06a1f094ac1c8505ae73d3b7e99000de22a086"
  - "repo:crates/hive-cli/src/summon.rs#sha256:c5d1f70ecf68e050b106b8f7bb8506b19370b7cf1de00c82997d45143fb14f18"
  - "repo:crates/hive-core/src/roster.rs#sha256:1179fa973776d858c7af15eb448500d06efff39c5f80f1d69567620fb01293b7"
  - "repo:docs/decisions/ADR-0026-official-cli-extension-points.md#sha256:40bf30a6e861a873f542dbe30e61d96574a955ceafa30c39d3d7891489796634"
links: [hook-inbox-evidence, orchestration-ownership]
reviewed_revision: "git:386bda71844336fe758acc906994991fa5c6f5f0"
status: active
---

# Inert Summon Contract

0.15.0 summon uses schema-checked host observations and binds their exact digest, task and target digests, role, event head and authority. Prepare commits its event/head before publishing task/inbox files. Profiles bind result/cwd placeholders and role-specific sandbox permissions; the user Codex config owns service tier. A profile is not round-trip verified. Preview, refusal and success use ActionResult. A repeated identical prepared request returns the existing envelope, result and receipts without consuming authority. Local tests do not qualify real host execution. A roster loaded with Antigravity/Gemini selections falls back to the default provider, and its notices appear as data.roster_notices in summon and hive msg results.
