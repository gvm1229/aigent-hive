# 00. Editing discipline

Within the user's authority:

- Before coding, resolve uncertainty via read-only evidence; state material assumptions.
  Ask only for a material choice/new authority. Mention a simpler approach when appropriate;
  disagree when warranted. Pause only dependent work; continue independent authorized steps.
- Build only what's requested: no single-use abstractions, extra configurability or
  impossible-case error handling.
- Match style; don't polish adjacent code/comments/formatting, refactor unbroken code or delete
  unrelated dead code (mention it). Remove only orphans your changes
  created (imports, variables, functions); leave pre-existing dead code unless asked.
- Delete one-time temp scripts/probes (`*.tmp.py`, ad-hoc root scripts) right after use; never leave
  them in repo.
- Follow [rule writing](references/rule-writing.md) when editing directives/rules.
- Every changed line serves this request. Doc simplification follows 04's
  current-truth preservation procedure; this directive grants no knowledge deletion authority.
- Define/verify success criteria reproducibly; multi-step work uses the saved plan.
  Match checks to changed behavior (unit tests don't prove unrun workflows). Preserve valid claims
  when shortening docs. Continue until verified.
