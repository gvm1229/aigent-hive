# Cloud copy

Read only when the user wants the same Hive knowledge on several computers, a copy in a cloud
database, or to see, sync or end such a connection. It is optional: without it nothing changes.

Services, in this order: `neon` (recommended), `mongodb` (MongoDB Atlas), `supabase`. Hive uses
free plans only. When it reports a paid or unknown plan, show its text and stop; never look for a
way around it, and never pay, upgrade or add a payment method.

## Connect

1. Ask which service unless the user named one, then run
   `hive knowledge cloud connect --provider <service> --output json`.
2. Do exactly the one thing in `next_action`, then follow the next result the same way:
   - `data.choices` present: ask `message` as one choice question in the user's language, keep every
     fact in it, and run the `command` of the chosen answer. An answer without a command changes
     nothing.
   - `hive.cloud-sign-in-needed`: only the user signs in. For Neon run the named command and give
     the user the link it prints. For MongoDB and Supabase the user runs it in their own terminal.
   - `hive.cloud-not-ready-yet`: wait a minute and run the same command again.
3. `hive.cloud-connected` ends it. Running `connect` again after any interruption goes on where it
   stopped, so never start over or create a project by hand.

The confirmation screen lists the place, price, how much knowledge goes up, confidential items
included, and who can read it. Its answer belongs to the user, also in autonomous work: never pick
it, and never pass `--confirm`, `--plan`, `--address` or `--key-file` without the user's answer to
that screen.

## Use

- `hive knowledge cloud sync --output json` receives and sends now. Report `data.sent`,
  `data.received`, `data.backups`, `data.conflicts` and `data.notices`. A conflict keeps the content
  of this computer. `hive.cloud-mass-delete-question` needs the user's answer.
- `hive knowledge cloud status --output json` reads only this computer.
- `hive knowledge cloud disconnect --output json` removes the key here. Knowledge and the cloud copy
  stay; only the user deletes the project, on the website of the service.

## Boundaries

- Passwords, keys, codes and connection strings never enter the chat, a file, a log or a command.
  Do not run the services' own commands to show them, and do not read Hive's credential entry.
- Do not edit `wiki.cloud` in the user setup or files in `.hive/runtime/cloud/`.
- When the cloud is unreachable, local knowledge keeps working. Say so and go on.
- The commands are the same in Claude, Codex and Antigravity.
