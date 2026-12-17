---
schema_version: 1
pair_id: update-discovery
topic_slug: update-discovery
language: ko
counterpart: ../en/update-discovery.md
title: "Update 확인"
summary: "설치 없는 opt-in 일일 update 확인."
tags: [discovery, update]
aliases: ["일일 update 확인"]
sources:
  - "repo:crates/hive-cli/src/update_discovery.rs#sha256:0483b74da88d8ac4e1dff72210c971b19bcf19ef086c85157c0f96f7d76f4c43"
links: [global-onboarding, test-distribution]
reviewed_revision: "git:bd6d9249b8641590269d32deb97d13b2816ba75e"
status: active
---

# Update 확인

일일 update 확인은 explicit opt-in. 성공 확인 뒤 24시간 registry 요청 throttle.
Offline·malformed 결과는 성공 시각을 기록하지 않고 다음 host session에서 재시도.
시험판 설치는 npm test 시험판과 비교하고 시험판 번호까지 보고.
확인은 availability만 알리고 설치 금지.
