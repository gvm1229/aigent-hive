---
schema_version: 1
pair_id: knowledge-rehome
topic_slug: knowledge-rehome
language: ko
counterpart: ../en/knowledge-rehome.md
title: "자리 옮기기와 프로젝트 안내 한 줄"
summary: "optimize가 잘못 저장된 사실을 저장 선택지 3개로 옮기자고 제안하고, 훅은 다른 프로젝트를 가리키기만 함."
tags: [knowledge, optimize, policy]
aliases: ["optimize rehome", "훅 프로젝트 안내"]
sources:
  - "repo:crates/hive-cli/src/knowledge/optimize_rehome.rs#sha256:0269d9cfcaf56c65bac0cbd45e52da3ae393c5e1b1266ca382c96168df498ee6"
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#sha256:edd49cf1c3ab16e1f0d06fa5c7eef0399d34eac50c5af11b1272f603d3acc993"
  - "repo:crates/hive-wiki/src/optimize.rs#sha256:e2490b75cab7d92d9234ea5f4b9c80b3963c545b358fe5b3664d6a69dcc0c413"
links: [remember-scope-required]
reviewed_revision: "git:e2530b2aaefe3443421a0d5196bd4daec0f870fb"
status: active
---

# 자리 옮기기와 프로젝트 안내 한 줄

- `optimize plan`은 잘못 저장된 사실에 `rehome` 검토 항목 표시(프로젝트 하나만 말하는 전역 사실, 사용자 전체 말투의 프로젝트 사실, 다른 프로젝트만 말하는 사실)
- 검토 동작은 선택지 3개(`scope`·`project`) 사용. 계획 밖 활성 사실도 가능. `optimize adopt`만 전체 백업 뒤 옮김. 원래 사실은 폐기 표시로 보존. `optimize restore`로 되돌림
- 사라진 프로젝트 폴더·목록에서 빠진 프로젝트 사실·지워진 카드 근거 파일도 알림. 목록이 없으면 `project_checks_skipped`에 이유 기록
- 요청 훅은 다른 목록 프로젝트에 `retrieve --project` 안내 한 줄만 추가. 그 프로젝트 사실은 제외
