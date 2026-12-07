---
name: quick-answer
description: (quick-answer) Answer a self-contained question after required usage and knowledge gates, without project inspection, external research, multi-step work, or mutation. Preserve reusable user statements only through the separate memory gate.
---

# Hive Simple Question

Answer directly after the required pre-quick-answer gates complete.

## Isolation

- Do not read project files, run state, or role state. Use only the single bounded retrieval result
  already produced by `$aigent-hive:knowledge-recall`, if any.
- Never read project memory or the Wiki directly, invoke a subagent, or begin orchestration.
- Apart from the required usage and knowledge gates, do not call another tool, access current
  external data, launch another worker, or start a run. When a required gate fails or is
  forbidden, say so and ask how to proceed instead of skipping it silently.
- Do not create or modify project files or capture the quick-answer as knowledge.
- If the user's own message contains a durable reusable preference, fact, or workflow, let the
  separate `$aigent-hive:knowledge-capture` completion gate review only that statement. Ordinary
  questions, greetings, acknowledgements, quick-answers, and agent inference remain write-free.
- Keep the quick-answer proportionate to the question.
- For a Hive command question, point to the CLI help instead of listing flags from memory:
  `hive --help` lists commands by purpose, and `hive <command> --help` shows required and
  optional options with examples. A mistyped command or option prints close suggestions.

## Boundary

If an accurate quick-answer depends on repository state, fresh external data, mutation, or multi-step execution:

1. End this isolated Skill route; do not guess an answer that needs evidence.
2. Continue with relevant read-only investigation already authorized by the user's request.
3. Ask only for a material missing user choice or new authority. A route change is not task completion.
