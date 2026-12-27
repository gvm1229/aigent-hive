---
schema_version: 1
pair_id: judge-verification
topic_slug: judge-verification
language: ko
counterpart: ../en/judge-verification.md
title: "Judge verification 경계"
summary: "외부 서명 Ed25519 Judge quorum의 검증 경계."
tags: [judge, security, verification]
aliases: ["Ed25519 judge quorum"]
sources:
  - "repo:docs/architecture/judge-trust-boundary.md#sha256:dd8687d03dd9b24340627d01891bb00d73a4d77ff57c99dedc88ebb59f502dc4"
  - "repo:docs/archive/plans/foundations/model-routed-custom-subagents.md#sha256:4c3afaeced5757b253c3c84b747c9478684f4436fe548948f342ee888f10c29e"
  - "repo:docs/decisions/ADR-0007-ed25519-judge-trust.md#sha256:5a17bcd8f6869437a9e37c025c4fa2da285ff03af16a7144552162bac5a09a1a"
  - "repo:docs/decisions/ADR-0019-hive-native-iterative-execution.md#sha256:3bdc09d7cc02ced6cf4eb2a4dc4fa5e734653581144d8ab4e57914e21f4bb612"
links: [model-routed-custom-subagents, orchestration-ownership, product-non-goals, release-verification]
reviewed_revision: "git:a06262284f558a9ba955c44167bdcc8577102c77"
status: active
---

# Judge verification 경계

Hive 범위: bounded evidence package와 외부 서명 assignment·verdict·critical human approval 검증.
Private key·signing·agent 실행 비소유. PASS 인정 조건: v2 quorum request와
외부 보호 trust root의 Ed25519 quorum 검증 통과. Completion 권한 제외 대상: 단순
authentication flag, unsigned request, 바뀐 request bytes, target 안 trust root.
