# Hive Product Rules

Durable maintainer rules for how the Hive product behaves. Read the heading that matches the
work. Rules that a product document or shipped Skill owns live there; this file names them.

## Product principles

- Write a durable rule the user sets for how Hive is built into this repository's docs or
  directives, not only into Hive knowledge.
- Hive is a helpful tool, never a proctor: skip a deleted, moved or broken item (for example a
  manually deleted project folder) gracefully. It must not block unrelated Hive work or need a
  Hive-specific removal step.
- Every feature covers Claude, Codex and Antigravity ([host coverage](#host-coverage)).
- A secret's environment variable has one fixed name everywhere. Distinct secrets of the same
  kind each get their own purpose-specific name, never one general name.
- Hive never does an action that costs the user money, even with the user's approval. It gives
  the reason, the price, a free option and the official payment steps. The user pays and creates
  the paid resource; then Hive only connects to it. Treat an unknown price as paid
  ([ADR-0034](../../../docs/decisions/ADR-0034-never-spend-user-money.md)).
- The project has one primary maintainer; maintainer decisions settle product direction.
- Desktop app over CLI as the long-term Hive interface is a maintainer preference, tracked in the
  backlog, not a current commitment.

## Host coverage

Maintainer, 2026-12-24. This rule covers every Hive feature from the first research step, not only
the finished feature.

- Check Claude, Codex and Antigravity before you narrow, reject or recommend an option. A catalog,
  connector list or document of one host is evidence for that host only. Reason: an option that
  fits one host can fail in the other two. Example: database providers were first filtered by
  Claude's connector directory alone; the Codex plugin catalog and the Antigravity MCP Store were
  checked only after a correction.
- Give each host one state: `supported` with evidence, or `unverified` or `unsupported` with the
  reason and the fallback. Never assume support or claim equal support. Reason: a guessed state
  hides a gap until acceptance.
- A product plan fragment records the three states in its header
  ([format](../../../docs/guides/plan-state.md)); `scripts/check-plan-state.py` rejects a new
  fragment without them.
- A question or recommendation to the user names the hosts checked and the hosts not checked.
- Implement and accept the feature on each `supported` host. Report a host where it did not run as
  unverified, never as passed.
- Codex takes the trivial tasks ([scope](agent-delegation.md#roles-and-launch)). The
  [Antigravity limits](development-workflow.md#antigravity--gemini) stay: this rule never permits an
  automatic Antigravity launch.

## Sub-function notices and ownership

- Call Apollon, Hades and the other named entries sub-functions (하위 기능), never gods (신), in
  replies, docs, plans, directives and product text. The names and headings such as
  `Apollon 호출` stay.
- Notice styling per host, theme colors, role wording, automatic self-cleanup under Hades and
  vendored upstream Skills: [ownership](../../../docs/architecture/subfunction-ownership.md).

## Knowledge

- Source knowledge is a private user-root collection for explicit source questions. Source scan
  maintenance refreshes reviewed current facts and never promotes source-private claims into
  shared retrieval.
- Automatic retrieval never mixes in another project's private knowledge. When the user names a
  project or collection, query that collection directly. Hive promotes generalizable knowledge
  automatically during import, reindex and maintenance, without user steps.
- Tell users plainly what project-based automatic retrieval needs (a registered Hive project with
  an attached knowledge collection) and that a target without it falls back to user-root and
  shared knowledge, never mixing in project-private knowledge.
- Personal information the user explicitly approved in the current action goes only into local
  confidential Hive knowledge, never credentials, tokens or secrets, and never into Git, commits,
  changelogs, plans, PRs, issues or external services.
- The save-time conflict check, cleanup question timing and notice storage groups belong to the
  `knowledge-capture` and `knowledge-manage` Skills; the rule checker's read scope is in
  [policy inventory](../../../docs/architecture/policy-rule-inventory.md).

## Release

- A numbered test release is a stable beta: install and update must work without critical
  problems for the user.
- Before stable, every executable test passes. Only checks that need an already published stable
  artifact may wait until after publication.
- Stable promotion republishes the accepted test's exact commit and product bytes under the
  stable version number (only the label changes) as one automatic step, with no extra tests or
  fixes. Moving only the npm dist-tag is not a promotion.
- After a stable release, mark that version's npm test releases deprecated. When npm metadata
  reaches 50% of the 1 MiB limit, ask the user before unpublishing old test releases.
- The real-client test before a test release covers: a fresh install in a clean test folder, an
  update from the previous test release, each real host (Claude, Codex, Antigravity) recognizing
  the Hive plugin, the usage monitor running, and one new Claude session showing the Skill list
  and hooks.
- Acceptance uses a dedicated test root on the real device, not a new OS account or a VM.
- macOS is checked on the maintainer's Mac before a stable release ([local checks](local-ci.md)).
- A date-only display bug never gets its own test release; fix it in the next normal one.
- Remove redundant or overlapping tests, CI and release checks when safety stays the same.
- Public user docs show only the current stable; never show numbered-test install paths.
- Update notices list only finished, verified user features; never mention work in progress.
- Commit and push generated PDF guides on `develop` first, then merge them into the work branch.

## Setup and update

- One host or component problem never fails `hive update`: isolate and report it, and complete
  the rest of the update.
- In an already authorized user-scope install, update or setup, a structurally valid ownership
  manifest that differs from the authenticated release recovers automatically by a reinstall
  that keeps knowledge and saved preferences, with no extra question. A malformed or path-unsafe
  manifest, a foreign overwrite or a material choice still goes to the user.
- Setup question back navigation: `harness/skills/user-setup/references/questions.md`.

## Design Skill

- Aphrodite house style and conflict wording: `harness/skills/design-curate/SKILL.md`.
