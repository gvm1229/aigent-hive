---
schema_version: 1
pair_id: agent-autonomous-continuation
topic_slug: agent-autonomous-continuation
language: ko
counterpart: ../en/agent-autonomous-continuation.md
title: "Agent 자율 실행 지속"
summary: "사용량 소진 확인 우선, 정상 사용량에서 독립 작업 지속과 안정판 명시 승인"
tags: [agent, completion, regression]
aliases: ["성급한 작업 종료 방지"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:5696381c97edd33d9928fee585ead360cd2584848283871ad4b9f4fa15160680"
  - "repo:AGENTS.md#sha256:45bd721f13f5694c6ce375330a96f35c4c46b6a75a1648a03cf76bf27b31c1a9"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:ca34027891f2b3f096de7bda0cc3805a1053c4d96aba0fd1a4eaf6a3dd764cb9"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:0f2adc00511fa3c627be605ac3b162f44047abf08a8ee3224e6964fc1e0dc196"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:6bec3fd5a21b7cc8e8c06d366e130b9cb440ccec69ab14b88e59fc6f348d4414"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:5bd5f9c94d5d395b806931b2a3bcf54eb21a05b8a9d0b2adcbf9c8bbec022b55"
  - "repo:harness/directives/00-project-harness.md#sha256:30bbf72de80de94519f6581c0f37b11f888ed3d6b1b562a3afc7add0802d54cc"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:62bc0ec70783977c9dcc1d2182499b1196e458def1f2cd5248bb6f6f5b6f6112"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:ffff2caba224d5b73efefb9094f4579fd5d636f1ad0a8379b6a022308022b5bd"
links: [automated-user-handoff, source-development, steering-preservation]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent 자율 실행 지속

- source·소비자 Agent 공통 지속 범위: 독립 조사·수정·검증·commit·허용된 push·CI 관찰·승인된 게시 작업
- 일부 host·fixture·외부 증거 결손: 해당 criterion 기록과 독립 작업 지속
- 전체 Goal·task `blocked`: 독립 Agent 소유 criterion `0건` closure 뒤 가능
- 안정판 tag·protected branch 통합·게시·설치: 현재 요청 안 버전명 포함 명시 승인 전 금지

사용량 소진 확인은 작업 지속·종료 정리보다 우선. 그 뒤 짧은 안내만 허용, 체크포인트·지식 저장·검사·Git·정리·인계 도구는 새 요청의 정상 사용량 확인 뒤로 연기.
