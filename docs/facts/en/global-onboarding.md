---
schema_version: 1
pair_id: global-onboarding
topic_slug: global-onboarding
language: en
counterpart: ../ko/global-onboarding.md
title: "Global Onboarding"
summary: "New 0.14.0 setup disables automatic usage stops and reviews existing choices while preserving user data."
tags: [bootstrap, onboarding, setup]
aliases: ["User setup"]
sources:
  - "repo:README.md#sha256:dc2c1e084950d1e629f2b29474c27db397fcc8cb98819c2b62a4de3469353583"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:apply_planned_user_projection#sha256:2a2dcb993d2e106bac22820d84956a5a4adc549e7f0df727e899de9699b97217"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:authenticated_retired_user_skill_files#sha256:73e11f0bfdea3031509a087ecf9564bbda0a0ebe4e2f3913473e6c2086a692f3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:38e0f5104cf9ed34e183d448767f078595875c191ad029bbf5431e0a93bdf902"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:1e8686f4627875ef535b895f6d7576945d6815c0fe59c998d55c6d8981be849d"
  - "repo:crates/hive-core/src/preferences.rs#sha256:51f6b74be7fb0897e555ddb78bc2e1a0125bba799c510668190ff532772b0859"
  - "repo:docs/archive/plans/foundations/native-usage-sensor.md#sha256:231e96967c32029d539eb82f245399e37156a43c2028be8a01a51215a5455807"
  - "repo:docs/archive/plans/foundations/usage-guard-policy.md#sha256:4b99d1f046ff56eeb9102b99dec4e88226ca2cdfa4947bb233c9a5c541a19172"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:2253508f42511c793d5e96739eb3316d149e8112736926e6c04199232cf7326a"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:422649ef3ca475aca9e3a86a2ddd2bbbb3895221d7bc39fe4417010664dee47f"
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:harness/user-setup/catalog.yml#sha256:4df5019bdfc22b0356c72820cfb1665a920e7459cec65e9ca9f6b3df192ef60d"
  - "repo:schemas/user-setup.schema.json#sha256:20712d7df200e581535c66962f31b0ea61de824526c6b1e2ceae74d4904cd1c2"
links: [project-onboarding, test-distribution, usage-guard-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Global Onboarding

- Before 0.14.0, quick setup recommended protection at 20% remaining; custom setup asked.
- New 0.14.0 setups disable automatic stops. Existing choices and unknown origins receive CLI review; unattended updates preserve choices.
- CodexBar stays hidden until a confirmed native failure and separate consent.
- Setup, update and uninstall keep the current Skill closure, prune authenticated retired empty shells, and preserve knowledge, preferences and foreign bytes.

- Supplied choices fill only answers in the CLI-provided `answer_patch_template`, preserving its kind and schema version; pass the saved file with `--answers`. Never infer choices or invent field keys from labels.
