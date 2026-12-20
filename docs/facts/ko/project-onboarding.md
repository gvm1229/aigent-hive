---
schema_version: 1
pair_id: project-onboarding
topic_slug: project-onboarding
language: ko
counterpart: ../en/project-onboarding.md
title: "프로젝트 설정"
summary: "refresh의 감지 사실 갱신과 기록된 종류 선택 보존."
tags: [onboarding, project]
aliases: ["프로젝트 설정"]
sources:
  - "repo:crates/hive-render/src/lib.rs#fn:refresh_project_profile#sha256:24d8efb3cbf3899c30c22a47f3983abd7c9969b9a2ffd376414160cbbf76c426"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_effective_project_preferences#sha256:03f145520f26c7d71dcc013a8b4989dc9f74390bfa78280fc8a6d2e121f90807"
  - "repo:docs/decisions/ADR-0009-user-plugin-project-knowledge-boundary.md#sha256:68d3ff4ada0f4f64af24a1f11b881c51ae650de438af02c7bf0b84a459c5cc0f"
  - "repo:docs/research/overhaul/OV151-007.md#sha256:a1c37552749a42dc7e48ec0e2ae329af4e3c184a1340f2f5f6a72f240a2b9776"
links: [global-onboarding, shared-index]
reviewed_revision: "git:43a894eb75b9fb5bd6327d47d97ce3665fa7a6e3"
status: active
---

# 프로젝트 설정

전역 선택 상속과 미해결 필수 질문 뒤 쓰기 미리보기. 0.15.1 소스 refresh의 명시·수락·현재 버전 기본 종류 결정 보존. 결정 부재 또는 0.15.1 이전 미확인 기본값만 general에서 coding으로 이전, 감지 사실 갱신과 제안 표시. Windows 소스 회귀 시험의 선택 보존 증명, 세 OS 공개 수용·실제 호스트 Skill 발견 미검증. 이전 30종 구현 측정의 연결된 단계 근거 보존. 요청 배경: 단계 4 검토 수정.
