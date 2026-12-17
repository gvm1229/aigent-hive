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
  - "repo:README.md#sha256:dd3cd568ab53e68fbfd618569e842680e8809c2ec65060fe4b387a3e30bfe1e7"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:5414bd2514c02e2a6a9ef3f0e6d8073165dec0cec376845e515a7d8a8e433922"
  - "repo:crates/hive-core/src/preferences.rs#sha256:38e76fc0710c4364a59a1cdd9eda55393aeb1391538c5c3c3dafe30609890fe5"
  - "repo:docs/archive/plans/foundations/native-usage-sensor.md#sha256:231e96967c32029d539eb82f245399e37156a43c2028be8a01a51215a5455807"
  - "repo:docs/archive/plans/foundations/usage-guard-policy.md#sha256:4b99d1f046ff56eeb9102b99dec4e88226ca2cdfa4947bb233c9a5c541a19172"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:2253508f42511c793d5e96739eb3316d149e8112736926e6c04199232cf7326a"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:422649ef3ca475aca9e3a86a2ddd2bbbb3895221d7bc39fe4417010664dee47f"
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:f8a6a0fd934528e28459007ec17804d12096e341ba015a3c2b59aa19c3bf8c6a"
  - "repo:harness/user-setup/catalog.yml#sha256:d72b7ef45b95e9ec168d058910c9849ebf27c505727e6288941baf8410995ec9"
  - "repo:schemas/user-setup.schema.json#sha256:ca6b5bfa76910be6a5abd35262b34bfedaa06d16eaf7e00ce98ea3a4033e6100"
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
