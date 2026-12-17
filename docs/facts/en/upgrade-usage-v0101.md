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
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:71707c2f7956c5cfb8aa2255d85694091b28547bc2cadbd6f82b196830ead24e"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:1714f46148d8a20d35f145f725fa6fe5fd7e890edefa7f7e1b1861ee07e7c4ff"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:a5aa68504f3295c251a8d8f4661224a3653e13cc81636d172d18b001b0614021"
  - "repo:crates/hive-projection/src/lib.rs#sha256:b2388bd77861ce67f52ca8e0cfda01810d0f960099fbcc8c2596aad6399b186a"
  - "repo:crates/hive-render/src/lib.rs#sha256:ad9d6b7ca2ce56855e05b1330ad6aa9643de1be436e24152b374d42ef7afeb9f"
  - "repo:docs/guides/installed-usage-guard.md#sha256:73d75408b9efaf4bc09f2862bb851a04a012e3dc5623c22c3fa5efd79f4b7caf"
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
