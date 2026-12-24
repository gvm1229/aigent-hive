---
schema_version: 1
pair_id: developer-binary-lifecycle
topic_slug: developer-binary-lifecycle
language: ko
counterpart: ../en/developer-binary-lifecycle.md
title: "개발 실행 파일과 공개판 전환"
summary: "전역 개발 덮어쓰기 차단과 실제 Windows 공개판 전환의 데이터·설정 보존 검증."
tags: [development, installation, version]
aliases: ["Dev install", "Local developer build"]
sources:
  - "repo:crates/hive-cli/build.rs#sha256:82cec2b8550d0190d5265a8982228dcba8984e97effd18d09ce533b553932cd8"
  - "repo:crates/hive-cli/src/main.rs#sha256:0d2f2fcb70db5936b303b57b555ddfe934acea3520fb7976bd6ca6e1069a5540"
  - "repo:crates/hive-cli/src/user_install.rs#fn:developer_authenticated_user_inventory#sha256:a90861a65f61d9a9aaacc04bc92f1d9dcc961f51a4f632b35acb022519b031ae"
  - "repo:docs/research/developer-install-recovery.md#sha256:552390190deb914cf2dfd84106461b994b7ee3587a5ce954102cfa62f74d9925"
  - "repo:scripts/dev-install.sh#sha256:49d7e923900b37bf30b8678e150bfb7f21ad4427876da5031b46aac04df8560e"
  - "repo:scripts/recover-dev-install.py#sha256:128ee7d1aa5dbd883f963df2ec9eb1449771d4343bda1deef1e94161d7bf964b"
links: [interactive-binary-update, source-development, version-policy]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 개발 실행 파일과 공개판 전환

- 사용자 요청: 데이터·설정 보존 갱신과 개발 절차 수정, 실제 전환 검증
- 개발 빌드: 별도 실행 파일·시험 사용자 루트. 전역 교체·과거 감시 배포는 변경 전 거부
- 과거 실행 파일 원복만으로 사용자 투영 복구 불가. Windows 복구 도구의 원본 CLI 인증·생성 파일 한정 백업 뒤 공식 CLI 재생성·갱신
- 실제0.13.0 설치 검증·대화형 업데이트 통과, 지식·선호·기록 보존. 다른 OS 복구 미지원
- 공개판 소유 검사 유지. 같은 버전 개발판의 기존 투영 인증도 실제 관리 바이트 일치 조건 유지
