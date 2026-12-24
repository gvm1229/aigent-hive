---
schema_version: 1
pair_id: usage-monitor-targets
topic_slug: usage-monitor-targets
language: ko
counterpart: ../en/usage-monitor-targets.md
title: "사용량 모니터의 대상 경계"
summary: "설정 대상 경계·감시 상태 구분, 감시는 알림만 전송"
tags: [source, usage]
aliases: ["Installed usage policy"]
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_thresholds#sha256:672de75c82e24078a00581c000cefdecd6873b0648f0d68cfaf1654d36347c6e"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:inactive_target_result#sha256:0153796ea237b6fcc8d4df51f14959ed1b42f2f4f6e44a364af5c0355f8b0477"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:open_global_runtime#sha256:375b01e1c5b4dbc24e19d935a4a79679418e0dccdd276a55565fa49080b7c975"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_effective_config#sha256:6e9e83eb897a7d97a7b8c2fdfe355df8fb9060baf5596fe5be18546398dd6980"
  - "repo:docs/guides/usage-monitor.md#sha256:d9d005020975ccbc3bc330453435d88b78307b7d6f28e780d7e9dd0112e4aa45"
links: [automatic-dispatch-guard, source-development, usage-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 사용량 모니터의 대상 경계

- 설정 프로젝트는 전역·프로젝트 최대 하한, 소스는 전역 정책·사용자 루트 상태. 소스 내부 소비자 상태 금지
- 미설정 폴더의 대상별 제어·상태 없음, 설정 없이 쓰는 스킬 유지
- 세션 제어는 정확한 설정 대상에 결합. 손상된 별도 그래프 CURRENT는 권한 근거 제외
- 소스 시작 전 한 번 검사, 별도 감시기·도구마다 반복 검사 금지
- 선택형 백그라운드 측정은 알림만 전송. 활성 설정과 실제 실행 상태 구분, 프로젝트 밖에서도 끄기 허용
