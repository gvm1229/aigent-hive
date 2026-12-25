---
schema_version: 1
pair_id: skill-retirement-migration
topic_slug: skill-retirement-migration
language: ko
counterpart: ../en/skill-retirement-migration.md
title: "Skill 폐기 migration"
summary: "모든 지원 predecessor의 authenticated retired Skill artifact를 direct 0.10.0 upgrade에서 제거하고 foreign bytes는 activation conflict로 보존하는 계약"
tags: [migration, skills, upgrade, v0-10]
aliases: ["Retired Skill cleanup"]
sources:
  - "repo:.github/workflows/release-publish.yml#sha256:b7190f3817be0ef49b686dc10bc48e072609691f0c4b6ec4b968452010187a60"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files#sha256:6086af0fb3452c80a040592acf64be9f555ba5293d411f49ef2f8bf42d1bdbbc"
  - "repo:crates/hive-cli/src/user_install.rs#fn:retired_skill_artifact_paths#sha256:f518bba7593e3e4fe6740661b98c960f1e712e996d49d46aba1a9d48c086de8a"
  - "repo:docs/archive/plans/skill-retirement-migration-0.10.0.md#sha256:e66efa519b656dc8cd7f8882fca55f3ba5f25383c305b7fd231dc991462415f9"
  - "repo:docs/decisions/ADR-0020-0.10.0-product-scope.md#sha256:ad9cb8515b898f2af4e7f196fcb5e9d147dede8f61b35df7987a79de511eaf56"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/release/stable-skill-ledger.yml#sha256:d15076f750eaaac8c4d4b592c17e90e93a57c88a8d9fb43a2c3651ebdbd763d2"
  - "repo:scripts/check-stable-skill-ledger.py#sha256:0aa6a3582d31854106dd69d7faf05072a9027a3e3cfa707e00fce43b7090de58"
links: [global-onboarding, v0-10-product-scope, verified-workflow]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Skill 폐기 migration

- Direct jump: 중간 release 순차 설치 없음
- Stable registry: npm `0.8.0`, npm·GitHub `0.9.0–0.9.5` 영구 coverage와 future stable publication 전 snapshot append
- 구현 증거: Stable tag plugin 기준본·digest registry와 18개 `0.9.x` direct-jump 조합
- 게시 gate: npm·GitHub 공개 stable 합집합·target·compatibility epoch exact parity
- lifecycle ledger: `0.10.0` rename·merge의 version·직접 replacement·collision fail-closed
- 자동 제거: Exact authenticated Hive Skill·host projection·manifest entry·empty directory
- Local edit: Safe merge 가능
- Foreign·unknown bytes: 삭제 없이 conflict와 새 release activation 금지
- 성공 invariant: Discoverable retired Skill `0건`
