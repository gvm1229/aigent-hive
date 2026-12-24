# Worker sessions: one session, one task

Details of section 6 of the orchestrator Skill. They apply to local and cloud workers alike.

## Same task or a different one

- Same task: the same plan item (task ID) and the same branch and PR. Without a plan, the task the
  session's first brief names. All three match, or it is a different task.
- A new defect or follow-up item that a task brings up gets its own task ID, so it gets a new session,
  even when it touches the same files or the same worker found it.
- A different task never goes to a session that is finished, idle or waiting, however well it knows
  the code. Put what it learned into the new brief instead.
- Reason: in a session with mixed tasks the context, the branch and the slot record no longer match,
  and the user cannot tell which session does what.
- A documentation worker follows the same rule: one documentation task, branch and PR per session.

## Reviving the session of the same task

- Revive it to resume a stopped worker, to fix or extend the same task, to update its PR or to work
  in review comments.
- Revive it first, even stopped, archived or at a usage limit (after the reset): message or unarchive
  it; for a cloud worker, send a session message. It has the context of that task.
- Start a new session for the same task only once you confirm the old one cannot be reached or
  revived; say why.

## The only exception

The guide session `> USER HERE <` (`hive-slot: read-only`) is reused for every step only the user can
do. It does no task: it explains steps and passes results on.

## No new session in this turn

Some hosts open no session in a turn the user did not start, for example under Remote Control. Then:

1. Do not hand the task to another session, whatever its state.
2. Claim the slot and keep it reserved for this task.
3. Tell the user in one line which task waits and why.
4. Start the new session in the next turn the user starts.

What you may fix yourself (a few lines in one file) stays as section 2 says.
