---
schema_version: 1
pair_id: adversarial-judge
topic_slug: adversarial-judge
language: en
counterpart: ../ko/adversarial-judge.md
title: "Adversarial Judge Skill"
summary: "0.10.0 adds an explicit adversarial-judge step that prepares a clean-context host-native Judge request and reuses authenticated Hive quorum verification."
tags: [judge, skills, v0-10]
aliases: ["Adversarial review"]
sources:
  - "repo:crates/hive-cli/src/judge.rs#sha256:400bb1aac0d2fec85cda614c2a80c71928c1eb3747d9815fcb4357228c24ca12"
  - "repo:docs/archive/plans/adversarial-judge-0.10.0.md#sha256:952b369d86a293d96c61f200379fac63590d70e66600bb6d43aea65bf4a130b8"
  - "repo:docs/decisions/ADR-0020-0.10.0-product-scope.md#sha256:ad9cb8515b898f2af4e7f196fcb5e9d147dede8f61b35df7987a79de511eaf56"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/skills/advisor/references/adversarial.md#sha256:0894b287519b907460640a0e3eb74f10e684864892d0af85b3a12bd79f160a64"
  - "repo:schemas/adversarial-judge-host-receipt.schema.json#sha256:9a4758a7fa9c9e81a0da1969370913ddf7bb53dd80db2b3fb75c65cac21551ba"
links: [judge-verification, v0-10-product-scope, verified-workflow]
reviewed_revision: "git:c06e1d0e8077c4fb0a20bb209c2580570454f354"
status: active
---

# Adversarial Judge Skill

The `advisor` Skill (adversarial mode, formerly the `adversarial-judge` Skill) prepares a
clean-context request and provider-neutral dispatch envelope. The
active host launches the separate Judge. Read-only `hive judge receipt` binds the host launch and
result to the exact package, assignment, slot, Judge identity, model, effort, and verdict digest.
Findings remain diagnostic until the existing authenticated quorum authorizes acceptance. Hive
never calls a provider or spawns a process.
