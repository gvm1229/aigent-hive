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
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:a8d4bb1a186d5a5b3ffb8438143f91111967d2ca8dcacb2bf7091e35047068a1"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/notice.rs#sha256:d11b9ebff8ddb926395d0902bb019c6dd4ad03fc5c7a66f90d09346b2fb1cf3e"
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
