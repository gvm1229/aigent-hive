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
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:13f0a5620077a2dc2e0137d0d477cff7f7e0ea69fca9c3a4385f380db4485d17"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:cd4823d7221f8ea4b5257862fcd7516c3d8809aff5bd1385128016b675c5bf29"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:5230c44d7b22163f78d647ddee124eb5cd2953f84dbed3bf22413191d2ea8346"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:147a7ed9221cf914f57a7f9eb62f54bedd4ef5929a51c45d245d14b1e4b66ee0"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:e12b1ebd6f9d8b1b34b5390e11ed9bc8daf61b7258049013bccdb7798e14b18f"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:44fcfa9e2c19c626eb8a7885afcaeb6405b454748e62349c1459958d4180236c"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:99366ef0f5a56a87c7ce58d6ebf115c2ce22287c8f7c851a6eb907a59b5acb5c"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:d80f5871428941be1d05b12d488857f40bb894752c0c4354cee12f15a46578f6"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d263c84680b1b11fc49175ee181955a2b18fd90e819b1929212fd818b176e3fd"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 설치 범위 지식 수집

전역 위키 지침의 모든 선택 호스트 폴더 적용. 안전한 사용자 전역 지식 기록에 프로젝트 설정·하네스·표시 파일·연결 자료 모음 불필요. 미등록 조회의 비공개·기밀 제외. 에이전트 검토·정규화·제한된 전경 기록, 대화 원문 자동 수집 제외. 소진 확인 시 추가 도구 없이 기록·검사 연기, 새 요청의 정상 사용량 확인 뒤 재개.0.9.1 자동 기록·새 세션 회수 근거는 보존 문서 참조.
