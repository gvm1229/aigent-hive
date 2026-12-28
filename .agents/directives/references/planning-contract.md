# Implementation handoff contract

Read when creating or materially revising a plan. An implementer reads only the saved plan.

The planner must resolve the design, not leave it for the implementer to rediscover. Assume
the next model has neither the planner's reasoning capacity nor its conversation history.
Do not hardcode model names or require a more capable model to finish an ordinary step.
Use detail proportional to risk: a small edit gets a short plan, but these fields
below must be concrete.

## Required decisions

- State the requested outcome, observable acceptance criteria, exclusions, active version,
  authority already granted, and actions needing separate approval.
- State the support of Claude, Codex and Antigravity in the fragment header before you choose the
  approach ([host coverage](product-rules.md#host-coverage)).
- Inspect current code before naming files, symbols, commands, interfaces or dependencies.
  Label an unverified assumption; never invent an API or silently treat a guess as fact.
- Choose the approach and give its decisive reason. Record constraints and rejected alternatives
  only where their absence could cause a different implementation.
- Specify interfaces and data shapes, ownership and state transitions, compatibility, failure
  behavior, concurrency/atomicity when applicable, and what must remain unchanged.
- Identify the smallest files/symbols to change or create, reusable helpers, and prohibited edits.
  Links alone are not decisions: name the relevant section and what the implementer needs from it.
- Shape execution to the [token budget](token-budget.md): batched merges, delegation only on
  non-overlapping files within the `orchestrator` slot cap, summary-first check reading.

## Simplest design first

- Before designing a large feature (several product PRs, or new stored or synced data), look for
  precedents and ask the maintainer with one page: the simplest working method, its problems, at
  most two alternatives, size and time (maintainer, 2026-12-28).
- Two reviews with a high finding (lost or leaked data, a broken promise) stop the design: add no
  rules; ask again with a smaller version. Collect other findings; fix them once, in this version.

## Each implementation step

Use this compact record; omit fields only with a clear not-applicable reason:

1. **ID, dependencies and entry condition:** what must already be true; who owns this step.
2. **Read/change set:** exact paths and symbols; the narrow references needed now.
3. **Procedure:** ordered edits or pseudocode, input/output examples, branch conditions,
   error handling and preserved behavior. No unresolved choice hidden behind “implement robustly.”
4. **Verification:** exact command or reproducible procedure, expected observable result,
   negative cases, and what this evidence does not prove. Tests must check behavior, not just wording.
5. **Completion and recovery:** required artifact/evidence, checkpoint, rollback or recovery
   when needed, and a precise stop/escalation condition.

Finish with execution order, final integration checks, scoped completion criteria and the
handoff state. Store detailed step records in concern-owned fragments; keep the root index small.
Use existing plan IDs and avoid counting the same acceptance assertion twice.

## State lines

Format: [plan state](../../../docs/guides/plan-state.md).

- `depends:` lists items that must be complete before work can start. `completes-after:` lists items
  needed only before the checkbox is ticked. Put an ID in one of them, never both.
- When a PR merges and only a real check remains, the commander sets the item to
  `awaiting-external-evidence` with `owner` and that check in one line as `reason`. In open items
  that need only the merged code, the commander moves its ID from `depends:` to `completes-after:`.
- `python scripts/plan-ready.py` shows which items can start now and what the others wait for.

- The plan files store no counts. `python scripts/check-plan-state.py --summary` prints them; never
  write them into `PLAN.md` or `CURRENT.md`.

## Unknowns and execution discipline

- Resolve material unknowns before handing off dependent implementation. If investigation is
  itself the next step, bound its question, allowed paths/actions, expected evidence and decision
  rule. Revise the plan after the result and before dependent edits; do not pass an open design choice
  to a cheaper implementer as an implementation task.
- The implementer first reconciles the plan with current files and completed evidence. A stale
  path, contradictory contract or failed assumption pauses only its dependent step.
- Follow the selected approach and scope. Do not replace architecture, expand scope, weaken a
  check or reinterpret approval to make progress. Report the discrepancy and evidence to the plan owner before dependent edits. Mechanical path
  corrections may preserve the selected contract; a material design change returns to the planner,
  not an unapproved worker redesign. Continue independent planned steps. Ask the user only for
  a new material choice or authority, not for already authorized implementation.
- Record meaningful changes once in the owning plan. Do not copy the full plan into chat or
  repeat it before every tool call.

## Handoff review

Before calling a plan ready, walk through its first implementation step as a worker with only the saved plan.
Can that worker identify the next file/symbol, required change, success signal and failure path
without inventing a design decision? Repeat for cross-step dependencies. Fix gaps before handoff.
