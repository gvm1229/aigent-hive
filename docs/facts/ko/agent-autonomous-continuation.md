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
  - "repo:.agents/directives/01-behavior.md#sha256:e373145454c116628fad86ece324ce5603415c4c4d0337ea2a24bf686f4cf4fb"
  - "repo:AGENTS.md#sha256:45bd721f13f5694c6ce375330a96f35c4c46b6a75a1648a03cf76bf27b31c1a9"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:fbea114679b1fa0f254329c1608e2e21ed2c99bb53e8139c8ecbecc20746dec7"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:7343e75670d7e0db16048b6647750866ad5494c5e3cb384d83dbac0b25ef3a1d"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:bc8c03d4c8316f3b1d01ee51007926de6c641045cbfb2701391487a01d036448"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:5bd5f9c94d5d395b806931b2a3bcf54eb21a05b8a9d0b2adcbf9c8bbec022b55"
  - "repo:harness/directives/00-project-harness.md#sha256:0a7c94463c37cf801555946f549ddf8b3bbe4bb26d5f829c094f48559f7744a9"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:7222e5217eac214f5c8f6535b2f38f4488961c1f8e29b3f049a75e2900e033c2"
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
