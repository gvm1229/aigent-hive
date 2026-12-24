---
schema_version: 1
pair_id: usage-thresholds
topic_slug: usage-thresholds
language: ko
counterpart: ../en/usage-thresholds.md
title: "사용량 모니터 기준"
summary: "사용자가 알림과 새 자동 작업의 전역 기준을 선택하고 프로젝트는 더 높은 값만 선택 가능."
tags: [project, setup, usage]
aliases: ["사용량 알림 기준", "프로젝트 사용량 기준"]
sources:
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
  - "repo:docs/decisions/ADR-0032-usage-monitor-only.md#sha256:22c6c2e8c26b6bc0def2d0ecb8d0920e9846aa0cdcc00d6224fc84df7652f215"
links: [global-onboarding, usage-monitor-targets, usage-sensor-policy]
reviewed_revision: "git:ced55f4d0b18b259c9b43e0f9622b6d617a65737"
status: active
---

# 사용량 모니터 기준

- 뜻: 알림 기준이자 새 자동 작업의 하한. 작업 중단 없음
- 전역 기준: 사용자 선택. 프로젝트 기준: 더 높은 남은 사용량 값만 허용
- 적용값: `max(global, project)`. 고정 profile 퍼센트 `0건`
- 전역 모니터를 끄면 모든 프로젝트에도 비활성 적용
- 이관: 기존 단일 기준을 전역 값으로 보존. 잘못되었거나 인증할 수 없는 설정은 쓰기 없이 거부
- Hive 소스 저장소: 전역 기준 사용
- Hive를 쓰지 않는 폴더: 전역 기준 상속과 프로젝트 기준 변경 `0건`
