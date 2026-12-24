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
  - "repo:.github/workflows/release-publish.yml#sha256:a2502b19abaa4e2065a1fc92ee4fc8ca3d38cb6e17246cd918012fcbafd7d7d4"
  - "repo:.github/workflows/release.yml#sha256:7d74f7f91cec40e39c3b6d1037cb84f19efc5e5753ff90de8d72838e20d2d8bd"
  - "repo:README.md#sha256:dc2c1e084950d1e629f2b29474c27db397fcc8cb98819c2b62a4de3469353583"
  - "repo:docs/public-stable-release.json#sha256:45913c2779432631e5873c9f9f221c76673fea90a878a05cb5fee827aaf46474"
  - "repo:scripts/check-public-stable-docs.py#sha256:1b0ff65b6c7b7d37fd45554d2465885515ab5f9f06c6f3f46a0c08b99d5a89f9"
  - "repo:tests/conformance/release/test_release_notes.py#sha256:8adcec35619f4e934ca20bc314da6dd34f5d1babdb983122fff430284cf28e8d"
links: [product-purpose, release-verification]
reviewed_revision: "git:c5b13bc26c4b2485dcad7509bc8590f97d0831fe"
status: active
---

# Stable Public Documentation

The public stable manifest owns the version, date, surfaces, and release-note coverage for ordinary users.
README files, the install HTML, product overview, and document index show only that stable release.
README files carry no release history: they link to GitHub Releases, and release-note coverage points to the release note.
Numbered prereleases remain maintenance evidence in npm, GitHub, and maintainer documentation, not install guidance.
Test candidates preserve the manifest stable; stable candidates require the requested version and date before build and publication.

CI runs the current release note and source-version metadata validator before candidates. Synthetic fixtures alone do not validate the actual release documents.
