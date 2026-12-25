---
schema_version: 1
pair_id: host-external-integrations
topic_slug: host-external-integrations
language: en
counterpart: ../ko/host-external-integrations.md
title: "Discord Integration and Cancelled Notion Proposal"
summary: "Discord notifications remain supported; the Notion canonical backend proposal is cancelled."
tags: [discord, integration, notion]
aliases: ["Host integration priority"]
sources:
  - "repo:crates/hive-cli/src/discord.rs#sha256:0ce56c5fee53526b4819f5660004adb5f3a5131172e5c5d6fecd359c7429229d"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:notify_held_run#sha256:259b95b34dcc3c50725c454ebeb5b2c4eb5f43a9b599cfd1fd6be05ae332eb46"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:parse_installed_config#sha256:f255e7b5edc7277d47875197c3e076d7c6066fb9f56c41d5c9a88b18a149db5a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_run_notification_context#sha256:98570ad8899bd713a5e1956b9bbd393f158c298960c5144eaac182866de40667"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_discord_webhook#sha256:f460e59ba8356a99cc1bd6a087dc356b603d8b2f4cb667f049b6196579636ef5"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:progress_contains_secret#sha256:74e0e5610ac1bfdd2b4d3c89951cb19424fcda0bc04df5861d96d00ede386a66"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_discord_channels#sha256:8d02d25644ee63b8e3825d88ffe5cc072df3407d035b1463691e90680bf69938"
  - "repo:docs/archive/plans/foundations/v0.10.0-notion-candidate.md#sha256:f863a6c59dde7c117e9b4b294cb0974e051ffca5970d830cfa75e50d9799dc4f"
  - "repo:docs/archive/plans/releases/0.9.0/discord-onboarding-v09.md#sha256:0ec4da03c54f86b6dc4c92ecc66e18d08bc4b34202235a89d4a13bd2c41ea50e"
  - "repo:docs/decisions/ADR-0018-notion-wiki-backend.md#sha256:6603786fd896bbcf38f0310f2ee655ffb19d20b8fbe637b6cd9f6db3f86c273d"
  - "repo:docs/research/discord-notion-host-integrations.md#sha256:7594a5942151639c937e3f311b39f67f7b73737df80aa9a5badc581a3662f85a"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:576e724a224f998ca7017df61369b763c07c2281a27768d2a97ff796487ec3ad"
  - "repo:schemas/user-setup.schema.json#sha256:ad11ec9576093655cdcb6b33cbbbaac7ff6cf6b8d030fc4a7ed247ee74364fff"
links: [knowledge-storage, orchestration-ownership]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Discord Integration and Cancelled Notion Proposal

Discord test and real usage alerts share a localized Markdown renderer; a test notice precedes
the real content. Sections cover usage, safe task details, and a resume instruction. Real alerts
omit raw prompts, session IDs, private paths, and credentials. One Discord bot, no webhook; the
token is read from the fixed `HIVE_DISCORD_BOT_TOKEN`. Setup stores the alert channel ID and
resumable non-secret answers.

The maintainer cancelled the Notion canonical backend proposal on 2026-10-05. Its old design
remains historical reference, not an upcoming v0.10 feature. This cancellation does not remove
the completed Discord integration or authorize deletion of existing product data.
