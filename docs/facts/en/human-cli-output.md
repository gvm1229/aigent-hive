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
  - "repo:.agents/directives/02-architecture.md#sha256:49d16104e49c986213d835110e4271b59e08741c3ed818c51df2999cbff80c40"
  - "repo:crates/hive-cli/src/human_output.rs#sha256:f5ad3e58322496c3bc72a505e8835f4b4d743395a17616aa0e2bc2e378a1bc15"
  - "repo:crates/hive-cli/src/main.rs#sha256:14fe10961235f3bf1180b8f8c253ce3cf7293c80b266bc08c8678aa13e1d88e5"
  - "repo:crates/hive-cli/tests/human_output.rs#sha256:bcfc4e23cf06ddd82244201adffbbd13a04764886d08a88ed1863ab39b5c6474"
links: [inert-summon-contract, usage-threshold-provenance]
reviewed_revision: "git:43dad991f214a9afdc50524cf2b7f32c22ae46a1"
status: active
---

# Human CLI Output

The 0.15.1 source defaults user-facing CLI results to the configured Korean or English. A shared renderer shows the result, changed values, relevant files, recovery and next steps. Explicit --output json keeps supported machine schemas, values and exit codes. Previously unsupported JSON requests remain unsupported, except that 0.15.3 adds JSON results for doctor and check-target. Private worker names, hook, policy hook, usage capture and Discord inbound commands always keep their existing wire protocols. Setup summaries and commands such as usage show no longer require the output option. This describes unreleased source behavior, not an installed or published 0.15.1 release.
