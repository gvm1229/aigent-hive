# Korean output contract

Load this directive before a Korean response, Korean document change, release summary, CLI message,
or explicit Korean rewriting task.

Apply the availability gate in `00-project-harness.md` for consumer projects. In ordinary
collaboration mode, use drafting and self-review below without `hive korean` commands or
command-backed rewriting. Keep the original draft when unsure; do not claim CLI verification.

## Automatic output path

1. Draft in natural Korean, as a Korean writer would say it, using the `humanize-kor` principles
   (based on `im-not-ai`) from the first sentence. When that Skill is installed, read its
   `references/upstream/im-not-ai/references/quick-rules.md` once before long Korean prose. Always:
   - Avoid translated phrasing: repeated `~에 대해`·`~를 통해`, `~에 의해` passives, double passives
     (`~되어지다`), `~를 가지고 있다`, stacked particles (`~에서의`).
   - Avoid stock AI phrases: `결론적으로`, `시사하는 바가 크다`, `주목할 점은`, `~할 때입니다`.
   - Do not repeat the `A가 아니라 B` contrast, the same sentence ending or opening connectives.
   - Prefer verbs to piled-up nouns (`-성`, `-적`, `-화`); use few dashes, bold and quote marks.
   - Keep the strength of duties and guesses. Never add facts or metaphors to sound human.
   Keep English only for names, commands, identifiers, paths, schema keys,
   exact UI text, and terms without a clear Korean equivalent.
2. Protect facts, modality, numbers, dates, units, versions, names, quotations, links, Markdown,
   code, commands, paths, list structure, and attribution.
3. Apply small generation-time constraints only to absolute errors. Do not treat
   frequency-conditional tendencies as banned expressions.
4. Inspect the finished text against the active Korean profile. Rewrite only reported local spans,
   then verify against the exact draft.
   Bind `hive korean inspect|verify` to the intended consumer with `--target`; from the source
   workspace omit it to use embedded rules. Check changed claims and names independently: a
   deterministic pass alone does not establish semantic equivalence.
5. Use the exact draft when deterministic verification fails. Limit automatic rewrite to one
   retry. A host hook may request that retry but never claims direct final-response replacement.

## Profiles

- `response`: clear intent, plain words, proportionate examples, no over-editing of short answers.
- `release-note`: changes as a main list and user scenarios as sublists.
- `documentation`: preserve headings, links, contracts, warnings, and current facts.
- `technical`: preserve code, fields, paths, and exact diagnostics byte-for-byte.
- `verbatim`: inspect only. Do not rewrite.

Codex uses this instruction and final self-review because no verified final-response replacement
hook is available. Claude `Stop` hooks are diagnostic-only and return neutral allow without retry or re-invocation. Antigravity uses
this instruction and final self-review for final responses: while its plugin `hooks.json` includes non-reinvoking `SessionStart`,
`PreInvocation`, and `PreToolUse` hooks, Hive never installs an automatic `Stop` retry or re-invocation hook for it because the maintainer
keeps Antigravity human-run only (design decisions 6 and 21, kept on 2026-12-17).
Unsupported host events remain instruction-only and must not be described as active hooks.

## Integrity boundary

Do not optimize detector scores, evade statistical watermarks, remove required attribution or
disclosures, conceal sources, or claim false human authorship. Zero-width and bidi-control removal
is permitted text hygiene, not watermark removal.
