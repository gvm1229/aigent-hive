---
schema_version: 1
pair_id: host-external-integrations
topic_slug: host-external-integrations
language: ko
counterpart: ../en/host-external-integrations.md
title: "Discord 연결과 Notion 후보 폐기"
summary: "Discord 알림 유지, Notion 정본 후보 폐기와 과거 설계의 참고 보존."
tags: [discord, integration, notion]
aliases: ["Host integration priority"]
sources:
  - "repo:crates/hive-cli/src/discord.rs#sha256:6a726ece0cd3266757da1001b4f56d4d9b8a406f8e1afb4efe1502c698e62de4"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:ecad8e40e1f1d5971e2660bf3b5030b50259b5ca2e19cf35aa4525c859a47953"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:7bda1601f7afd11c1d616372462815b86d7da7bbb5d7cd2e81dabebba2ca840c"
  - "repo:docs/archive/plans/foundations/v0.10.0-notion-candidate.md#sha256:f863a6c59dde7c117e9b4b294cb0974e051ffca5970d830cfa75e50d9799dc4f"
  - "repo:docs/archive/plans/releases/0.9.0/discord-onboarding-v09.md#sha256:91a27ed57ddd259ac0a3270ee9242243f0a567bdae3fc756b90f76303c01c037"
  - "repo:docs/decisions/ADR-0018-notion-wiki-backend.md#sha256:160bc8bc434f1547e1fb3dad23902b740304323c800b92ece62ccda10a61114e"
  - "repo:docs/research/discord-notion-host-integrations.md#sha256:5b26108090c75343964f5452c3b7fd20a1df6300feda8561847bad6feb1748b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:a1ff37ac4c6e7dcfbe2c536f385b80d4c58b03fb9506a1fe905acbe6f46fa15a"
  - "repo:schemas/user-setup.schema.json#sha256:4512fd486cee98122ad6f539fd670f5a29c5aa0dd0f8a7824ab24e138a1b3404"
links: [knowledge-storage, orchestration-ownership]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Discord 연결과 Notion 후보 폐기

- Discord 시험·실제 사용량 알림: 같은 현지화 Markdown 구성, 시험 안내 뒤 실제 내용
- 사용량·안전한 작업 정보·재개 안내 구역, 빈 줄·이모지·굵은 제목 사용
- 실제 알림: 안전한 프로젝트·진행 정보만, 원문 요청·세션 ID·개인 경로·자격 증명 제외
- 봇 하나, webhook 없음. 토큰 변수 고정: `HIVE_DISCORD_BOT_TOKEN`
- 설정 저장: 알림 채널 ID와 비밀 없는 재개 답변
- 2026-10-05 사용자 결정: Notion 정본 후보 폐기. 과거 설계 참고 보존, 0.10의 예정 기능 주장 종료
- 완료된 Discord 연결·기존 제품 데이터와 별도 결정
