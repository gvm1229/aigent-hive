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
  - "repo:crates/hive-cli/src/discord.rs#sha256:5dedeea4350a72d5824aa065386d8fdadd060b01f14d0a9b5f638f74b49c0509"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:notify_held_run#sha256:259b95b34dcc3c50725c454ebeb5b2c4eb5f43a9b599cfd1fd6be05ae332eb46"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:parse_installed_config#sha256:f255e7b5edc7277d47875197c3e076d7c6066fb9f56c41d5c9a88b18a149db5a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_run_notification_context#sha256:98570ad8899bd713a5e1956b9bbd393f158c298960c5144eaac182866de40667"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_discord_webhook#sha256:f460e59ba8356a99cc1bd6a087dc356b603d8b2f4cb667f049b6196579636ef5"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:progress_contains_secret#sha256:3aa66d302d0e30a4fd89c75e3959f889714788f1daac2f85f86cc58ceffe033b"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_discord_channels#sha256:8d02d25644ee63b8e3825d88ffe5cc072df3407d035b1463691e90680bf69938"
  - "repo:docs/archive/plans/foundations/v0.10.0-notion-candidate.md#sha256:f863a6c59dde7c117e9b4b294cb0974e051ffca5970d830cfa75e50d9799dc4f"
  - "repo:docs/archive/plans/releases/0.9.0/discord-onboarding-v09.md#sha256:0ec4da03c54f86b6dc4c92ecc66e18d08bc4b34202235a89d4a13bd2c41ea50e"
  - "repo:docs/decisions/ADR-0018-notion-wiki-backend.md#sha256:6603786fd896bbcf38f0310f2ee655ffb19d20b8fbe637b6cd9f6db3f86c273d"
  - "repo:docs/research/discord-notion-host-integrations.md#sha256:7594a5942151639c937e3f311b39f67f7b73737df80aa9a5badc581a3662f85a"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:9ccb68942d899f4527d47090487b537934406b58980af98b962d3deb24404a40"
  - "repo:schemas/user-setup.schema.json#sha256:2ee02aafb2096bd515956b1161c04bdd93e4383334065564fb4d2e30653f50d1"
links: [knowledge-storage, orchestration-ownership]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Discord 연결과 Notion 후보 폐기

- Discord 시험·실제 사용량 알림: 같은 현지화 Markdown 구성, 시험 안내 뒤 실제 내용
- 사용량·안전한 작업 정보·재개 안내 구역, 빈 줄·이모지·굵은 제목 사용
- 실제 알림: 안전한 프로젝트·진행 정보만, 원문 요청·세션 ID·개인 경로·자격 증명 제외
- 봇 하나, webhook 없음. 토큰 변수 고정: `HIVE_DISCORD_BOT_TOKEN`
- macOS·Linux: 환경에 변수가 없으면 백그라운드 모니터·`hive doctor`·설정 완료가 로그인 셸에 그 변수 하나만 질의. 값의 저장·출력 없음
- 설정 저장: 알림 채널 ID와 비밀 없는 재개 답변
- 2026-10-05 사용자 결정: Notion 정본 후보 폐기. 과거 설계 참고 보존, 0.10의 예정 기능 주장 종료
- 완료된 Discord 연결·기존 제품 데이터와 별도 결정
