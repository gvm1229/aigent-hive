---
schema_version: 1
pair_id: upgrade-usage-v0101
topic_slug: upgrade-usage-v0101
language: en
counterpart: ../ko/upgrade-usage-v0101.md
title: "Harness Upgrade and Usage Policy Repair in 0.10.1"
summary: "0.10.1 authenticates historical project state before migration and rechecks changed usage thresholds without disabling the guard."
tags: [migration, project-upgrade, usage, v0-10-1]
aliases: ["0.10.1 upgrade repair"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:authenticate_historical_base#sha256:f862afeb71965129d43dce64e232d528ab8182b0e84992675dbaa9bbdd515fa0"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:e2d349aef48a649714a32218cea4b4918823e6e3ac244f10f82bcf05c45f7f8c"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:check_captured_inner#sha256:ddc723efa57e2f294d052ccbb5190aca3e4d5a4e9f541d1f4bf2d966c914a5ed"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_policy_digest#sha256:cec0a10e6257e05b21d3a749c837e5de4cd5593c426c44c7ace3ff6cc1bf64ef"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files#sha256:6086af0fb3452c80a040592acf64be9f555ba5293d411f49ef2f8bf42d1bdbbc"
  - "repo:crates/hive-projection/src/lib.rs#sha256:b507a71b1f600ff3caeedd641efd263101de3084c853724dd213a6a9a557147b"
  - "repo:crates/hive-render/src/lib.rs#fn:historical_project_upgrade_candidate_in#sha256:9097888b561211ab262d470a8d437b9e1f22b46ac0c89dabf542c4fc77133323"
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:295367ae57095a31a6395f0f36705cb13d5be7753f92c3103c2d354c60887e35"
  - "repo:crates/hive-render/src/lib.rs#fn:project_upgrade_candidate_impl#sha256:31343a7be38268a6aea530d88626944dfc911700abffa0b6e301142dcaab6aab"
  - "repo:docs/guides/usage-monitor.md#sha256:fa1f343edc365693b1d4b35368dfb747f7a02e170521c62502d114bca685d4e4"
  - "repo:docs/releases/0.10.3.md#sha256:94a75051e50352ff04de8e649b8382db81ee5b6b2ea95276203bdddeedcc2ea8"
  - "repo:harness/project-bases/registry.yml#sha256:6e9425b04b25538acca9e51671d3218789a5d42a44c89a79d9e97c69f06246d3"
links: [historical-project-base-coverage, skill-retirement-migration, usage-monitor-targets, usage-thresholds]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Harness Upgrade and Usage Policy Repair in 0.10.1

- Project upgrade: authenticate historical full base, migrate state, then render current output.
- Skill selection: allow declared lifecycle merges; reject duplicates, unknown ids, and tamper.
- `0.9.5`: `iterative-execution|ralph-loop` becomes one `verified-workflow`.
- Registry: exact project/user digests and generated published-prerelease overlay chains, including frozen `v0.10.0` release bytes.
