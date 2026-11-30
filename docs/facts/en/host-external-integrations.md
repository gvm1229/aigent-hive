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
  - "repo:crates/hive-cli/src/discord.rs#sha256:651d34d4c0887abaddb2da354793025042681b086ab24b4af926c5aa54224f15"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:a3dc7d6802ea2f801ad404d53975263ddc4ecf7b520710dd0b87e135b5ae7043"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:39d2e4840d39e3789748c61f061b6a03ecb27f30dc6668e6df9f1aadd7a23994"
  - "repo:docs/archive/plans/foundations/v0.10.0-notion-candidate.md#sha256:f863a6c59dde7c117e9b4b294cb0974e051ffca5970d830cfa75e50d9799dc4f"
  - "repo:docs/archive/plans/releases/0.9.0/discord-onboarding-v09.md#sha256:91a27ed57ddd259ac0a3270ee9242243f0a567bdae3fc756b90f76303c01c037"
  - "repo:docs/decisions/ADR-0018-notion-wiki-backend.md#sha256:160bc8bc434f1547e1fb3dad23902b740304323c800b92ece62ccda10a61114e"
  - "repo:docs/research/discord-notion-host-integrations.md#sha256:5b26108090c75343964f5452c3b7fd20a1df6300feda8561847bad6feb1748b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:005f05fa4631834f57fd4e8524e51a839d030e88ad1cf193c831a176fce03848"
  - "repo:schemas/user-setup.schema.json#sha256:a49945b801c7ed61b903f6cbe0d438bc614fb6728fcc59a64ec85f7dbecdfbb5"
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
