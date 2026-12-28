---
schema_version: 1
pair_id: consumer-session-coordination
topic_slug: consumer-session-coordination
language: en
counterpart: ../ko/consumer-session-coordination.md
title: "Consumer Session Coordination"
summary: "Hive coordinates overlapping automated consumer-project edits through small path reservations without claiming control over direct user edits; the 0.10.0 scope adds host-owned project Skill reservation support."
tags: [consumer-harness, preservation, session, upgrade]
aliases: ["CHS93"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:40351f260d98e5fc5b18b7407713e1c2d17d04cfbfb5f3f9b99b714e8237c344"
  - "repo:crates/hive-cli/src/session.rs#sha256:403441b8710846f6e6d39c46985c8f56388c7936ce43766d5aaa86ea57ad172c"
  - "repo:docs/archive/plans/release-0.10.0.md#sha256:2b8007e0cbf5a0f89ebb654ee7f6b44a1b203eee905205fe7ea90629941e4cad"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/directives/03-session-coordination.md#sha256:b792054a6f23728fffd49d8a581ab6b2d910a710ce95040b64178710d185e199"
  - "repo:harness/skills/project-setup/SKILL.md#sha256:ad2307e6387895093ec35c534617e2b5569575892ac905cf2bf56b8dc64ad66c"
  - "repo:tests/conformance/integration/test_project_lifecycle.py#sha256:132121fdb14ce42287d03cf85e720eed806f339dd3e961bba767dc0e26116788"
links: [knowledge-preservation, project-onboarding]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Consumer Session Coordination

`hive session begin|check|update|close|recover` keeps ephemeral, Git-ignored path reservations
under `.hive/runtime/active-sessions/`. Parent, child, and identical paths conflict across live Hive
sessions; direct user or external-editor writes remain outside Hive control. Project upgrades preview
and apply only a directly conflicting Hive-owned directive clause, preserving user-authored, foreign,
and non-conflicting local bytes.

`0.10.0`: Codex·Antigravity `.agents/skills/<safe-skill>/...`, Claude
`.claude/skills/<safe-skill>/...` reservation. A host mismatch returns
`hive.session-host-owned-namespace`; recovery advice is only for live or unverifiable reservations.
