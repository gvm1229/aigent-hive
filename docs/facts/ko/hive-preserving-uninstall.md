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
  - "repo:crates/hive-cli/src/user_install.rs#fn:execute_uninstall_after_checks#sha256:b00de7fa67a80cc77018762f9c7f9a0c8c3ab6edb4655b4e1219a4f783f15b32"
  - "repo:crates/hive-cli/src/user_install.rs#fn:parse_uninstall#sha256:8f83be04280729cc0b6b433922e67daf1abf71e22e153e89f8b90706d7738eb1"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:uninstall_projection_paths#sha256:3179d36c50f020837f7da3f0c49a6b485af42dac0542c9df2802d374af781d9e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:verified_uninstall_projection_paths#sha256:c7254539b7d2c0a6963aca0ebd162c154b7454777d2fbf102a77f6a29734a6ac"
  - "repo:docs/archive/plans/cli-uninstall-0.14.0.md#sha256:2aff21e4cbebc76df071534d81e4567bfb78b6d22787ce987a119419d48bddd1"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:38b61ed35a07f2b2eb3d48bd4ea3e81375b70eb0687d020c1289506b17061895"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:c0bef8122a52745038e9f3ee77139afa94c7083ae49e6f6eb2287ae1cfe80513"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:9ccb68942d899f4527d47090487b537934406b58980af98b962d3deb24404a40"
links: [global-onboarding, knowledge-preservation, release-verification]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Hive 보존형 제거

- 0.14.0: 미리보기·확인·소유 감시 종료 후 제거. 지식·선호·프로젝트 목록·이력·외부 바이트 보존. 소유 불명 본체는 미완료. 격리 OS 본체·Windows Codex/감시 제거·복구 수용, 공개 파일은 별도
- 과거 정리 범위·test.19 macOS 빈 agents 말단44개/빈 처리 폴더·동일 표본과0.9.1 Windows 잔존0개 근거는 [UOS-021–022](../../archive/plans/foundations/user-onboarding-shared-index.md)에 보존
- 인증된 빈 부모의 말단 우선 정리, `.hive/dev-install` 개발자 원복 상태 별도 유지
- 0.12.1: 감시 활성 시 제거 거부, 소유 예약 작업 해제 필요
- 0.17.0: 앱(Codex·Claude Code)의 Hive 플러그인 사본에 사용자가 넣은 파일은 앱이 사본을 지우기 전에 `.hive/backups/user-edits/`에 저장, 결과에 이름 표시
