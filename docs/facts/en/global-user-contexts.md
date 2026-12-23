---
schema_version: 1
pair_id: global-user-contexts
topic_slug: global-user-contexts
language: en
counterpart: ../ko/global-user-contexts.md
title: "Global User Contexts"
summary: "Global setup stores multiple user contexts as background only and preserves Korean product terms."
tags: [bootstrap, communication, onboarding]
aliases: ["User contexts", "User profile"]
sources:
  - "repo:README.md#sha256:dc2c1e084950d1e629f2b29474c27db397fcc8cb98819c2b62a4de3469353583"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_single_profile#sha256:6fdf8db3c341e166bbc40cbed15cbfc57ae7779181acc6b45c8e2c9495cd9783"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:c8b8714010dc8fb30ea10a51069b12dda8cc134927e102900e933938c29e763d"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_profile#sha256:039e372b93170975ee6b9b1afc640597a9d0be341f385c9217d48be80fe576b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:harness/user-setup/catalog.yml#sha256:bfb06a8d415fac48b722c5e13cffb062b95879a55920c97a16e652492bec574d"
  - "repo:schemas/user-setup.schema.json#sha256:31bbef58f50f9e8b2478243af1b2b48dec5cc1b760d67ed1b87449e305c43bfc"
links: [global-onboarding, language-consistency]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Global User Contexts

Global setup stores any combination of web development, game development, and general knowledge
work, plus an optional short description. They describe the user, never a project workflow,
implementation choice, delivery priority, or Skill selection.

All built-in Skills are the default; users may instead toggle individual Skills. A saved legacy
single profile migrates to its matching context; a legacy custom profile retains its description.
Korean setup keeps `Skill`, `Wiki`, and host names as product terms: never translate `Skill` as `기술`.
