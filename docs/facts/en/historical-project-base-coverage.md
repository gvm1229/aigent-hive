---
schema_version: 1
pair_id: historical-project-base-coverage
topic_slug: historical-project-base-coverage
language: en
counterpart: ../ko/historical-project-base-coverage.md
title: "Historical Project Base Coverage"
summary: "A declared project upgrade source range requires exact authenticable full bases and matrix acceptance."
tags: [migration, project-upgrade, regression, release]
aliases: ["Historical base parity"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:authenticate_full_historical_base#sha256:5c1f667a4bdd8e09f3c1723448356ff2223ad525c934fff7d1baf5736ee06046"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:authenticate_historical_base#sha256:f862afeb71965129d43dce64e232d528ab8182b0e84992675dbaa9bbdd515fa0"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:render_override_ledger#sha256:174a52fcec6ce9c1427219913d93acada22a950b2c1fe8bf567bd1b1c17fe715"
  - "repo:crates/hive-cli/tests/historical_project_upgrade.rs#sha256:e5e7e6717f18d6eef3bcfe330d7b2301675144866147ad5ef2ef731b13eef616"
  - "repo:crates/hive-render/src/lib.rs#fn:frozen_project_base_0_8_or_0_9#sha256:8129a22287a7f87eba344bca5985d6e26e94f6f15d9a25396695d0a06617bddd"
  - "repo:crates/hive-render/src/lib.rs#fn:historical_project_upgrade_candidate_in#sha256:9097888b561211ab262d470a8d437b9e1f22b46ac0c89dabf542c4fc77133323"
  - "repo:crates/hive-render/src/lib.rs#fn:requires_full_historical_project_base#sha256:cf5ea83a2a4e060cbc21da4aa7615940a0828e9c588511f157bff8921777a278"
  - "repo:docs/archive/plans/releases/0.9.5/release-0.9.5-stable-publication.md#sha256:70ed823701fa0ae8be728d97b8705846f0eaa50e6e8758425d439bfee4d1334c"
  - "repo:scripts/accept-public-hive.py#sha256:3dee15eea5f5f82f69de233c8190a7da747204ae762e27d4e8f3c6ef1d48f42d"
  - "repo:scripts/check-project-base-coverage.py#sha256:8a7367a4eb3fefaa7ddea3089c890855a86ff919e71674b8ca66bafcf20bdc4e"
  - "repo:scripts/qualify-project-predecessors.py#sha256:227bcd80853e71590a04e69c811ae15c98cce6357a46c4767ee140f34c8bfd79"
links: [projection-upgrade-purge, update-transaction, version-policy]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Historical Project Base Coverage

The 0.9.2 marker uses its stored Markdown backend; one apply records local overrides.
A read-only PortareFolium copy passed scan, preview, apply, validate, preservation and
tampered-ledger rejection. REL95-004 records 0.9.5-test.15 acceptance; test.4 is not pending.
That historical evidence does not qualify 0.11.0.

Every public stable predecessor since 0.9.1 must have a migration route and an authentic
old-CLI fixture. Missing releases fail candidate gates. Windows verified all nine predecessors
through 0.10.3 for upgrade, local preservation, rollback and interrupted recovery to 0.11.0.
This does not prove every historical setting combination. Public binaries exclude failure injection.
