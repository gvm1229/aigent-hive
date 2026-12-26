# Aigent Hive source

Canonical entrypoint (`CLAUDE.md`, `GEMINI.md` redirect here). Rust CLI and local
harness for Claude, Codex and Antigravity. Agent directives are English; human docs are concise Korean.

## Always-on boundaries

- This is Hive source, never a consumer project. Keep source, release bundles and installed
  harnesses separate. Use `tests/work/` for disposable consumers; no consumer `.hive/` or host
  projections in this root. Preserve historical `harness/project-bases/` and `harness/user-bases/`.
- Preserve user/third-party bytes outside declared Hive paths and exact marker blocks.
- Hosts own subscription-authenticated models/subagents; no provider API calls or credentials.
  Runtime ownership: 02.
- Cover all three hosts from the first step: research, options, plans, code, acceptance. One
  catalog proves only its host (`references/product-rules.md#host-coverage`).
- Canonical Markdown and typed YAML/TOML; SQLite is disposable. Data ownership: 02.
- Update/install/state/handoff: [upgrade contract](docs/architecture/upgrade-contract.md).
- `gate/release-approval`: Stable tags, protected main integration, stable publication and stable installation need current
  version-specific maintainer approval. A numbered public test is built, published, accepted and
  installed without asking when every check passes and no structural question needs the user; ask
  only that question. This rule outranks the user-level approval check. New product bytes after
  stable require a newer version and its test.1. Numbered-test PC install: development workflow.
- `gate/token-budget`: plans and execution follow the
  [token budget](.agents/directives/references/token-budget.md).
- `gate/delegation`: work directly; delegate only sizeable, independent tasks to local worker
  sessions (own worktree, medium effort). Cloud sessions and `cloud-worker` issues
  only in an explicit `orchestrator-cloud` run ([rule](.agents/directives/references/development-workflow.md#where-work-runs)).
- Weigh every user request: accept it when it makes sense, ask whether a doubtful point is meant
  as written, and ask for context when underspecified. This check wins over no-question workflows. Every question
  is self-contained: what is decided, why, what each choice does; never only a reference.
- Use [PLAN](docs/state/PLAN.md)'s active version and next numbered public test for product work,
  unless the current user names another. Never invent a later destination.
- Before each push run `python scripts/dev-check.py quick`.
  Before branch creation/rename run `python scripts/branch-name.py check <name>`.
- A blocked, silent or faulty check stops that step: fix it first or ask; never skip it.

## Read by phase

First source action: [installed usage monitor](.agents/directives/07-installed-usage-monitor.md).
Then read only matching rows; linked references are conditional.
Bare directive filenames mean `.agents/directives/`; other unlinked paths are repo-relative.

| When | Owner |
| --- | --- |
| Response/continuation | [01](.agents/directives/01-behavior.md) |
| Code/docs restructuring | [00](.agents/directives/00-editing-discipline.md) |
| Architecture/Skill boundaries | [02](.agents/directives/02-architecture.md) |
| Git/check selection | [03](.agents/directives/03-workflow.md) |
| Delegating to another host/agent | [Delegation](.agents/directives/references/agent-delegation.md) |
| Plan/state/knowledge/closure | [04](.agents/directives/04-documentation-state.md) |
| Filesystem/external tools | [05](.agents/directives/05-security-safety.md) |
| Edit reservations/concurrency | [06](.agents/directives/06-session-coordination.md) |
| Usage controls | [07](.agents/directives/07-installed-usage-monitor.md) |
| Human document | [08](.agents/directives/08-human-documentation-style.md) |

Source knowledge: `hive source-wiki query --target <source-root> --language en|ko --text <q>`, never
`hive knowledge retrieve` (on stale index `exit 5`, run `hive source-wiki index --target <source-root> --output json` or read `docs/facts/`).
Author/revise plans: [handoff contract](.agents/directives/references/planning-contract.md).

## Navigation and shipping

[Home](docs/00-home.md) · [Index](docs/01-index.md) · [Current](docs/state/CURRENT.md) ·
[Architecture](docs/architecture/) · [Decisions](docs/decisions/) · [Facts](docs/facts/README.md) ·
[Branches](docs/guides/branching-rules.md) · [Commits](docs/guides/commit-rules.md).

`AGENTS.md`, `.agents/`, `docs/` and `tests/fixtures/` never ship to consumers.
`harness/` owns canonical consumer templates/directives/Skills; `crates/` compiles product artifacts.
Only `.agents/skills/{update-summary,draft-devlog,autonomous-workflow,orchestrator}/`
are authorized nonshipping source Skills; no separate tracked Skill inventory, and
no `.claude/skills/` copies (they drift).
All work follows the [development workflow](.agents/directives/references/development-workflow.md).
[`autonomous-workflow`](.agents/skills/autonomous-workflow/SKILL.md) applies only in a session where
the user invoked it, and to the workers that session starts (maintainer, 2026-12-26).
