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
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:f5b5d655d1a78123551e7e686cef16ed3545871168d0cfdc51eb92f4f52e85fc"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:cd4823d7221f8ea4b5257862fcd7516c3d8809aff5bd1385128016b675c5bf29"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:2ff79ccccc8f40997431da1bebe9bc0054d4de2a06dc09c88a4eb4777e693217"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:55f9c057bb781b320b4c53e10055e305231e050a4790ab37e3279d77114afd27"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:56e95d22d0b9423964c0df40f9d58b87f599c8763a30d7550ce7141c34ced36c"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:44fcfa9e2c19c626eb8a7885afcaeb6405b454748e62349c1459958d4180236c"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:5caf0ff536006166bde16c957d06e1a314bd3c16381bb8b4e3e4084d062b9863"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:479c090ba8898c3f1f565004dcd4ac23577c87d8060f4c4ce11a241891b03044"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 설치 범위 지식 수집

전역 위키 지침의 모든 선택 호스트 폴더 적용. 안전한 사용자 전역 지식 기록에 프로젝트 설정·하네스·표시 파일·연결 자료 모음 불필요. 미등록 조회의 비공개·기밀 제외. 에이전트 검토·정규화·제한된 전경 기록, 대화 원문 자동 수집 제외. 소진 확인 시 추가 도구 없이 기록·검사 연기, 새 요청의 정상 사용량 확인 뒤 재개.0.9.1 자동 기록·새 세션 회수 근거는 보존 문서 참조.
