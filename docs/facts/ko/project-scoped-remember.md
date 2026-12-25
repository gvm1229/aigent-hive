---
schema_version: 1
pair_id: project-scoped-remember
topic_slug: project-scoped-remember
language: ko
counterpart: ../en/project-scoped-remember.md
title: "프로젝트 범위 지식 기록"
summary: "`remember --scope project|both`의 저장 위치와 기록하지 않는 경우."
tags: [knowledge, notice, policy]
aliases: ["remember --scope", "프로젝트 사실 저장"]
sources:
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:be10251ba22af74526b0ca11b0772ca0b1065bbb47ae9bba8439c68a39e96f65"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/notice.rs#sha256:cd3ae64b60cdbbc59681f389e9915c57a912439f6ddb1c05799582573429e16d"
links: [project-knowledge-storage-policy, remember-scope-required]
reviewed_revision: "git:56d9fc5d144fa00af4185c9320e78b2f991a8533"
status: active
---

# 프로젝트 범위 지식 기록

- 0.17.0 `hive knowledge remember --scope project|both --target <project-root>`: 그 프로젝트 collection에 저장. `project`는 그 프로젝트 전용, `both`는 공유
- 미등록 Hive 프로젝트는 첫 기록 때 등록
- Hive 소스 작업 공간(`hive.knowledge-needs-directive`)·프로젝트 파일 `.hive/config/harness.toml` 없는 폴더(`hive.knowledge-no-project-store`)는 기록 없이 `blocked`
- Apollon 알림(JSON·사람용 출력)은 이 사실들을 "기록 안 함" 묶음으로 표시
- 모든 remember는 범위 필수: remember-scope-required 참고
