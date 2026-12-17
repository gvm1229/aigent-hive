---
schema_version: 1
pair_id: projection-upgrade-purge
topic_slug: projection-upgrade-purge
language: ko
counterpart: ../en/projection-upgrade-purge.md
title: "인증된 projection 갱신 정리"
summary: "Hive는 이전 Hive projection을 인증한 뒤 retired Skill과 직접 충돌하는 안전·소유권 규칙만 갱신"
tags: [consumer-harness, preservation, skills, upgrade]
aliases: ["PUG93"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:71707c2f7956c5cfb8aa2255d85694091b28547bc2cadbd6f82b196830ead24e"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:fc0a0d6c463ac67cf7e7c6fa6c1e47215fed0cbf8fddc9e39e63fd243fd1d1d9"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:d222deff180a73d9b8ccde294c75ef8f2dd6578a8ecf34aba040042d999583ea"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:e0ba936b3097f564589fdc0b8d587ee83dbbca831115d94d2676dcb0037788a1"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:1e3cc58dd20217e79a0074bae71b244c4f0ed5dca764396cbbcd5cccfcbd72c3"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:750b9dad2eb99d58e52812b7fd0c3e95d27f96bd65422c47c3ea010e1a8e9a46"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 인증된 projection 갱신 정리

전역 폐기 스킬 제거: 폐기 이름 목록·배포된 과거 지문 일치 필수. 프로젝트 갱신: 인증 원본 기준의 미수정 폐기 파일만 삭제, 사용자 수정·외부 파일 보존.

지침·정확한 AGENTS 표시 블록의 겹친 Hive 안전·소유권 규칙은 새 규칙 우선. 분리된 추가·외부 블록·나머지 로컬 충돌은 로컬 우선. 미리보기·지문 승인·원자적 적용·원복 유지.

정리 요청에서 발견한 부속 폴더 오류 수정: 검증된 실제 삭제 파일로 상위 폴더 관계 확인, 연결 추적 금지·빈 폴더만 제거. 실제 프로젝트 검증·두 번째 변경 0건 확인, 모델 준수는 별도 근거 필요.
