---
schema_version: 1
pair_id: stable-public-documentation
topic_slug: stable-public-documentation
language: en
counterpart: ../ko/stable-public-documentation.md
title: "Stable Public Documentation"
summary: "A manifest and release gates keep ordinary user documentation on the current stable release while maintenance prereleases remain unadvertised."
tags: [documentation, release, stable]
aliases: ["public stable docs"]
sources:
  - "repo:.github/workflows/release-publish.yml#sha256:cfd15747e28c3cb09394c61d079d363a45f6a0d43a6fbeb68a04c3717c00fc04"
  - "repo:.github/workflows/release.yml#sha256:a9c1a8818c89eb9f2f9829ed5273644d7167c0c256e0df77ff645743e75214d5"
  - "repo:README.md#sha256:ddc1391dce2c52c7b2621782149d2788c51e59a06a775a2bd0e7b51c3071e98b"
  - "repo:docs/public-stable-release.json#sha256:45913c2779432631e5873c9f9f221c76673fea90a878a05cb5fee827aaf46474"
  - "repo:scripts/check-public-stable-docs.py#sha256:1b0ff65b6c7b7d37fd45554d2465885515ab5f9f06c6f3f46a0c08b99d5a89f9"
  - "repo:tests/conformance/release/test_release_notes.py#sha256:d7afdeee682d9a2ca15244b7feca90e399d0131c5980a163de5244190580b20e"
links: [product-purpose, release-verification]
reviewed_revision: "git:c5b13bc26c4b2485dcad7509bc8590f97d0831fe"
status: active
---

# Stable Public Documentation

The public stable manifest owns the version, date, surfaces, and release-note coverage for ordinary users.
README files, the install HTML, product overview, and document index describe that stable release.
README.md also names marked 0.17.0 behaviour that stable 0.16.1 lacks.
README files carry no release history: they link to GitHub Releases, and release-note coverage points to the release note.
Numbered prereleases remain maintenance evidence in npm, GitHub, and maintainer documentation, not install guidance.
Test candidates preserve the manifest stable; stable candidates require the requested version and date before build and publication.

CI validates the current release note and source version before candidates, not only fixtures.
