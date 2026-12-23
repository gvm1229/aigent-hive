# Stable Plan Gate

- Keep stable publication blocked while any active in-scope checklist item is incomplete. A future
  candidate is excluded only when `PLAN.md` names its exact IDs and target version.
- Mac checks must pass (`local-ci.md`).
- Handle every open `sync-pr-needed` issue or record on it why it waits; otherwise a stable release
  ships outdated sources or a broken weekly job unnoticed.
- Stable needs a uniquely numbered public test version first.
- A post-test change resets the affected acceptance item and requires the next numbered test.
- Never use a stable channel that supplied the first or only evidence for product behavior,
  packaging, installation, performance, migration, or recovery.
