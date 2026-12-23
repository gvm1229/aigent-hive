# 04. Plans, knowledge and closure

`docs/state/` holds the four at-a-glance files, names in capitals (maintainer, 2026-12-23): `CURRENT.md`
(status), `PLAN.md` (plan), `HANDOFF.md` (next session), `BACKLOG.md` (the only list of postponed work).

Canonical active plans: docs/state/PLAN.md (goals, completion index, links/order; no checkboxes),
concern-owned fragments (unique criterion IDs), docs/state/CURRENT.md (evidence, blockers, unrun
checks, next work). Plan fragments stay below 32KiB; root `PLAN.md` and `CURRENT.md` stay below
8KiB. Archive chronology; backlog/archive do not count toward completion. Count each acceptance
assertion once.

Durable maintainer rules for repo agent behavior belong in `.agents/directives/`, or the owning plan for plan-scoped rules; never only in host-private memory (maintainer, 2026-11-12).

Save plans before execution unless explicitly waived and no other rule requires one. Update the
completion index at each transition; completion needs fresh evidence. Mark unsupported acceptance
deferred. Material plan changes update CURRENT and owning ADR. Implementers follow saved owning
steps/dependencies/evidence, not private planner reasoning. During parallel worker PRs, the
orchestrator decides shared `PLAN.md`/`CURRENT.md` updates and the documentation worker writes them
(`development-workflow.md`).

| When | Required reference |
| --- | --- |
| Create/materially revise a plan | [Handoff contract](references/planning-contract.md) |
| Start/resume implementation | [Reconcile](references/plan-reconciliation.md) |
| Finish material source work; capture/restructure knowledge | [Knowledge/preservation](references/knowledge-and-preservation.md) |
| Close a bound Hive run | [Closure](references/run-closure.md) |
| Stable readiness | [Stable gate](references/stable-plan-gate.md) |

Load only the applicable procedure. Runtime scratch, chat and summaries never replace canonical state.
Continuation/status semantics: 01; release execution: 03; human document style: 08.

At closure reconcile request, criteria, worktree, evidence and required task-branch push/PR (03). Record
remaining work/owner/reason in the manifest and material handoffs in CURRENT. Completed subtasks
do not close unfinished parents. Without a Hive run binding, use this plan/session procedure;
never create consumer state here or claim verified runtime activation.

Milestones (maintainer, 2026-12-15): at each milestone (a plan stage finished, a version
released, a handoff written) end the session and continue in a fresh one from the repository
handoff, to avoid context overload. The next step of the same task is not a milestone.
