---
schema_version: 1
pair_id: branch-naming-policy
topic_slug: branch-naming-policy
language: ko
counterpart: ../en/branch-naming-policy.md
title: "소스 브랜치 이름 규칙"
summary: "main·develop 외 소스 브랜치의 작업 종류 접두사 의무와 에이전트 이름 접두사 금지"
tags: [branch, git, policy]
aliases: []
sources:
  - "repo:docs/guides/branching-rules.md#sha256:f830bef02f25a68050644976f9c5fa082bbfcb85fb425343d9e150cc5de15fd8"
  - "repo:scripts/branch-policy.py#sha256:faec5a1cc36ea1dc818259454d526b933765c78937618a56f551a584820a6290"
links: [git-worktree-lifecycle]
reviewed_revision: "git:321cc18a4e8888741eb573010e4f51ab936e530d"
status: active
---

# 소스 브랜치 이름 규칙

- 허용: `main`·`develop` 또는 `feature/`, `fix/`, `release/`, `docs/`, `test/`, `refactor/`, `build/` 작업 브랜치. `chore/`는 프로젝트 전체 금지(2026-12-18 유지관리자)
- 작업마다 `develop`에서 작업 브랜치 생성(2026-12-11), 그 밖의 브랜치는 생성의 명시 승인 유지, 단일 정책의 문법·생성·이름 변경·커밋·게시 목적지·PR 검사와 원격 제한 생성
- 로컬 Git 훅과 서버의 이름 제한 적용
- Git 2.45 직접 이름 변경의 참조 훅 우회 가능성: `rename` 도구와 커밋·게시 검사 병행
- 값이 그대로인 기존 참조 재기록(`pack-refs`, `gc`)은 통과, 규칙 밖 브랜치 생성·이동은 거부
