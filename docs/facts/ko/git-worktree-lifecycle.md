---
schema_version: 1
pair_id: git-worktree-lifecycle
topic_slug: git-worktree-lifecycle
language: ko
counterpart: ../en/git-worktree-lifecycle.md
title: "임시 Git 작업 폴더 수명주기"
summary: "관리자 세션의 필요한 임시 작업 폴더 생성 허용, 검증 뒤 소유 폴더·병합 브랜치 정리"
tags: [git, workflow, worktree]
aliases: ["temporary clone cleanup", "worktree cleanup"]
sources:
  - "repo:.agents/directives/06-session-coordination.md#sha256:0059c98ec73cb412832a714b5170681dda4315c159d1dc466fc822b0897cb034"
  - "repo:.agents/directives/references/git-worktrees.md#sha256:e14d41a707061566eb717311d58f9bbe6acd46963bdc467388b4edf1bc0b6a20"
  - "repo:crates/hive-cli/src/cleanup/worktrees.rs#sha256:ea1a75c8b72dffc109041f5cc604909baf394c7e346214045ed0aeccd8004473"
links: [source-development]
reviewed_revision: "git:e032bd9f8a1e404cf473dfd78982c9f7780abb13"
status: active
---

# 임시 Git 작업 폴더 수명주기

- 관리자 세션: 병렬·격리 작업에 필요한 수만큼 임시 작업 폴더 생성 허용(관리자, 2026-11-12)
- 생성 전 소유자·제거 경계 기록
- 병합·종료 뒤 커밋 도달성과 필요한 push 확인, 소유 임시 폴더 제거, 로컬·원격 병합 브랜치 삭제, prune
- 종료 시 소유 임시 작업 폴더 잔존 금지, 미커밋·미병합 작업의 안전한 보존
- 강제 제거·기준 작업 폴더 제거 금지
- 팀 작업 레인(`.hive-lanes/<lane>`, `hive/lane-<lane>` 브랜치): Hades 자동 정리가 변경 없는 레인 폴더를 병합 뒤, 또는 마지막 커밋이 7일 넘고 원격 브랜치가 사라졌을 때 제거. 병합된 브랜치만 `git branch -d`로 삭제
