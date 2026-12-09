---
schema_version: 1
pair_id: knowledge-rehome
topic_slug: knowledge-rehome
language: en
counterpart: ../ko/knowledge-rehome.md
title: "Rehome and the project pointer line"
summary: "optimize proposes moving misplaced facts with the 3 save choices; the hook only points at other projects."
tags: [knowledge, optimize, policy]
aliases: ["hook project pointer", "optimize rehome"]
sources:
  - "repo:crates/hive-cli/src/knowledge/optimize_rehome.rs#sha256:0269d9cfcaf56c65bac0cbd45e52da3ae393c5e1b1266ca382c96168df498ee6"
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#sha256:7d9a7e844f03db3fbdae849db26c0ad1275e341d89a6c127b0880ef48c031293"
  - "repo:crates/hive-wiki/src/optimize.rs#sha256:e2490b75cab7d92d9234ea5f4b9c80b3963c545b358fe5b3664d6a69dcc0c413"
links: [remember-scope-required]
reviewed_revision: "git:e2530b2aaefe3443421a0d5196bd4daec0f870fb"
status: active
---

# Rehome and the project pointer line

`hive knowledge optimize plan` proposes a `rehome` review item for a misplaced fact (a global
fact naming one catalog project, a user-wide project fact, a fact naming another project). The
review action takes remember's 3 choices (`scope`, `project`) and may name any active fact,
also one outside the plan; only `optimize adopt` moves it, after a full backup, keeping the
original deprecated, and `optimize restore --operation <id>` undoes the move. The plan also reports missing project
folders, orphaned project facts and deleted card files; without a catalog it notes
`project_checks_skipped`. The prompt hook adds one `retrieve --project` pointer line for another
named project, never its facts.
