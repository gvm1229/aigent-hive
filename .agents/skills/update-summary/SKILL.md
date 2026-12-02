---
name: update-summary
description: Write evidence-based Korean release announcements that promote Aigent Hive features and give subscribers reasons to update. Compare the requested releases; support clearly marked prerelease review drafts. Source-project-only.
---

# Update Summary

Create subscriber-facing Korean release summaries for this source workspace only. These are product
advertisements: make users want to update by showing what is new and why it matters. Ground every
claim in verified evidence; persuasion never permits invented capabilities, hidden costs, or guarantees.

## Workflow

1. Identify the requested baseline and target releases from canonical release notes, facts, plans, and release metadata. Normally compare consecutive stable releases; for an explicitly requested unreleased target, compare it with the latest stable and label the result a review draft.
2. Extract only verified improvements that an end user can notice, use, avoid, or understand differently. Exclude future candidates, internal investigation notes, unshipped changes, and developer- or contributor-only work.
3. Write a Korean Markdown title in this form: `# Aigent Hive v<current> 업데이트 내역:`.
4. Group verified changes into `## 새 기능`, `## 수정`, and `## 개선`, in that order. Omit a category with no changes; never insert an empty section or a filler “없음” item. Put a standalone `---` with blank lines around it between populated sections. Within each section, write one concise Korean main bullet per change, with practical examples and relevant limits in a two-space child list. Assign each change once: new capability, corrected incorrect behavior, or improved existing behavior. Lead with the user benefit; place setup choices and costs below it. Renames belong under improvements unless they fix incorrect behavior.
5. Measure the exact final Unicode character count after normalizing line endings to `\n` and trimming outer whitespace, as the delivery tool does. If it is at most 2,000 characters, do not summarize, shorten, or rephrase it because of length. If it exceeds 2,000, automatically revise and recount until it fits; never stop just to ask the maintainer how to handle the limit. Remove repetition and internal detail first, shorten overlapping examples next, and combine child bullets only when their meaning stays clear. Preserve the title, every distinct user-facing change, feature classification and core technical names, verified numbers, material costs, user choices, and compatibility or safety limits. Never truncate text mechanically, hide a feature, drop a warning, split the payload, or weaken factual accuracy to fit.
6. Compare only the baseline and target identified above. Do not describe a review draft as a released stable version, rebuild an artifact, publish a release, or change product harness files.
7. When preparing a stable release, save the exact Korean title and bullets to `docs/releases/<current>.subscriber.ko.md`. This is the canonical Discord message payload for that stable release.
8. Before stable approval, that path may hold review or wording-approved copy. State its unissued status in the accompanying response or project state, outside the sendable payload. Wording approval never authorizes release or delivery; do not describe unverified work as released.
9. Save the exact copy's byte digest in `docs/releases/<current>.subscriber.ko.sha256` as `sha256:<digest>  <current>.subscriber.ko.md`. Submit both files through the normal reviewed develop-to-protected-main PR. That reviewed PR is subscriber-copy approval; no per-release GitHub secret registration is required.
10. Delivery requires the version-independent `release-publication` environment variable `AIGENT_HIVE_SUBSCRIBER_APPROVAL` to equal `main-pr`. Any other value or absence blocks delivery. Configure it once; do not change GitHub settings for each release. The old per-release digest secret can be deleted. Delivery reads the notice and its matching one-line digest only from the released source commit, without rewriting either file. Changed copy requires another reviewed PR and a new release source; recovery sends only the original released copy. PR review does not itself publish or send messages.

11. For an explicitly approved correction, keep normal recovery unchanged. Bind the old published
    version and the reviewed replacement copy from a later release source. Use the existing protected
    environment and main-pr digest gate. Edit only with a known message ID; otherwise use the reviewed
    marked-correction path and record manual deletion when the old message cannot be addressed.

## Approved reference (required)

Before drafting any update note, read the [concise 0.11.1 example](../../../docs/releases/0.11.1.subscriber.ko.md)
as the tone reference. Use its short semantic noun phrases and clear nested benefits/limits.
Also read the [maintainer-approved 0.10.0 example](../../../docs/releases/0.10.0.subscriber.ko.md),
approved on 2026-09-01, for feature positioning and core technical names. Do not copy its
conversational endings. Preserve both historical examples; use the sectioned format above for new copy.
Apply the feature-positioning and output rules below as the final review checklist; revise any
draft that makes a new capability sound pre-existing or hides it behind setup guidance.
Transfer the approach, not its versions, features, figures, or fixed bullet count. Reverify every
new release claim. Preserve this approved example unless the maintainer explicitly revises it.
The stable delivery tool checks this exact file against its sibling approval digest before sending
the banner or summary.

## Complete feature context

- Explain every new feature for a person who does not know Hive's implementation: what it is,
  what the user gets, how to use it (a complete invocation or copyable host request), and the
  choices, costs and limits that affect use. A feature name or a few examples are not enough.
- For a set, enumerate EVERY shipped member with its public name, Korean name when available,
  plain-language role and invocation. The nine sub-functions require all nine, not selected examples.
  Distinguish a new entry to existing functions from a new underlying ability.
- Inventory the release's complete user-visible delta before drafting. Reconcile every item with
  the final copy; keep material disabled/unavailable functions visible beside the relevant benefit.
  Do not expose internal IDs or require developer vocabulary to understand the announcement.
- The 2,000-character limit never permits dropping members or feature context. Remove repetition
  and engineering detail first. Keep the existing title, approval digest and reviewed-PR delivery
  flow. A correction uses separately reviewed new copy; never rewrite an old release source or
  treat a wording change as release/delivery authority.

## Feature positioning

- Classify each change against the baseline as new, improved, fixed, or renamed. Say `추가` or `도입` for a new capability; do not call an existing capability new or make a new feature sound like routine settings guidance.
- Keep meaningful core technical names such as `벡터 데이터베이스` and `지식 그래프` visible in the main change, then explain their value in plain language. Exclude implementation minutiae, not the identity of the feature.
- Present optionality as reassurance after introducing the new feature: `벡터 검색(의미 기반 검색) 기능 추가` followed by the user's choice to enable it. Do not give optional setup a separate headline that obscures the addition.
- Use specific scenarios to sell verified benefits. Avoid unsupported speed, completeness, reliability, or effortless-setup claims; keep material consent, storage, waiting-time, and compatibility limits clear.

## End-user relevance

- Apply the [release-note audience rules](../../directives/08-human-documentation-style.md#release-notes-and-update-announcements), including conversational patch-note previews. The reader may be a developer but does not know Hive's internals.
- Draft the user outcome first, then attach only the limits needed to use or choose it. Do not use engineering work such as broader tests or authenticated historical bases as the headline; explain the update experience those changes support.
- Check the heading and first explanation without the supporting evidence beside them. If the reader needs Hive implementation knowledge to understand the improvement, rewrite them before delivery.

- Include a change only when it changes the installed product, installation or update experience, user workflow, safety protection, or user-facing understanding of a usable feature.
- Exclude GitHub Release language order or formatting, CI and test procedures, release verification records, repository plans, source documentation, internal catalog or projection work, and contributor workflows unless the change directly alters a subscriber action or outcome.
- In particular, do not report an English-first and Korean-second GitHub Release description format. It is a publication detail for developers and contributors, not a subscriber improvement.
- Test every candidate bullet with this question: “What can the subscriber now do, avoid, or understand differently?” Omit it when there is no direct answer.

## Output rules

- Use Korean for the title and bullets unless the requester explicitly selects another output language.
- Use concise, natural semantic noun phrases for both main and child bullets, ending with words such as `추가`, `수정`, `개선`, `보존`, `지원`, or `확인`. Do not use polite or declarative sentence endings such as `~습니다`, `~합니다`, or `~됩니다`, and do not mechanically replace them with `~함` or `~음`. Keep the user's benefit, choices, costs, numbers, conditions and safety limits explicit; avoid cryptic internal checklist wording. For an agent's separate review, use `리뷰` rather than presenting a `검토자` as the feature.
- Every bullet must state the subscriber benefit or changed capability; do not expose implementation, process, or publication details as an improvement.
- Preserve the three category labels and their order. Headings and separators count toward the same 2,000-character message limit. Do not repeat an item in multiple sections.
- Do not place the banner image or a webhook URL in the subscriber summary file.
- Preserve security boundaries. Describe blocked secrets or credentials only as a safety outcome; never include a secret-shaped example or value.
- Keep failed tests, retries, crashes, and their investigation in maintainer records. Never place them in release notes or Discord copy. Omit a claim without positive verification, while retaining any material supported-host or setup limit a subscriber needs.

## Scope boundary

This is an explicit source-project-only Skill. Keep it under `.agents/skills/update-summary/`. Do not add it to `harness/`, a product catalog, a release bundle, or a consumer project projection.
