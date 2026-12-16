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
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:da4b1cc567829c8f222e351c184aecc0ae8c7478b66fc3063c683aa989ecb304"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:a8d4bb1a186d5a5b3ffb8438143f91111967d2ca8dcacb2bf7091e35047068a1"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:eb3aaf2a110d7b9384d609a6d04411d0c30799a80f7cd98abad37170e8c6da91"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:c0a0d65b64f3c4f1b5a68f1cadbfb1ce28ac92eaf6e8271e7ede4f3471f9ffea"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:71a7317c7c035dc907297d1e4c382b9d5c15e30465b8b09f8cf4ff37842b902c"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:44fcfa9e2c19c626eb8a7885afcaeb6405b454748e62349c1459958d4180236c"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:b8e40468709401600eeb39a9079dbaaf57a5ca272bf70583095ebd161c185d7a"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:be7505d79a188d1053531d5220223c817969b9bb725d8bd2af6b5b041465947b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 설치 범위 지식 수집

전역 위키 지침의 모든 선택 호스트 폴더 적용. 안전한 사용자 전역 지식 기록에 프로젝트 설정·하네스·표시 파일·연결 자료 모음 불필요. 미등록 조회의 비공개·기밀 제외. 에이전트 검토·정규화·제한된 전경 기록, 대화 원문 자동 수집 제외. 소진 확인 시 추가 도구 없이 기록·검사 연기, 새 요청의 정상 사용량 확인 뒤 재개.0.9.1 자동 기록·새 세션 회수 근거는 보존 문서 참조.
