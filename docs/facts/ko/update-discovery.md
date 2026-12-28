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
  - "repo:crates/hive-cli/src/update_discovery.rs#sha256:e950d5a8b879f7a39a70eb380980fe843454dc6c47c8856437bdaeb0a350b11b"
links: [global-onboarding, test-distribution]
reviewed_revision: "git:bd6d9249b8641590269d32deb97d13b2816ba75e"
status: active
---

# Update 확인

일일 update 확인은 explicit opt-in. 성공 확인 뒤 24시간 registry 요청 throttle.
Offline·malformed 결과는 성공 시각을 기록하지 않고 다음 host session에서 재시도.
기록을 쓸 수 없거나 끊긴 교체 흔적이 남아도 확인은 결과를 답함. 이때 성공 시각 기록과 throttle 없음.
시험판 설치는 npm test 시험판과 비교하고 시험판 번호까지 보고.
확인은 availability만 알리고 설치 금지.
