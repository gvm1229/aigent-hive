---
schema_version: 1
pair_id: hive-preserving-uninstall
topic_slug: hive-preserving-uninstall
language: ko
counterpart: ../en/hive-preserving-uninstall.md
title: "Hive 보존형 제거"
summary: "제거 확인·소유 감시 종료와 설정·지식·목록·이력 보존"
tags: [bootstrap, onboarding, preservation, uninstall]
aliases: ["clean reinstall", "hive uninstall"]
sources:
  - "repo:crates/hive-cli/src/user_install.rs#fn:execute_uninstall_after_checks#sha256:1d947ac65b3dff97c507ca61d93beba9f1fda888dde810b883cd61a141facb6d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:parse_uninstall#sha256:8f83be04280729cc0b6b433922e67daf1abf71e22e153e89f8b90706d7738eb1"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:uninstall_projection_paths#sha256:3179d36c50f020837f7da3f0c49a6b485af42dac0542c9df2802d374af781d9e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:verified_uninstall_projection_paths#sha256:c7254539b7d2c0a6963aca0ebd162c154b7454777d2fbf102a77f6a29734a6ac"
  - "repo:docs/archive/plans/cli-uninstall-0.14.0.md#sha256:2aff21e4cbebc76df071534d81e4567bfb78b6d22787ce987a119419d48bddd1"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:38b61ed35a07f2b2eb3d48bd4ea3e81375b70eb0687d020c1289506b17061895"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:c0bef8122a52745038e9f3ee77139afa94c7083ae49e6f6eb2287ae1cfe80513"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:aa49660e79cc300ae1fb6095ed80ccf0b46030d8a8f8943f243876ac71617188"
links: [global-onboarding, knowledge-preservation, release-verification]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Hive 보존형 제거

- 0.14.0: 미리보기·확인·소유 감시 종료 후 제거. 지식·선호·프로젝트 목록·이력·외부 바이트 보존. 소유 불명 본체는 미완료. 격리 OS 본체·Windows Codex/감시 제거·복구 수용, 공개 파일은 별도
- 과거 정리 범위·test.19 macOS 빈 agents 말단44개/빈 처리 폴더·동일 표본과0.9.1 Windows 잔존0개 근거는 [UOS-021–022](../../archive/plans/foundations/user-onboarding-shared-index.md)에 보존
- 인증된 빈 부모의 말단 우선 정리, `.hive/dev-install` 개발자 원복 상태 별도 유지
- 0.12.1: 감시 활성 시 제거 거부, 소유 예약 작업 해제 필요
