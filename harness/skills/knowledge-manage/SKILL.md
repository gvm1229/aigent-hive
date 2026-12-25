---
name: knowledge-manage
description: (knowledge-manage) Keep existing Hive knowledge trustworthy and portable on explicit request. Check it, rebuild its search index, clean it up, share a reviewed fact with other work, or move it between computers. Formerly knowledge-maintain, knowledge-promote, knowledge-transfer.
---

# Manage Knowledge (`knowledge-manage`)

Use the narrowest explicit action on knowledge that already exists. Choose exactly one area,
read only its reference, and follow it. Capturing new knowledge, including a repository scan,
belongs to `knowledge-capture`; finding knowledge belongs to `knowledge-recall`.

## Areas

| Request | Read | Commands |
| --- | --- | --- |
| Check, rebuild the index, rescan, delete, suppress, assign subjects, or maintain vector search | [maintenance](references/maintenance.md) | `hive knowledge lint`, `hive index rebuild`, `hive knowledge scan --apply`, `hive knowledge delete`, `hive knowledge suppress`, `hive knowledge subjects`, `hive knowledge vector` |
| Share a reviewed fact, preference, or workflow from one project with the user's other work | [promotion](references/promote.md) | `hive knowledge promote` |
| Move or merge existing portable knowledge between computers | [transfer](references/transfer.md) | `hive knowledge transfer` |
| Connect a free cloud copy so several computers share knowledge, sync it now, see its state, turn its automatic sync on or off, settle knowledge changed differently on two computers, use the Hive settings of another computer, or disconnect | [cloud](references/cloud.md) | `hive knowledge cloud connect`, `hive knowledge cloud status`, `hive knowledge cloud sync`, `hive knowledge cloud auto`, `hive knowledge cloud conflicts`, `hive knowledge cloud settings`, `hive knowledge cloud disconnect` |
| List the projects Hive knows, or add a folder (with or without `.hive/`) to that project catalog; nothing is written in the folder | this Skill; run `--help` first | `hive project list`, `hive project register --target <folder> [--id <name>] [--alias <name>]` |
| Run knowledge cleanup (optimization) now, or change how often it is due | this Skill, [cleanup on request](#cleanup-on-request) | `hive knowledge optimize plan`, `hive knowledge optimize apply`, `hive knowledge optimize adopt`, `hive knowledge optimize schedule` |

The former names select areas of this Skill: `knowledge-maintain` is maintenance,
`knowledge-promote` is promotion, and `knowledge-transfer` is transfer. When the user names a
former name, say the new name `knowledge-manage` and its area once, then continue.

## Cleanup on request

When the user asks to clean up knowledge now (also with the period `off`), use the same order as
the periodic reminder: `hive knowledge optimize plan --user-root <home> --output json`, then
`optimize apply --plan-digest <digest>` (safe items apply at once), then ask every review decision
of `plan.groups` together as choice questions in one round, most likely conflicts first, then
`optimize adopt` for the approved draft, and report the result as an Apollon call. To change the
period, run `hive knowledge optimize schedule --user-root <home> --period <weekly|biweekly|monthly|off>`.
Cleanup conflict and stale-fact questions belong to the periodic or requested cleanup run; never
raise them one by one as they come up during normal sessions.

A `rehome` item is a fact stored in the wrong place. Offer the same 3 save choices as
remember (global, this or a named catalog project, both), the suggested place first, and write the
answer as `{"action": "rehome", "claim_ids": [...], "scope": "global|project|both", "project": "<name>"}`
in the review file. Any active fact may be rehomed, also one outside the plan. The fact moves
only at `optimize adopt`; its original stays deprecated, and `optimize restore --operation <id>`
undoes the move.
`project-folder-missing`, `orphan-project-facts` and `project-card-source-missing` items name the
project a fact belongs to; offer re-registering, rehoming or deprecating.

## Shared rules

- Route by target class first. A valid `hive-source.json` selects `hive source-wiki`; never use
  consumer knowledge paths in the source workspace. Use the project target only for an enabled
  registered project; an unregistered project uses the user root as both `--target` and
  `--user-root`.
- Require explicit intent for each mutation. Lint or rebuild intent never authorizes deletion,
  suppression, promotion, or transfer; show the exact preview and apply only after approval.
- Never promote Raw content directly, promote a scan claim automatically, or trigger promotion
  from retrieval. Automatic promotion belongs only to reviewed scan, rescan, and maintenance apply
  flows.
- Never include confidential knowledge, credentials, FTS or vector indexes, models, or host
  settings in a transfer, and never infer approval for confidential data.
- Keep Markdown canonical and SQLite disposable. Preserve non-Hive files and all user-authored
  bytes outside declared Hive ownership. Report changed paths, evidence digests, and recovery
  guidance from the CLI result.
