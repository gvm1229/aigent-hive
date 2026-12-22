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
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:fd9c9480eab61d00bb2d68123ee4f26f9ecef79c0a5d0960dc603f3103eb6207"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_policy_digest#sha256:3370b92955471d0e32014a63101b52c242841f56b7c070529454650a9680a3df"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:enforce_captured_inner#sha256:cce314e9541dfd55d28016f19054cb8fe0b32ae376eeda57de940d7501c79968"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:halt_recheck_reason#sha256:99beff787817ad30a5e428bab24f776df34e9797a1ed661d48c02200b61e4781"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files#sha256:6086af0fb3452c80a040592acf64be9f555ba5293d411f49ef2f8bf42d1bdbbc"
  - "repo:crates/hive-projection/src/lib.rs#sha256:bd2038d983cbef43f0646f3b56fe3a69805ae18bc48a29a4bc8489c3a9df55d4"
  - "repo:crates/hive-render/src/lib.rs#fn:historical_project_upgrade_candidate_in#sha256:9097888b561211ab262d470a8d437b9e1f22b46ac0c89dabf542c4fc77133323"
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:92ef3ae803dded2f039ace58122a9c1c8ee7d4021260a40147b30d0ca8a5f1d0"
  - "repo:crates/hive-render/src/lib.rs#fn:project_upgrade_candidate_impl#sha256:31343a7be38268a6aea530d88626944dfc911700abffa0b6e301142dcaab6aab"
  - "repo:docs/guides/installed-usage-guard.md#sha256:bef54e5c2e90a5221065161d76b4084f50ed14a653bf03b86ec08ae6e4daac3a"
  - "repo:docs/releases/0.10.3.md#sha256:94a75051e50352ff04de8e649b8382db81ee5b6b2ea95276203bdddeedcc2ea8"
  - "repo:harness/project-bases/registry.yml#sha256:6e9425b04b25538acca9e51671d3218789a5d42a44c89a79d9e97c69f06246d3"
links: [historical-project-base-coverage, installed-usage-guard, skill-retirement-migration, usage-guard-thresholds]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Harness Upgrade and Usage Policy Repair in 0.10.1

- Project upgrade: authenticate historical full base, migrate state, then render current output.
- Skill selection: allow declared lifecycle merges; reject duplicates, unknown ids, and tamper.
- `0.9.5`: `iterative-execution|ralph-loop` becomes one `verified-workflow`.
- Registry: exact project/user digests and generated published-prerelease overlay chains, including frozen `v0.10.0` release bytes.
- Usage halt: bind the effective policy digest and recheck a changed threshold in the same session.
- Recheck: remove the exact old halt on allow; replace it on limited or unknown; no guard disable.
- The old same-process recovery limit was superseded by 0.10.3 remeasurement; 0.11.0 reset acknowledgement is separate.
