---
schema_version: 1
pair_id: agent-directive-ownership
topic_slug: agent-directive-ownership
language: ko
counterpart: ../en/agent-directive-ownership.md
title: "Agent 지침 단일 소유권"
summary: "Source·소비자 작업 규칙군의 단일 정본 연결, 새 version 미지정 개발의 활성 version 귀속, 크기·경로·투영·중복 예산 검사"
tags: [directives, routing, v0-10]
aliases: ["Directive 최적화"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:54f993c4403e7de3612efa12f499bbf1c3a957ee5893875cb0c50204505b1f40"
  - "repo:.agents/directives/04-documentation-state.md#sha256:468031856977484a5c5c39e1af40f4efbe7c953ded7bfc6fa7e4bdabcbc00d82"
  - "repo:AGENTS.md#sha256:6385f5f22634a8e51134d7310f4b5416820ed27f9419a9de206c97be26733861"
  - "repo:docs/architecture/agent-directive-ownership.md#sha256:c9ba6d31d4274da731672541cee9360104cb1d4e2ffd4d5e4eb09ab54714cab7"
  - "repo:harness/template/AGENTS.md.jinja#sha256:01a647f921a0db4d346c4f0304dbf8997c9c621f299f636873ca0253418366be"
  - "repo:scripts/check-agent-directives.py#sha256:8d85cd7f5db5641cb7fe327941e6c59ddf969eee76ff38401583115b025adfa6"
links: [agent-autonomous-continuation, artifact-boundaries, historical-project-base-coverage]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent 지침 단일 소유권

- 소스·소비자 `AGENTS.md`: 짧은 경로 안내, 세부 규칙군별 정본 하나
- 생성 진입점: 허용된 요약만 유지
- 정적 검사: 바이트 예산·대상 경로·현재 투영 일치·검토된 승인 언급 줄 목록·비허용 정규화 중복
- 과거 프로젝트·사용자 기준본: 바이트 불변
- 안정판 게시: 버전명을 포함한 명시 승인 필수
- 새 버전 미지정 개발: 활성 계획의 제품 버전·다음 번호 시험판 사용, 임의의 미래 버전 금지
- 지속할 저장소 에이전트 규칙: `.agents/directives/`, 계획 한정 규칙은 소유 계획에 기록. 호스트 개인 메모리에만 보관 금지(관리자, 2026-11-12)
