---
schema_version: 1
pair_id: human-cli-output
topic_slug: human-cli-output
language: en
counterpart: ../ko/human-cli-output.md
title: "Human CLI Output"
summary: "User-facing commands use readable defaults while explicit machine protocols retain their contracts."
tags: [cli, compatibility, output]
aliases: ["human-readable CLI"]
sources:
  - "repo:.agents/directives/02-architecture.md#sha256:2cbc5fcb7025df02b59414348c870af07926fde210465cbfc06f13bb8133df2d"
  - "repo:crates/hive-cli/src/human_output.rs#sha256:c825ae978f2734cd2b62eebffac8b4ddf52b16c5503d5318cc7dd12c63f6a84a"
  - "repo:crates/hive-cli/src/main.rs#fn:check_target#sha256:de56a9256f885875ca5e72faa3b23e7e086edcf5328d14d3db3945d8d96ad304"
  - "repo:crates/hive-cli/src/main.rs#fn:dispatch#sha256:ff5b9b15f8f39de32c57e210d877f2207a8f2974ca8d3f7a611bba0ee6c3b6c9"
  - "repo:crates/hive-cli/src/main.rs#fn:doctor#sha256:c4717cc74f1404f7900e21bff200061e4c21cc9ea6ab9b49b1907baa765c2c7f"
  - "repo:crates/hive-cli/src/main.rs#fn:run_human#sha256:bddcb2bdb5bf00bc133ef136a76fe955969ddbbc8ec60e696a3e00b5f13ddda6"
  - "repo:crates/hive-cli/tests/human_output.rs#sha256:bcfc4e23cf06ddd82244201adffbbd13a04764886d08a88ed1863ab39b5c6474"
links: [inert-summon-contract, usage-threshold-provenance]
reviewed_revision: "git:43dad991f214a9afdc50524cf2b7f32c22ae46a1"
status: active
---

# Human CLI Output

The 0.15.1 source defaults user-facing CLI results to the configured Korean or English. A shared renderer shows the result, changed values, relevant files, recovery and next steps. Explicit --output json keeps supported machine schemas, values and exit codes. Previously unsupported JSON requests remain unsupported, except that 0.15.3 adds JSON results for doctor and check-target. Private worker names, hook, policy hook, usage capture and Discord inbound commands always keep their existing wire protocols. Setup summaries and commands such as usage show no longer require the output option. This describes unreleased source behavior, not an installed or published 0.15.1 release.
