---
schema_version: 1
pair_id: windows-namespace-gate-timeout
topic_slug: windows-namespace-gate-timeout
language: en
counterpart: ../ko/windows-namespace-gate-timeout.md
title: "Windows Namespace Gate Timeout"
summary: "The foreign-namespace gate allows loaded CI setup up to 30 seconds on every OS."
tags: [ci, test, windows]
aliases: ["Windows setup timeout"]
sources:
  - "repo:tests/conformance/contracts/test_setup_ownership_gates.py#sha256:19d6163fd9a9b82b083ec4204e6ce2fb5b9c47c1ee3164bd3bdda5b595d12e46"
links: [test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Windows Namespace Gate Timeout

Windows has no FIFO probe in this test, so loaded CI receives 30 seconds and relies on
exact before/after namespace snapshots. Since 2026-12-20 POSIX uses the same 30 seconds:
a blocking FIFO read never returns, so 30 seconds still detects it, while the old ten-second
limit failed PR #486 twice when a normal Linux CI setup call took just over ten seconds
(a passing run measured 9.8 seconds). Acceptance requires repeated targeted Windows
runs and the complete gate module to pass. This prevents normal slow setup from being
misclassified as a forbidden namespace read.
