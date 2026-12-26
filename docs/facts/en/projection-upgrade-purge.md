---
schema_version: 1
pair_id: projection-upgrade-purge
topic_slug: projection-upgrade-purge
language: en
counterpart: ../ko/projection-upgrade-purge.md
title: "Authenticated Projection Upgrade Purge"
summary: "Hive removes retired Skills and replaces direct safety or ownership conflicts only after authenticating the prior Hive projection."
tags: [consumer-harness, preservation, skills, upgrade]
aliases: ["PUG93"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:e2d349aef48a649714a32218cea4b4918823e6e3ac244f10f82bcf05c45f7f8c"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prune_empty_project_skill_ancestors#sha256:8225d005f4773bf13d21e73948f23b7ed35b2352d0827f3605a6ab83beb9b83d"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:remove_empty_project_owned_dir#sha256:038133a50ca445602e1d0e59dac4bd7107f5eefac8ffc2904f81d44a9ed11fea"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files_complete#sha256:4bf8d0dbab645c9ae06087753a9de9c810ea71c5b6c0201b507437d6c5ff9c8d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:retired_skill_artifact_paths#sha256:f518bba7593e3e4fe6740661b98c960f1e712e996d49d46aba1a9d48c086de8a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:authenticated_retired_user_skill_files#sha256:73e11f0bfdea3031509a087ecf9564bbda0a0ebe4e2f3913473e6c2086a692f3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:d3725cff994b08241a3d6c1363bf39be3a893e94eacf5e3c1f81cad5b3b325c3"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:1398e151925f7e129c1d782c438703cbf679f3d5d2a5f9693c502bd5ae4fd3e5"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:aa49660e79cc300ae1fb6095ed80ccf0b46030d8a8f8943f243876ac71617188"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:0a9a9f0841431332d6d77a2a2bf2e2d458976626493925e2f1291365f5420528"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
