---
schema_version: 1
pair_id: actions-pr-permission-off
topic_slug: actions-pr-permission-off
language: ko
counterpart: ../en/actions-pr-permission-off.md
title: "Actions의 PR 생성·승인 허용 금지"
summary: "GitHub Actions의 PR 생성·승인 허용 설정은 항상 비활성, 켜자는 제안도 금지"
tags: [github-actions, policy, security]
aliases: ["Allow GitHub Actions to create and approve pull requests", "can_approve_pull_request_reviews"]
sources:
  - "repo:.agents/directives/05-security-safety.md#sha256:a516e965e83fa9a53e3d6e2927006b0232ab876d763ef9b11fae256aec231e2b"
  - "repo:docs/decisions/actions-pr-permission-off.md#sha256:3358b66d2ac7b8c51080314d975d30c35c6e74edb5ec9cdaf38d0bec3ee17c5e"
links: [branch-naming-policy]
reviewed_revision: "git:cd1a5d62ec91299d22428de20083a18287f4ce57"
status: active
---

# Actions의 PR 생성·승인 허용 금지

- 저장소 설정 `Allow GitHub Actions to create and approve pull requests`: 항상 비활성, 에이전트가 켜거나 제안하는 것 금지(2026-12-23 유지관리자)
- 이유: 생성과 승인이 한 설정에 묶여, 악성 작업이 자기 PR을 스스로 승인 가능
- 사례: im-not-ai 주간 갱신을 앞당기려고 에이전트가 이 설정과 `main` 예외를 함께 제안. 같은 날 설정 해제, PR #576은 병합 없이 종료
- 대안: 예약 작업은 브랜치와 `sync-pr-needed` 이슈를 올리고 세션이 PR 생성
