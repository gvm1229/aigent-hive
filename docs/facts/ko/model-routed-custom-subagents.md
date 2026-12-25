---
schema_version: 1
pair_id: model-routed-custom-subagents
topic_slug: model-routed-custom-subagents
language: ko
counterpart: ../en/model-routed-custom-subagents.md
title: "Model-routed custom subagent"
summary: "Native host 분담 기능과 별개로 exact runtime attestation을 요구하는 Hive 사용자 정의 agent activation 경계."
tags: [antigravity, claude, codex, model-routing, subagent, v0-10, v0-9]
aliases: ["Sol Advisor 기능 동등성", "Task별 model routing"]
sources:
  - "repo:crates/hive-cli/src/custom_agent_cli.rs#sha256:1e9e6f59820b655f10629fe85fe56ed92cc25f067bf0cd51133ae4ecea717bda"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:3ac9c2d362c6850cc9265c560ab69698cce9ef835b435cda9ff089e47443ce32"
  - "repo:crates/hive-core/src/native_workflow.rs#sha256:c5ff78bf40587b35228a2afe6388d26761ba46253291618ae674e77b9cbf9c23"
  - "repo:docs/archive/plans/foundations/model-routed-custom-subagents.md#sha256:4c3afaeced5757b253c3c84b747c9478684f4436fe548948f342ee888f10c29e"
  - "repo:docs/research/host-work-delegation-2026-08-20.md#sha256:9125c1c1c3a855a26396e33c2e4cfb4f06569401709e0d988e3aa1e75f088bec"
links: [judge-verification, orchestration-ownership, role-state, skill-routing]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Model-routed custom subagent

`hive agent recommend`: 서명된 host model catalog·분리 attestation·trust root 필수.
위조 서명·exact mapping 누락·지원 밖 lifecycle은 activation 전 거부. Judge strict terminal
acceptance: 두 정책 모두 허용. Material-risk: `implicit`만 허용. 2026-08-20 조사 결과:
Codex·Claude·Antigravity native 분담 기능 확인, exact role·model·effort·definition digest를
결합한 외부 검증 가능 receipt 부재로 Hive 자동 activation 보류.
