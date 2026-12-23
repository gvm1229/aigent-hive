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
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:fd9c9480eab61d00bb2d68123ee4f26f9ecef79c0a5d0960dc603f3103eb6207"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prune_empty_project_skill_ancestors#sha256:bab04b91b894b8ab1327deb880215f7d2878ee60660d8ea2ab84dab3c2d5e243"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:remove_empty_project_owned_dir#sha256:90950286bc0a910859e71e55c995c0dad3447b2d02498131dd480d0eb5c82678"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files_complete#sha256:4bf8d0dbab645c9ae06087753a9de9c810ea71c5b6c0201b507437d6c5ff9c8d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:retired_skill_artifact_paths#sha256:f518bba7593e3e4fe6740661b98c960f1e712e996d49d46aba1a9d48c086de8a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:authenticated_retired_user_skill_files#sha256:73e11f0bfdea3031509a087ecf9564bbda0a0ebe4e2f3913473e6c2086a692f3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:9706412bf993d844e040e6e26f1f60afc63a26a00637a42148be86034d2c33e8"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:e0ba936b3097f564589fdc0b8d587ee83dbbca831115d94d2676dcb0037788a1"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:f61e2346153593f4a98cf79e29dea3f7061490c535624a7a53a648c236434d20"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
