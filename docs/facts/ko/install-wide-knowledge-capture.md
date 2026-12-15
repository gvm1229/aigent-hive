---
schema_version: 1
pair_id: install-wide-knowledge-capture
topic_slug: install-wide-knowledge-capture
language: ko
counterpart: ../en/install-wide-knowledge-capture.md
title: "설치 범위 지식 수집"
summary: "Hive 사용자 범위 수집·조회는 프로젝트 설정 없이 설치 직후 선택 호스트의 모든 프로젝트에 적용."
tags: [capture, knowledge, retrieval, user-root]
aliases: ["미등록 프로젝트 조회", "설정 독립 지식"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:0dd02c027172b17778033b0d34f05137e64873c259c2dced8ac877df36c747ac"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:233db24dd74b835f7b5c385476f83fc54fe2a42939a742ec8c10de769a8c8e73"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:a04c074c7c0ab8ab11b3963d8add08edf913e2326832624bbe5830c8d6d48648"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:4bb6c2a7483a874164a03909e94559e086b576c610472de9a2fb106e57ac6d11"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:916ddc5aa720b1184c3ca455dcb34ce96b8f248c5c97a1f32261a632c7ac1c3f"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:44fcfa9e2c19c626eb8a7885afcaeb6405b454748e62349c1459958d4180236c"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:618d2b756527a246b7d2977f2f67de075462a31adb765d67739d568eceb6d933"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:be7505d79a188d1053531d5220223c817969b9bb725d8bd2af6b5b041465947b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 설치 범위 지식 수집

전역 위키 지침의 모든 선택 호스트 폴더 적용. 안전한 사용자 전역 지식 기록에 프로젝트 설정·하네스·표시 파일·연결 자료 모음 불필요. 미등록 조회의 비공개·기밀 제외. 에이전트 검토·정규화·제한된 전경 기록, 대화 원문 자동 수집 제외. 소진 확인 시 추가 도구 없이 기록·검사 연기, 새 요청의 정상 사용량 확인 뒤 재개.0.9.1 자동 기록·새 세션 회수 근거는 보존 문서 참조.
