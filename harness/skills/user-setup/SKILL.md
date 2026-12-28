---
name: user-setup
description: (user-setup) Configure global Aigent Hive preferences or answer new setup questions; use project-setup for a named project harness.
---

# Agent-driven global setup

Invoking this Skill means the user wants you, the AI agent, to run setup in chat. The CLI owns the
question catalog, defaults, validation, preview, application and recovery; you ask and apply.
Global setup never authorizes project inspection or setup.

1. Use the CLI-selected default user root or the already identified explicit user root. Keep it
   consistent; do not guess another root from the current repository. Inspect once with
   `hive setup --scope user --user-root <home> --show --summary --output json`.
   For inspection-only requests, report this state without starting setup. For executable discovery
   problems only, read [workflow](references/workflow.md).
2. Ask the needed choices in chat as choice questions (fixed rule, no setting turns it off), one
   personal preference per message, starting with an unset
   interface language, then in a first setup `user-other-computer` (step 9), then `selected_hosts` (offer the current host) and quick or custom setup.
   Use `--describe --question <question-id>` for exact options; skip saved choices. Always ask the
   interface language and `selected_hosts`; never invent them. Only after they are answered, an
   explicit "use defaults" keeps factory defaults for the remaining quick-setup choices; report each.
   While no backup answer is saved (first setup, or the first run after updating a setup made
   before 0.17.0), also ask `user-backup-mode` once, in quick setup too; never ask it again.
   In custom setup or the apps group, ask `user-providers` (other providers for review or
   delegation; separate from `selected_hosts`). Unanswered means none: work stays on this provider.
   There also ask `user-worker-limit` (most workers an orchestrator runs at once: 3, a number
   through `user-worker-limit-count`, or no limit). Unanswered means 3; updates never ask it.
   In a first setup (quick too) and in the persona group, ask `user-work-style`. Unanswered keeps
   the current behavior; never pick it for the user. "From now on, work this way" saves
   `work_style` (`entrust`, `together` or `short`) through step 3; a change for this conversation
   only saves nothing.
   The terminal `hive setup --scope user --user-root <home>` is optional, only on request.
   A hidden tool PTY is not a user terminal; never wait for hidden input.
3. For a named setting, read only [reconfiguration](references/reconfiguration.md). Copy
   `answer_patch_template` from the status result without changing its `kind` or `schema_version`;
   fill only `answers` with the user's choices. Save the complete document as `<patch-file>`.
   For an authorized change, use the complete command:
   `hive setup --scope user --user-root <home> --answers <patch-file> --input-channel agent --apply --summary --output json`.
   Keep the explicit `--apply` mode; use the full preview if separate consent is needed.
   The CLI does not read answer documents from stdin. Get any unknown field key from the CLI's
   relevant question section; never translate labels into guessed keys. Never regenerate the
   full YAML after each answer, infer consent, or mark an Agent value as a direct human answer.
4. For incomplete work, use the CLI's exact `next_action` or the same-root `--resume` flow.
   Preserve its operation ID. An interrupted AI response is a reason to inspect status, not to
   apply again or restart the questionnaire. Monitor consent review uses the separate `--resume
   --review` flow; never silently revive cancelled monitoring.
5. Check the final status, exit code, saved choices, pending action and actual monitor evidence.
   Use `--summary --output json` for file apply/validate results: status is at most 4KiB and
   completion at most 8KiB. An enabled saved flag is not proof of a running monitor. Pending or
   failed work stays incomplete. Read [recovery](references/recovery.md) only for that failure.
6. When a setup result has `data.host_memory.question_pending: true`, ask once whether to turn
   off Claude Code's own auto memory, as one self-contained choice question: "off" first and
   marked recommended, then "keep", with the `reasons` in the interface language inside the
   question. For off, run `hive setup --scope user --section tools --claude-memory-off preview`,
   show the change with its `before_apply` advice (record memos to keep in Hive knowledge first),
   and apply with its `--confirm` digest only after approval; for keep, run
   `... --claude-memory-off decline`. Show the Codex and Antigravity lines as manual notes only.
7. When a setup result has `data.knowledge_optimization.question_pending: true`, ask once how
   often Hive knowledge cleanup is due, as one self-contained choice question: the recommended
   `weekly` first, then `biweekly`, `monthly` and `off`, each with its `effect` in the interface
   language. Run the chosen choice's `command` (`hive knowledge optimize schedule --period ...`).
8. When a wiki-section result has `data.cloud_sync.question_pending: true`, ask once where to keep
   Hive knowledge: this computer only (`off`, default), or this computer and a cloud together:
   `neon` (recommended), `mongodb`, `supabase`, each with its `effect`. Never word it as moving to a
   cloud: the local files stay the original and work offline. For a service run its `command` and
   follow the cloud reference of `knowledge-manage`. `off` needs no command.
9. Only in a first setup, and only while no answer is saved, ask `user-other-computer` right after
   the language: does the user have Hive on another computer? For "first" or "separate" run
   `hive setup --join first|separate --user-root <home> --output json`, which saves the answer. After
   "first", finish and apply this setup, then ask about a cloud copy as
   [reconfiguration](references/reconfiguration.md) describes. For
   "join" also ask `user-cloud-service`, finish and apply this setup, then run
   `hive setup --join <service>` and follow the cloud reference of `knowledge-manage`. For a
   computer that is set up already, the user's wish to use the knowledge of another one starts with
   `hive setup --join`; `data.cloud_sync.other_computer` tells whether it was answered.

Do not keep a separate questionnaire, re-ask saved choices, repeatedly fetch a schema, or launch a
Judge/subagent for ordinary setup. Explicit question explanations use
[the question view](references/questions.md). Use the selected interface
language for explanations; [language](references/language.md) is only a writing reference.

New setups default blocking and interruption off; existing choices are preserved or explicitly
reviewed by the CLI. A bare continue/resume or urgency never authorizes an opt-out. Optional
downloads, external delivery, hooks and monitor interruption retain separate exact consent.
Do not use a summary in place of a complete approval preview.

Never call provider APIs, obtain credentials, read foreign runtime/session state or plugin caches,
edit host-global configuration outside the CLI's consented preview-apply actions, install
CodexBar without consent, or change host model/fast settings.
Direct CLI setup makes zero provider-model calls. For optional AI explanations and model-choice
advice, suggest the lowest-tier model available on the current host for quick or custom global
setup, at medium effort and normal speed: for example Luna for GPT, Haiku for Claude or Flash for
Gemini. The names are examples; name only models the current host offers. Evidence covers setup
accuracy with Luna in Codex, not other models, measured speed or cost savings. Do not extend that
recommendation to custom project roles. Never change the user's model or speed settings.

When both scopes were requested, finish user setup and continue the named project through
project-setup. Otherwise do not inspect or create a project harness, compaction hook, Git commit
or push. Return control to the remaining authorized outer task after verified setup.
