---
schema_version: 1
pair_id: project-skill-defaults
topic_slug: project-skill-defaults
language: ko
counterpart: ../en/project-skill-defaults.md
title: "프로젝트 기본 스킬"
summary: "프로젝트 기본 스킬"
tags: [directive, project, skill]
aliases: []
sources:
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:92ef3ae803dded2f039ace58122a9c1c8ee7d4021260a40147b30d0ca8a5f1d0"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_effective_project_preferences#sha256:03f145520f26c7d71dcc013a8b4989dc9f74390bfa78280fc8a6d2e121f90807"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_project_skill_selection#sha256:1032e5fa597319fe6724dd6c863d1e982dd4ca827887a1c473fa46beb0cce6b6"
  - "repo:harness/project-setup/skill-suites.yml#sha256:e4c953abd8952517d53f9f7aa575db4968790d30e8ca98e793f1738853a9d075"
  - "repo:schemas/setup-answers.schema.json#sha256:c6b95f963918669f87a8a97a2e5136b4d542c879d6eecc0ed5c72b9f9425ba8a"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 프로젝트 기본 스킬

daily-work의 명시된 기본 스킬 30개. user-setup·project-setup·custom-subagent-create·project-transition 기본 제외. 프로젝트 개별 선택·빈 선택 허용, user-setup 전역 전용. Wiki 비활성 시 지식 3개 제외. 정책 1의 이전 설치 추천·미지정 선택만 기본 전환 1회, 직접 고른 목록은 이름 변경표 적용 뒤 그대로 유지, 이후 사용자 선택 보존. 요청에 맞는 스킬 활용과 변경·게시 권한의 구분.
