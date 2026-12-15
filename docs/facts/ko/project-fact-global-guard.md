---
schema_version: 1
pair_id: project-fact-global-guard
topic_slug: project-fact-global-guard
language: ko
counterpart: ../en/project-fact-global-guard.md
title: "프로젝트 이름이 든 전역 사실 차단"
summary: "등록 프로젝트 이름이 든 전역 remember는 사용자가 project·both·keep-global 중 고를 때까지 기록 안 함."
tags: [knowledge, lint, policy]
aliases: ["--keep-global", "전역 오염 방지"]
sources:
  - "repo:crates/hive-cli/src/knowledge/project_mentions.rs#sha256:1af423c1b4be44c001001c2e534710435054bd12f29636ab7ba822dbad9dfd7b"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:a8d4bb1a186d5a5b3ffb8438143f91111967d2ca8dcacb2bf7091e35047068a1"
  - "repo:crates/hive-cli/src/knowledge/remember/global_guard.rs#sha256:e3c1796fe84780704d34f6848c4dba6391c7dc9212db70e5b5bd888ea7524b1f"
  - "repo:crates/hive-wiki/src/optimize.rs#sha256:e2490b75cab7d92d9234ea5f4b9c80b3963c545b358fe5b3664d6a69dcc0c413"
links: [remember-scope-required]
reviewed_revision: "git:40d8140c0b35ac36a6a0630fc8ca551e8ed597a7"
status: active
---

# 프로젝트 이름이 든 전역 사실 차단

- 0.17.0부터 등록 프로젝트의 이름·별칭·폴더 이름이 든 `--scope global` 사실은 기록 없이 `blocked`(`hive.knowledge-project-fact-in-global`)
- 선택지: `--scope project --project <이름>`(권장), `both`, `--keep-global yes`(배치 `"keep_global": true`)
- `hive knowledge lint`는 저장된 같은 사실을 경고(`global-fact-names-project`). 이동은 `optimize` rehome
- 근거는 프로젝트 목록(rehome 발견 항목과 동일), 낱말 목록 미사용. 다른 이름은 `hive project register --alias`로 추가
