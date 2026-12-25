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
  - "repo:README.md#sha256:1e9669bc1cddf0ebbe5d87072a24d7f571ad76701617f79de4b65e669a73c89a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:apply_planned_user_projection#sha256:09060dcd5b2a4ff1dbc7a131030a23da0035fba095204309cc10e4196a53a85a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:authenticated_retired_user_skill_files#sha256:73e11f0bfdea3031509a087ecf9564bbda0a0ebe4e2f3913473e6c2086a692f3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:de0899e40d65d5e17948a507afce719418a58b9fdce97f8d6001f1dc8ce535b1"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:8ea3734d8023e1a6ac380d6bac05db98dfad6326ddc3bcfd21282fa53fc1e173"
  - "repo:crates/hive-core/src/preferences.rs#sha256:2d1fea50fb62354572463b22618bbb6b568fe94b0eadb5d5e8d411b68a7d3894"
  - "repo:docs/archive/plans/foundations/native-usage-sensor.md#sha256:2e6d126feebf2e79c2f0ebeb93e54e73aaf01181f516002743dbcbb21c7381de"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:38b61ed35a07f2b2eb3d48bd4ea3e81375b70eb0687d020c1289506b17061895"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:c0bef8122a52745038e9f3ee77139afa94c7083ae49e6f6eb2287ae1cfe80513"
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:576e724a224f998ca7017df61369b763c07c2281a27768d2a97ff796487ec3ad"
  - "repo:harness/user-setup/catalog.yml#sha256:4df5019bdfc22b0356c72820cfb1665a920e7459cec65e9ca9f6b3df192ef60d"
  - "repo:schemas/user-setup.schema.json#sha256:ad11ec9576093655cdcb6b33cbbbaac7ff6cf6b8d030fc4a7ed247ee74364fff"
links: [project-onboarding, test-distribution, usage-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Global Onboarding

- Before 0.14.0, quick setup recommended a 20% remaining threshold; custom setup asked.
- 0.14.0: existing choices and unknown origins receive CLI review; unattended updates preserve choices.
- CodexBar stays hidden until a confirmed native failure and separate consent.
- Setup, update and uninstall keep the current Skill closure, prune authenticated retired empty shells, and preserve knowledge, preferences and foreign bytes.

- Supplied choices fill only answers in the CLI-provided `answer_patch_template`, preserving its kind and schema version; pass the saved file with `--answers`. Never infer choices or invent field keys from labels.
