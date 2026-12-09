---
schema_version: 1
pair_id: remember-scope-required
topic_slug: remember-scope-required
language: ko
counterpart: ../en/remember-scope-required.md
title: "remember 범위 필수"
summary: "모든 remember는 global·project·both 중 하나를 지정하고 --project로 목록 프로젝트를 지정."
tags: [knowledge, notice, policy]
aliases: ["remember --project", "remember --scope 필수"]
sources:
  - "repo:crates/hive-cli/src/knowledge/named_project.rs#sha256:b541e0de35f2a7c92245d3fb14e08b754691e58269071cc678a4b65fc01655b9"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:da7d906d996057306b963413be8cff3ab2987faf4c8ca75dca2917c1514ebe98"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:08c0cff9873bcdd7161f1d46eba7648aaf9663e142da70cf5b902f3d9c3d907b"
links: [project-scoped-remember]
reviewed_revision: "git:09bf87e3d9ee0dd7c4c3e2f4d8a14c4e0dc5fc3c"
status: active
---

# remember 범위 필수

- 0.17.0부터 모든 `hive knowledge remember`는 범위 지정 필수: `--scope global`(별칭 `user-root`)·`project`·`both`, `--batch`는 사실마다 `"scope"`
- 범위가 없으면 기록 없이 `blocked`(`hive.knowledge-scope-required`)와 선택지 3개·정확한 옵션 안내. Apollon 알림은 기다리는 사실을 표시
- `--project <이름>`(배치는 `"project"`): 어느 폴더에서든 목록 프로젝트에 저장. `hive knowledge retrieve --project <이름>`은 그 프로젝트 지식을 맨 앞에 넣어 함께 검색하고, `--top-k`·`--byte-budget`은 다른 결과부터 줄임
- 모르는 이름·여러 프로젝트에 맞는 이름·목록 없음(Markdown 전역 위키 꺼짐·Notion)은 `blocked`
