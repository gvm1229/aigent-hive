---
schema_version: 1
pair_id: verified-execution-evidence
topic_slug: verified-execution-evidence
language: ko
counterpart: ../en/verified-execution-evidence.md
title: "검증형 실행 적용·종료 근거"
summary: "작업에 연결된 생성·검증 근거로 실행 적용 판정, 개별 재시도 중단과 전체 완료 구분"
tags: [orchestration, skills]
aliases: []
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:.agents/directives/references/run-closure.md#sha256:38980a987cadcfe6457e446f879111f0116638f01b502feaa16bfff933aa6a2f"
  - "repo:harness/project-bases/0.16.1/skills/verified-workflow/SKILL.md#sha256:f06e29b9f7738d4ef33c16bd45fea4844e9408b87ee287c611d152d2f6c76cf6"
links: [host-neutral-continuation, verified-workflow]
reviewed_revision: "git:55b0498374de1a10818ab15b2b0eda5fbb4a645d"
status: active
---

# 검증형 실행 적용·종료 근거

지침 교정: 작업에 연결된 생성·검증 영수증이 실제 실행 적용의 선행 근거.
재시도 중단과 전체 종료 구분. 명령 성공 대신 종료 가능 여부와 현재 기준 확인.
소스 작업은 소스 정책 적용, 루트에 소비자 실행 상태 생성 금지.
지원되는 격리 실행 연결이 없으면 검증형 실행 적용 주장 없이 소스 계획에 따라 지속.
지침만으로 호스트의 최종 응답 차단 증명 불가.
