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
  - "repo:.agents/directives/01-behavior.md#sha256:5696381c97edd33d9928fee585ead360cd2584848283871ad4b9f4fa15160680"
  - "repo:.agents/directives/04-documentation-state.md#sha256:798e2138c299eab89cc2b4ad34b64c3873cc46da336ef8404488dd88d146e9b7"
  - "repo:AGENTS.md#sha256:abb23f07b94040bdd5b258c586aa83189eae6d5ea31daf57890469365b71e504"
  - "repo:docs/architecture/agent-directive-ownership.md#sha256:24289d1edc8a30a33cee4d84ba678e840375e2ef02f11cf02b6fa5c70802d929"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:scripts/check-agent-directives.py#sha256:6301fbfe5a46c61e62757a185172a2bafe8dcd7b42c7140f1aafb2e78ba54a08"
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
