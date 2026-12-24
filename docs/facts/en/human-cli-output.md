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
  - "repo:.agents/directives/02-architecture.md#sha256:50c79c8446a99e1cf7a27abfa69679be694ee3dce193eea7af066b9bb1c08c20"
  - "repo:crates/hive-cli/src/human_output.rs#sha256:4fa295d4fad8c98fda0ca401198570310c76de6b108a305c4e2974a09e131152"
  - "repo:crates/hive-cli/src/main.rs#fn:check_target#sha256:de56a9256f885875ca5e72faa3b23e7e086edcf5328d14d3db3945d8d96ad304"
  - "repo:crates/hive-cli/src/main.rs#fn:dispatch#sha256:0b5ff794efc1583122231b0195c84e3425675da0e440451578e591d647e37764"
  - "repo:crates/hive-cli/src/main.rs#fn:doctor#sha256:48c7ef5c7ba660480f3ed841e16c3ccfb2169eb04c664f688e6d29e20bda51d4"
  - "repo:crates/hive-cli/src/main.rs#fn:run_human#sha256:bddcb2bdb5bf00bc133ef136a76fe955969ddbbc8ec60e696a3e00b5f13ddda6"
  - "repo:crates/hive-cli/tests/human_output.rs#sha256:efd2fd791ace211ccecedfc50a5942c8a5e11c8d4ea1ff119f0c2aa26b1a2322"
links: [inert-summon-contract, usage-threshold-provenance]
reviewed_revision: "git:43dad991f214a9afdc50524cf2b7f32c22ae46a1"
status: active
---

# Human CLI Output

The 0.15.1 source defaults user-facing CLI results to the configured Korean or English. A shared renderer shows the result, changed values, relevant files, recovery and next steps. Explicit --output json keeps supported machine schemas, values and exit codes. Previously unsupported JSON requests remain unsupported, except that 0.15.3 adds JSON results for doctor and check-target. Private worker names, hook, policy hook, usage capture and Discord inbound commands always keep their existing wire protocols. Setup summaries and commands such as usage show no longer require the output option. This describes unreleased source behavior, not an installed or published 0.15.1 release.
