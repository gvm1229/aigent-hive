# Plan Reconciliation

Before starting or resuming planned work:

1. Read `PLAN.md`, `CURRENT.md` and every owning-fragment item.
2. Check source, tests, artifacts, outside evidence and protected boundaries.
3. Mark proven work done; leave indirect, stale or contradictory evidence open.
4. Queue work only from that fragment.

Load all active fragments only for a release audit. Archive, backlog, goal text, chat and scratch
never override the active plan.

After each release (tests too), move each fully complete fragment no open item needs to
`docs/archive/plans/`, indexed, so `PLAN.md` stays under 8 KiB; later test intents omit its IDs.

A change that postpones work adds one row to `docs/state/BACKLOG.md` in the same PR (a worker names it
in the PR body for the orchestrator). At each stable release compare every row with the code, delete
finished rows and update the check date.
