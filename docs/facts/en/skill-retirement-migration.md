---
schema_version: 1
pair_id: skill-retirement-migration
topic_slug: skill-retirement-migration
language: en
counterpart: ../ko/skill-retirement-migration.md
title: "Skill Retirement Migration"
summary: "A successful direct 0.10.0 upgrade removes authenticated retired Skill artifacts from every supported predecessor while preserving foreign bytes through a blocking conflict."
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

# Skill Retirement Migration

The historical registry permanently covers every npm or GitHub stable release (`0.8.0` and
`0.9.0` through `0.9.5`) and must append each future stable snapshot before publication. The
`0.10.0` updater authenticates historical Skill bytes directly; it does not install every
intermediate release.
The lifecycle ledger requires version and direct replacement for each 0.10.0 rename or merge.
Exact Hive-owned retired files, host projections, manifest entries, and empty
directories are removed atomically with canonical activation. A safe local merge is permitted.
Unknown or foreign bytes are preserved and block successful activation, so no successful upgrade
leaves a retired discoverable Skill.
