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
  - "repo:crates/hive-cli/src/knowledge.rs#fn:derive_retrieval_collection_authority#sha256:6429823e8be69ad6a0be9ca09723e49b1d65d993a0951829d979652620a3a3ba"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:shared_lint_target#sha256:075f1cbf892729d90b186c7f8de8d34c0f31aa7a970a3c87cd027d38b9337769"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:a8d4bb1a186d5a5b3ffb8438143f91111967d2ca8dcacb2bf7091e35047068a1"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:1b770d59087cf77a9547275491477b78427156af7ca15fae505c78845bc3d129"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:a97db77c643f5c4ca1256e4eda4f4ac8c3be9d76c83a6c07a0f9ee5b99fea7bc"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:0f2adc00511fa3c627be605ac3b162f44047abf08a8ee3224e6964fc1e0dc196"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:351e0b7ff27ece68055db4fcaf792105c34ca713ecdfcbd943d36e05f601608f"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:f66e462d4b2566c4ee325892132c4757346a19d98b3500e2c7dfce60ecd1e59f"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:70d92748489ef7af15631411fa265e8c6ac35e9f90c7c6db5e1e6704f2c826a5"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:9a0793ca65505cf76a01196a2507f551a721a96619cbfc2cbbb1bb8011e181df"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 설치 범위 지식 수집

전역 위키 지침의 모든 선택 호스트 폴더 적용. 안전한 사용자 전역 지식 기록에 프로젝트 설정·하네스·표시 파일·연결 자료 모음 불필요. 미등록 조회의 비공개·기밀 제외. 에이전트 검토·정규화·제한된 전경 기록, 대화 원문 자동 수집 제외. 소진 확인 시 추가 도구 없이 기록·검사 연기, 새 요청의 정상 사용량 확인 뒤 재개.0.9.1 자동 기록·새 세션 회수 근거는 보존 문서 참조.
