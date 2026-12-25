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
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:bab0775e235e4118352e846c1c6642a237b067fc23c40b1f5aef05dfea9e56dd"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prune_empty_project_skill_ancestors#sha256:bab04b91b894b8ab1327deb880215f7d2878ee60660d8ea2ab84dab3c2d5e243"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:remove_empty_project_owned_dir#sha256:90950286bc0a910859e71e55c995c0dad3447b2d02498131dd480d0eb5c82678"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files_complete#sha256:4bf8d0dbab645c9ae06087753a9de9c810ea71c5b6c0201b507437d6c5ff9c8d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:retired_skill_artifact_paths#sha256:f518bba7593e3e4fe6740661b98c960f1e712e996d49d46aba1a9d48c086de8a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:authenticated_retired_user_skill_files#sha256:73e11f0bfdea3031509a087ecf9564bbda0a0ebe4e2f3913473e6c2086a692f3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:1e8686f4627875ef535b895f6d7576945d6815c0fe59c998d55c6d8981be849d"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:a9b7733f90a5cfc9fb8200969e903899231cee3da4e5b6fb9cd1886eadd2bd74"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:0e4991744d3706f26f4ba05b0c77bece28409f1dbbbb0488f44806ba91bc9ee8"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:ffff2caba224d5b73efefb9094f4579fd5d636f1ad0a8379b6a022308022b5bd"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
