---
schema_version: 1
pair_id: windows-candidate-check
topic_slug: windows-candidate-check
language: en
counterpart: ../ko/windows-candidate-check.md
title: "Windows Candidate Check in GitHub Actions"
summary: "Numbered test candidates are checked on a GitHub Actions Windows runner in a throwaway user root, not on the maintainer PC."
tags: [ci, release, windows]
aliases: ["windows candidate receipt"]
sources:
  - "repo:.github/workflows/release-publish.yml#sha256:b7190f3817be0ef49b686dc10bc48e072609691f0c4b6ec4b968452010187a60"
  - "repo:.github/workflows/release.yml#sha256:2ca38d9eac4b31b8d8f58ecac5db27700d7eb78f3d87c1375f4a45f9c07ac156"
  - "repo:scripts/check-test-release-gate.py#sha256:71655538ac3e730983ff9cc76bb1f30d904ddac5e22895daedeef29b7ba3cfcd"
  - "repo:scripts/qualify-real-host-clients.py#sha256:f016b70173c22565266fa6bd6331a16b60777faea8ed87673db1e9da5a5f1d99"
links: [automatic-test-release-gate, release-verification]
reviewed_revision: "git:08e54c7122adab7657f20ae0cc0346c356221d86"
status: active
---

# Windows Candidate Check in GitHub Actions

Since 2026-12-18 the maintainer PC no longer checks numbered test candidates. `Release candidate`
job `windows-candidate-check` (test channel) installs the run's exact Windows npm platform package
into a throwaway user root and runs `qualify-real-host-clients.py` with current Claude Code and
Codex CLIs: fresh install, host validation, update from the newest older npm release. No secret or
sign-in. The receipt binds run ID, commit and Windows artifact digests; test publication refuses
any other. Antigravity and a new Claude session stay unverified with reasons; real-PC work is a
`local-task` issue. An unverified Claude Code refuses the candidate. Runs built before this job need the committed real-PC receipt.
