---
schema_version: 1
pair_id: model-routed-custom-subagents
topic_slug: model-routed-custom-subagents
language: en
counterpart: ../ko/model-routed-custom-subagents.md
title: "Model-Routed Custom Subagents"
summary: "Hive custom-agent activation requires exact runtime attestation independently of native host delegation support."
tags: [antigravity, claude, codex, model-routing, subagent, v0-10, v0-9]
aliases: ["Sol Advisor parity", "Task-appropriate model routing"]
sources:
  - "repo:crates/hive-cli/src/custom_agent_cli.rs#sha256:1e9e6f59820b655f10629fe85fe56ed92cc25f067bf0cd51133ae4ecea717bda"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:6bec3fd5a21b7cc8e8c06d366e130b9cb440ccec69ab14b88e59fc6f348d4414"
  - "repo:crates/hive-core/src/native_workflow.rs#sha256:c5ff78bf40587b35228a2afe6388d26761ba46253291618ae674e77b9cbf9c23"
  - "repo:docs/archive/plans/foundations/model-routed-custom-subagents.md#sha256:4c3afaeced5757b253c3c84b747c9478684f4436fe548948f342ee888f10c29e"
  - "repo:docs/research/host-work-delegation-2026-08-20.md#sha256:9125c1c1c3a855a26396e33c2e4cfb4f06569401709e0d988e3aa1e75f088bec"
links: [judge-verification, orchestration-ownership, role-state, skill-routing]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Model-Routed Custom Subagents

`hive agent recommend` requires a signed host model catalog, detached attestation, and trust root.
Forged signatures, incomplete exact mappings, and unsupported lifecycle capability fail before
activation. Both Judge policies allow strict terminal acceptance. Material risk requires
`implicit`. The 2026-08-20 review confirmed native delegation in Codex, Claude Code, and
Antigravity. Hive automatic activation remains blocked because no host supplies an externally
verifiable receipt that binds the exact role, model, effort, and definition digest.
