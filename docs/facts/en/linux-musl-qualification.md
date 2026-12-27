---
schema_version: 1
pair_id: linux-musl-qualification
topic_slug: linux-musl-qualification
language: en
counterpart: ../ko/linux-musl-qualification.md
title: "Linux musl Qualification"
summary: "Linux x86_64 and arm64 musl native runtime qualification passed."
tags: [linux, release, test]
aliases: ["P7-043"]
sources:
  - "repo:.github/workflows/release-runtime.yml#sha256:026bc3d88173bd4d2e2af8ee7673bf399ac30bd9f00fdf5db8c24c8def2d4b46"
  - "repo:docs/archive/plans/foundations/phases/07-public-qualification.md#sha256:281059bd42276af800e196e734076fc963e26d705b5e2dbdc804c8d01a9bc9e5"
links: [test-distribution]
reviewed_revision: "git:e37de7ff99fb235f673a4d3273deb54d6284999e"
status: active
---

# Linux musl Qualification

GitHub run `30581894132` qualified both x86_64 and arm64 musl targets. Acceptance
covered locked release builds, ELF
architecture and static linkage, exact package layout, archive digest, installed
binary execution, and isolated Antigravity install lifecycle. Origin: the requested
Linux support for the `0.8.0` test distribution.
