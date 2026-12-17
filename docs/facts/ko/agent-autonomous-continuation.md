---
schema_version: 1
pair_id: agent-autonomous-continuation
topic_slug: agent-autonomous-continuation
language: ko
counterpart: ../en/agent-autonomous-continuation.md
title: "Agent 자율 실행 지속"
summary: "사용량 차단 우선, 정상 사용량에서 독립 작업 지속과 안정판 명시 승인"
tags: [agent, completion, regression]
aliases: ["성급한 작업 종료 방지"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:6c21a24e2876efcb2f27bda85d0d4d314f51d172caf1a3ebd3788d2433714f46"
  - "repo:AGENTS.md#sha256:5881dbff9dcc4bc27d72add4f745c6f49c040318ffba5b719698af7236fc35de"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:c0a0d65b64f3c4f1b5a68f1cadbfb1ce28ac92eaf6e8271e7ede4f3471f9ffea"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:952c1d46fe9a8333ec377f65fd1c2f1c1d1d9f19e01e257b066dd39c85bb7151"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:9d3de31a717c425ac0b1897e193bd28517a5957955b279104cd270d9d2340b40"
  - "repo:crates/hive-render/src/lib.rs#sha256:e85b42b696250b9854cc24007c48ae19bb12978ce752678a37bb0ad0642497db"
  - "repo:harness/directives/00-project-harness.md#sha256:2f12882c87ce25d5e3cc7f6c687d9945a6b867fa47629cf11a6432b4b620a5d4"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:ad405626b3d65b99300993c6b19d8326699b52680d31d76ad2d59c5ec451d8f2"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:85bdc964038bbc2c313ab5fa64904789822071f06ff629c0dc9b4938cc6344ea"
links: [automated-user-handoff, source-development, steering-preservation]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent 자율 실행 지속

- source·소비자 Agent 공통 지속 범위: 독립 조사·수정·검증·commit·허용된 push·CI 관찰·승인된 게시 작업
- 일부 host·fixture·외부 증거 결손: 해당 criterion 기록과 독립 작업 지속
- 전체 Goal·task `blocked`: 독립 Agent 소유 criterion `0건` closure 뒤 가능
- 안정판 tag·protected branch 통합·게시·설치: 현재 요청 안 버전명 포함 명시 승인 전 금지

사용량 차단은 작업 지속·종료 정리보다 우선. 소진 확인 뒤 짧은 중단 안내만 허용, 체크포인트·지식 저장·검사·Git·정리·인계 도구는 새 요청의 정상 사용량 확인 뒤로 연기.
