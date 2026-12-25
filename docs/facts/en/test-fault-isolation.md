---
schema_version: 1
pair_id: test-fault-isolation
topic_slug: test-fault-isolation
language: en
counterpart: ../ko/test-fault-isolation.md
title: "Test Fault Isolation"
summary: "In-process activation faults are scoped to their owning Rust test thread in debug and release test builds."
tags: [release, test, update]
aliases: ["activation fault scope"]
sources:
  - "repo:crates/hive-render/src/activation.rs#sha256:33b2d062ff0344069aff6fe9bf682f3fd1f69043903a3a5755649df729d9e18f"
  - "repo:crates/hive-render/src/lib.rs#fn:activation_fault_scope_is_limited_to_the_owning_test_thread#sha256:8d70178afcba340e455c1904e3b1cddd8896a7c15034ed2a718d6b748396cb70"
  - "repo:crates/hive-update/src/transaction.rs#sha256:97b476a3b423b5bfa726426f5f6c23a1cb11acec99805b6112c9ab1c56c4dee4"
links: [test-distribution]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Test Fault Isolation

Rust unit tests bind an injected activation failure to the owning test thread in debug and release
builds so parallel update tests cannot consume it. Numeric process-scoped values remain supported
for isolated CLI subprocess conformance tests. Acceptance requires the parser regression
test and repeated parallel `hive-update` suites to pass. This rule was established while
qualifying the user-requested `0.8.0` test distribution.
