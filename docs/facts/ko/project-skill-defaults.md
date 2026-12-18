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
  - "repo:crates/hive-render/src/lib.rs#sha256:6c5675a0a2c2f73da0fa6dbd3df28209a5485dbdc4e5279234567e2daac36f65"
  - "repo:harness/project-setup/skill-suites.yml#sha256:ba348142434b1565b6c22af5cb9639076c0305a6304bf403fdb8aceea54e165e"
  - "repo:schemas/setup-answers.schema.json#sha256:2a9c6f94fdb1fb311fdb55437bde821dee17e17b9e33f593e9302b492f31f7d3"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 프로젝트 기본 스킬

daily-work의 명시된 기본 스킬 27개. user-setup·project-setup·custom-subagent-create·project-transition 기본 제외. 프로젝트 개별 선택·빈 선택 허용, user-setup 전역 전용. Wiki 비활성 시 지식 3개 제외. 정책 1의 이전 설치 추천·미지정 선택만 기본 전환 1회, 직접 고른 목록은 이름 변경표 적용 뒤 그대로 유지, 이후 사용자 선택 보존. 요청에 맞는 스킬 활용과 변경·게시 권한의 구분.
