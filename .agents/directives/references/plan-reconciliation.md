# Plan Reconciliation

Before starting or resuming planned work:

1. Read `PLAN.md`, `CURRENT.md` and every item of the owning fragment.
2. Compare source, tests, artifacts, outside evidence and protected boundaries.
3. Mark proven work done; leave indirect, stale or contradictory evidence open.
4. Queue work only from the reconciled fragment.

Load all active fragments only for a release audit. Archive, backlog, goal text, chat and scratch
never override the active plan.

After each release (tests too), move each fully complete fragment no open item needs to
`docs/archive/plans/`, indexed, so `PLAN.md` stays under 8 KiB; later test intents omit its IDs.
