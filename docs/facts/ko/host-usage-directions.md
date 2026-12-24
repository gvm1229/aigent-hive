---
schema_version: 1
pair_id: host-usage-directions
topic_slug: host-usage-directions
language: ko
counterpart: ../en/host-usage-directions.md
title: "호스트별 사용량 방향"
summary: "호스트 센서 표 하나로 입력 방향·보호 창·지원 버전 결정"
tags: [guard, sensor, usage]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:native_usage_direction#sha256:06f829d626d1c7f580afda93a1f4dfeacfe7ca409b701c950c32a58c56bef3ac"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:parse_host_threshold#sha256:924ec42b09792e4988ce28614f336052d7729cd279575d35da8f32244448748b"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:set_host_threshold#sha256:1917914bf14c7a3b540f99f901be842cb753c56189b49f2e3b29dfd672e84e33"
  - "repo:crates/hive-cli/src/usage_control/antigravity.rs#sha256:b179a0ba33a40d885264761a9d8eb74aff7ee6d468d5cd05cebc8f3c720771d5"
  - "repo:crates/hive-cli/src/user_setup/setup_engine/host_windows.rs#sha256:e0cd4130523eeea029d873ac19772ce685d1bb12484fb4a670eeeac8ffa845d3"
  - "repo:crates/hive-core/src/preferences.rs#sha256:51f6b74be7fb0897e555ddb78bc2e1a0125bba799c510668190ff532772b0859"
links: [usage-guard-thresholds, usage-sensor-policy]
reviewed_revision: "git:9c19940d54e90822e384a95b9482071620324e98"
status: active
---

# 호스트별 사용량 방향

공용 `HOST_USAGE_SENSORS`: 호스트별 사용량 방향·지원 창·센서 버전 범위의 정본. Claude 입력: 사용한 비율, 저장: 남은 비율로 환산. Codex와 Antigravity 입력: 남은 비율. 호스트 기준 변경: 기존 `host_windows` 설정 필수, 선택한 보호 창만 갱신. 사용량 기준 50% 미만: `--confirm` 필수. Antigravity 지원 범위: 1.1.18 이상·3.0.0 미만, 5시간(`five-hour`)·주간(`weekly`) 풀 모두 지원. 1.2.17·1.5.21 콜백 고정물 검증 완료.
