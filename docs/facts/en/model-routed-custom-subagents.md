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
  - "repo:crates/hive-cli/src/custom_agent_cli.rs#sha256:4eae6278cead4a4f67370326458fa763d11ae450c5822bfb8aa61beae72079eb"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:c8b8714010dc8fb30ea10a51069b12dda8cc134927e102900e933938c29e763d"
  - "repo:crates/hive-core/src/native_workflow.rs#sha256:c5ff78bf40587b35228a2afe6388d26761ba46253291618ae674e77b9cbf9c23"
  - "repo:docs/archive/plans/foundations/model-routed-custom-subagents.md#sha256:9fe4b79c4f4e0be1706600e06b74ab93ee8bbce01e767a38790bbf8bdd21b251"
  - "repo:docs/research/host-work-delegation-2026-08-20.md#sha256:00e8c2821082ececec3cbef81538030fc9487a8ba0903f1ee1fb378d73aa6c74"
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
