---
schema_version: 1
pair_id: directive-context-recovery
topic_slug: directive-context-recovery
language: ko
counterpart: ../en/directive-context-recovery.md
title: "반복 압축 뒤 지침 복구"
summary: "승인 구절 복원 구현과 실제 압축 준수 검증의 분리"
tags: [context, hooks, policy]
aliases: []
sources:
  - "repo:docs/guides/directive-context-recovery.md#sha256:945cab54172231c66a27bcf4fdd3c124307df6010238648c5b24e5a8ba219514"
  - "repo:docs/research/0.11.0-test9-qualification.md#sha256:4c05f52a6dd64ad669afaece59e3d0e639400d7f4976cb62fcc6f70a9ddb27b6"
  - "repo:docs/research/directive-context-host-acceptance-2026-09-27.md#sha256:58d39b1926a59a53388273f754b2fae0fbbe370d3ad6191a69dddaf3cf27bf9a"
  - "repo:docs/research/directive-context-implementation-0.11.0.md#sha256:02c4b554a1692c34491a1ce1c17b53ebe52881184422df4c944cf357f7e5bd5d"
  - "repo:docs/research/directive-context-instrumented-tests-2026-09-26.md#sha256:08116eae0696735baab034f95bd39481ff91cd024bfd994c8995da46dcf28d19"
links: [project-policy-enforcement]
reviewed_revision: "git:b90d51eb7d60c5f5f6b555d329cfef7800330c60"
status: active
---

# 반복 압축 뒤 지침 복구

- test.9: 승인 구절 4,096바이트 상한·경로 안내·파일 보호. 부모 전달 상태 공유·추가 모델 호출 제외
- 바뀐 원문 주입 금지, 철회 유지. 공개 훅 계약 세 운영체제 각 29개 통과
- Windows Codex·gpt-6-astra: 세 조건 각 5개 기준, 재개 3회·하위 작업 3개 확인
- 추가 안내 입력 2,239→526토큰(76.5% 감소), 명령 p95 증가 0.10%
- 예산 초과 실행의 실패 기록 유지, 관측된 제품 결과는 독립 오프라인 판정. 보편적 준수·과금 절감 보장 제외
- 유지관리자 결정: 이 시험 예산 초과는 0.11.0 출시 차단 사유에서 제외, 측정 차이는 실제 사용에서 추가 관찰. 사용량 모니터·향후 시험 예산의 면제 제외
