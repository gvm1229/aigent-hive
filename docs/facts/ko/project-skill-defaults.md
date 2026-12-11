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
  - "repo:crates/hive-render/src/lib.rs#sha256:5fa7dcbd13f7ee572507ccad4feb53d7a8f9112d197de9046d1b67c2fdec79ea"
  - "repo:harness/project-setup/skill-suites.yml#sha256:ba348142434b1565b6c22af5cb9639076c0305a6304bf403fdb8aceea54e165e"
  - "repo:schemas/setup-answers.schema.json#sha256:3433328231cfe9da0c987e4bd972c5e914bad99bc8b2a6a6c551d9c89a443269"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 프로젝트 기본 스킬

daily-work의 명시된 기본 스킬 27개. user-setup·project-setup·custom-subagent-create·project-transition 기본 제외. 프로젝트 개별 선택·빈 선택 허용, user-setup 전역 전용. Wiki 비활성 시 지식 3개 제외. 정책 1의 이전 설치 추천·미지정 선택만 기본 전환 1회, 직접 고른 목록은 이름 변경표 적용 뒤 그대로 유지, 이후 사용자 선택 보존. 요청에 맞는 스킬 활용과 변경·게시 권한의 구분.
