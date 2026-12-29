# Use Hive on several computers

[한국어](multiple-computers.md)

Use the Hive knowledge you recorded at home on your work computer too. The knowledge is kept on your computer and in your own free cloud account together, and Hive keeps the connected computers in step by itself.

The files on each computer always stay the original. The cloud never replaces them, and new knowledge is saved in both places. Recording and searching work offline, and Hive sends the rest by itself once the internet is back.

## Before you start

- Version: Hive `0.17.0` or later on every computer
- Optional: everything else in Hive works without a connection
- Price: free plans only. Hive never pays for anything and never creates a paid resource
- What goes up: global knowledge, also when marked confidential, and the settings that follow you. Project knowledge stays on this computer only, with no backup in the cloud (what was sent earlier stays there but is no longer updated)
- Who can read it: anyone who can open that cloud account. There is no end-to-end encryption, which would let only you read it
- What stays here: knowledge and pages that hold text like a password, or a folder of a computer such as `C:\Users\name\notes`. Only those files stay on this computer, and the result of the sync names them. Hive never changes your text without telling you
- What you do yourself: sign in and allow access, in your own browser or terminal
- Never paste a password, a code or a key into an AI chat. Hive does not ask for one at any step

The screens below show the text Hive really prints. `…` stands for lines left out. `<code>` and `<computer>` differ every time, so copy commands that contain them from your own screen, not from this page.

### Choose a service

| Service | Good for | How you sign in |
| --- | --- | --- |
| Neon (recommended) | Most people. It does not pause when unused | Open the link from the screen in your browser and allow access |
| MongoDB Atlas | People with an account. A new internet address must be added when yours changes | Install the official program `atlas`, then sign in from your own terminal |
| Supabase | People with an account. It pauses after one week without use | Sign in from your own terminal |

The examples use Neon. For another service, replace `neon` in the commands with `mongodb` or `supabase`.

## Connect for the first time

Do this on the one computer you use most.

### 1. Start the connection

```console
hive knowledge cloud connect --provider neon
```

If you are not signed in, you see:

```text
Please sign in to Neon. Open the link that `npx neon@9.23.0 login --keyring` shows within ten minutes, sign in and allow access. Hive goes on after that. If you are signed in already, check your internet connection.
```

### 2. Sign in

Run this in your own terminal, open the link it prints in your browser and allow access. If the `neon` program is already installed, use the command on your screen.

```console
npx neon@9.23.0 login --keyring
```

### 3. Check and connect

Run the command of step 1 again. Hive shows what it would send. Nothing is created or sent before you confirm.

```text
Keep your Hive knowledge on this computer and in Neon together? Nothing is created or sent before you confirm.
- Place: a new project `hive-knowledge` in the organization Home, region <region>
- Price: the free plan is confirmed
- Knowledge to send: 1 global. This includes 0 marked confidential
…
1. Connect (recommended)
   hive knowledge cloud connect --provider neon --confirm <code>
2. Stop here (nothing changes)
```

Copy the command below choice 1 from your screen and run it. When it is done:

```text
Connected to Neon. Your knowledge is kept on this computer and in Neon together. The files here stay the original and work offline.
From now on Hive syncs by itself in the background when a session starts and after knowledge is recorded. Turn it off with `hive knowledge cloud auto off`.
```

If anything stopped on the way, run the command of step 1 again. It goes on where it stopped.

### The database password of the Supabase project

Supabase wants a database password for every new project. Hive makes a random one and does not show, log or save it. After Hive created a new project, you change this password once on the website yourself.

- Note: the official Supabase program takes this password only as a part of its command. For the few seconds in which the project is created, other programs on the same computer can see it. Security software that records every command may keep it
- Why you: Supabase lets nobody but you change this password, and only on its website
- Where: on the Supabase website, the project `hive-knowledge` → Database → Settings → Database password. The result of connecting shows the address
- The connection keeps working after the change. Hive does not use this password, so nobody needs the new one

After the change, this ends the reminder:

```console
hive knowledge cloud connect --provider supabase --password-changed yes
```

## The choice when you update

The update to `0.17.0` ends with one question. If an AI app did the update, the next session asks it.

```console
hive update
```

```text
  Keep a copy of your Hive knowledge in a cloud too?
…
    1. Keep it on this computer only (default)
    2. Keep it on this computer and in a cloud together (the files here stay the
       original and work offline)
    3. Keep it on this computer and in the cloud my other computer uses together
       (the files here stay the original and work offline)
    4. Decide later
```

| Answer | Choose it when | What happens |
| --- | --- | --- |
| 1 | You use one computer and need no cloud | Everything stays as it is. Hive does not ask again |
| 2 | This is the first computer, or you want to be safe if it breaks or gets lost | Go on with [Connect for the first time](#connect-for-the-first-time) |
| 3 | Another computer is connected already | Go on with [Add another computer](#add-another-computer) |
| 4 | You are not sure yet | Nothing changes. The next update asks once more |

The update counts as successful even if the connection fails. To change your mind later, start one of the two procedures yourself.

## Add another computer

### 1. See the steps on the connected computer

```console
hive knowledge cloud add-computer
```

```text
On the other computer
1. Install Hive, unless it is there already: `npm install -g aigent-hive`
2. Connect: `hive setup --join neon`
3. When it asks, sign in to the same Neon account as on this computer
This holds no password or key, so you can send it in a note or message.
```

### 2. Install Hive on the new computer

Skip this if Hive is there already.

```console
npm install -g aigent-hive
```

### 3. Finish the first setup there

Skip this if the computer is set up already. To the question `Do you use Hive on another computer?`, choose the answer that starts with `Yes, keep it on this computer and in that cloud together`, then choose your service.

```console
hive setup
```

### 4. Connect the new computer

If the first setup went straight on to the connection, follow the screen. Otherwise run this command. Sign in to the same account as on the first computer.

```console
hive setup --join neon
```

```text
Keep your Hive knowledge on this computer and in the Neon your other computer already uses, together? Nothing is received or sent before you confirm.
- Place: the existing project `hive-knowledge` in the organization Home
- Price: the free plan is confirmed
- Knowledge to receive: last sync 2026-12-25, 1 pieces of knowledge (counts project data sent earlier; only global knowledge is received)
…
1. Connect (recommended)
   hive setup --join neon --confirm <code>
```

Copy the command below choice 1 from your screen and run it. Hive connects to the existing knowledge and creates no new project.

### 5. Check the connection

```console
hive knowledge cloud status
```

```text
Connected computers, as of the last sync
- Windows computer 1 (this computer) · last sync 2026-12-25
```

The second computer adds one line to this list. Hive never sends the real name of a computer; it uses numbers.

## Every day

- Hive syncs by itself when a session of your AI app starts and after knowledge is recorded
- If you did not trust the hook (a small program the app runs at set moments) in Codex, or did not register it in Antigravity, Hive syncs by itself only after knowledge is recorded
- Without internet, recording and searching keep working. Hive sends the changes when the connection is back

### Sync right now

```console
hive knowledge cloud sync
```

```text
Synced with the cloud.
```

### When two computers recorded different things

Hive keeps both versions and asks you.

```console
hive knowledge cloud conflicts
```

```text
Two computers recorded different knowledge about the same topic (`editor`). Which one is right?
- This computer: Prefers a paper-colored editor (subject tools/editor)
- Cloud (another computer): Prefers a bright editor (subject tools/editor)
The answer applies to every connected computer.
1. Use this computer's
…
2. Use the cloud's
…
3. Keep both
…
4. Decide later (nothing changes now)
```

## Match the settings

- Shared: language, about you, persona, Skills, usage thresholds, Discord channel numbers and a few more
- Separate on each computer: the AI apps you use, folders, the backup location, the number of workers
- Never sent: passwords, keys and tokens

### See the settings of the other computer

Values of another computer apply only after you choose them.

```console
hive knowledge cloud settings
```

```text
Use the Hive settings of your other computer here too? Nothing changes before you choose.
- Persona (`persona`): now kind Balanced → then kind Strict
Hive backs up the present settings first, and you can take the change back later.
1. Apply all of them (recommended)
   hive knowledge cloud settings --apply <code>
2. Keep the present settings on this computer
   hive knowledge cloud settings --keep persona
3. Decide later (nothing changes now)
```

### Take the change back

```console
hive knowledge cloud settings --undo yes
```

```text
The settings of this computer are back to what they were. They now follow only this computer, and the others stay as they are. To share them again: `hive knowledge cloud settings --share all`
```

## Bring an old computer up to date

For a computer you have not used for a long time and that still holds old knowledge.

### 1. Update first

```console
hive update
```

Update all connected computers together. A computer on an early `0.17.0` test build without shared settings stops syncing once another computer has sent its settings. Its own knowledge stays, and it syncs again after the update.

### 2. Connect and choose how to combine

Choose answer 3 in the last question of the update, or run this command. After you confirm the connection, Hive asks how to combine both sides.

```console
hive setup --join neon
```

```text
This computer already holds 2 pieces of Hive knowledge. How should they meet the knowledge in Neon? Either way, what only this computer has is neither sent nor deleted before Hive shows you the list and asks.
1. Follow the cloud (recommended): where both differ, back up and use the cloud
   hive setup --join neon --merge cloud
2. One by one: where both differ, keep this computer's and choose for each later
   hive setup --join neon --merge one-by-one
3. Leave this computer as it is: cancel, nothing changes
   hive setup --join separate
```

### 3. Decide about knowledge only this computer has

You may have deleted it on another computer already, so Hive asks before it sends anything. Files that change or go away are first backed up in the `hive-backups` folder. Run the command below your answer on your own screen.

```text
Only this computer has these 1 pieces of knowledge. They may be deleted on your other computers already, so Hive has not sent them. What should happen to them?
- 2026-12-25 · Prefers tabs of four
1. Send all of them, so the other computers get them
   hive knowledge cloud sync --local-only upload
2. Keep them only here (they are not sent later either)
   hive knowledge cloud sync --local-only keep
3. Back them up, then delete them here
   hive knowledge cloud sync --local-only delete
```

## Block a lost computer

### 1. Choose the computer

Run this on another connected computer that you still have.

```console
hive knowledge cloud remove-computer
```

```text
Which computer should lose its access? Hive asks once more after your choice. No knowledge is deleted.
1. Windows computer 2 · last sync 2026-12-25
   hive knowledge cloud remove-computer --computer <computer>
```

Choose with the command on your screen and confirm once more. Then the computer is blocked:

```text
Windows computer 2 is blocked. The knowledge in the cloud and this computer stay as they are.
If the computer is lost, change your Neon password on its website and sign out everywhere. A Neon sign-in that is still on that computer could connect it again.
```

### 2. Change the password of the service

- In your browser, change the password of the service and sign out on all devices. Otherwise a sign-in left on the lost computer could connect it again
- Limit: knowledge the lost computer already received stays on it, and Hive cannot delete that

### If you use Supabase

All computers share one key, so one computer cannot be blocked alone. Follow the command of step 1: create a new secret key in your browser and delete the old one. Then run this once on every other computer you keep.

```console
hive setup --join supabase
```

## If you do not know whether you use a cloud

### Check on the computer you use most

```console
hive knowledge cloud status
```

A computer without a connection shows:

```text
Cloud sync is off. Your knowledge is only on this computer.
```

A connected computer names the service in the first line:

```text
Connected to Neon. Project: project-1
```

### If you cannot use that computer now

Choose `I do not remember` when Hive asks for the service. Hive then starts with the services you already have an account with. If you have none, there is no need to open one.

```console
hive setup --join
```

```text
Which service keeps the Hive knowledge of your other computer? After you sign in there, Hive finds it and connects. No new project is created.
1. Neon
   hive setup --join neon
2. MongoDB Atlas
   hive setup --join mongodb
3. Supabase
   hive setup --join supabase
4. I do not remember
   hive setup --join unsure
```

### If Hive finds no knowledge

Most often you signed in to another account, or the computer you use most is not connected yet. Check in the order on the screen.

```text
The Neon account you signed in to (organizations: Home) holds no Hive knowledge of another computer. The knowledge on this computer stays as it is.
What to check, in this order
1. On the computer you use most, run `hive knowledge cloud status`. If it names no service, first run `hive knowledge cloud connect --provider neon` there
2. On this computer, sign in to the same Neon account as on that one
3. On this computer, run `hive setup --join neon` again
```

## Free limits

Read on the official pages on 2026-12-24. They can change, so check the official pages for the present values.

| Service | Storage | Other limits | Over the limit | Unused for long |
| --- | --- | --- | --- | --- |
| [Neon Free](https://neon.com/docs/introduction/plans) | 1 GB per project | 5 GB transfer and 100 CU-hours a month | Stops, no bill | Does not pause |
| [MongoDB Atlas M0](https://www.mongodb.com/docs/atlas/reference/free-shared-limitations/) | 0.5 GB | 100 operations a second, 10 GB transfer per 7 days | Slows down, no bill | Pauses after 30 days |
| [Supabase Free](https://supabase.com/pricing) | 500 MB | 2 active projects, 5 GB transfer | Restricted, no bill | Pauses after 1 week |

- At 80% of the storage Hive tells you and shows how to make room
- At 95% only sending stops. Receiving and the knowledge on this computer keep working
- If Hive cannot confirm that the account is free, it stops and shows the reason and a free alternative
- Resume a paused project yourself on the website of the service, then sync

## Disconnect

```console
hive knowledge cloud disconnect
```

```text
This computer is disconnected from the cloud. Your knowledge here and the copy in Neon stay as they are. To delete the copy too, delete the project `hive-knowledge` yourself on the Neon website. Do not delete it while another computer uses it.
```

Neon keeps a deleted project for a while so that it can be recovered.

## What was checked

- Checked: the commands and screens of this guide. On 2026-12-26 we ran connecting, syncing both ways, conflicts, shared settings and disconnecting on real Neon, MongoDB Atlas and Supabase accounts, with separate user folders on one Windows 11 computer
- Not checked: a sync after resetting the database password on the real Supabase website. Creating a new project and connecting to it was checked with `0.17.0-test.37`
- Not checked yet: two physically different computers, macOS and Linux, running inside the AI apps, and the screens after a free limit is exceeded
- If your screen differs from this guide, follow the screen

## Keep one piece of knowledge only on this computer

You can mark one piece of knowledge to stay only here. Tell your AI tool which piece and ask it to keep that one on this computer only. It finds the number of the piece and runs `hive knowledge cloud keep-here --claim <id> --answer yes`.

- Marked knowledge is never sent to the cloud and is left out of export files. A newer text that replaces it keeps the mark. Other knowledge with exactly the same text stays here too, unless it was sent before. The command also works on a computer without a cloud
- Hive's backup of this computer keeps it, with the mark
- Some knowledge without a mark stays here along with marked knowledge: knowledge with exactly the same text, knowledge that a later scan found in the same source, and earlier versions of marked knowledge. `hive knowledge cloud status` lists their numbers and the numbers of the marks that keep them
- A mark can be removed only from knowledge that carries it itself, with the same command and `--answer no`. With the number of knowledge that only stays along, nothing changes and Hive names the marked knowledge. With several marks it stays until all of them are removed
- Removing the mark of current knowledge also removes the marks of its earlier versions. An old mark that keeps other knowledge here stays, and Hive names it
- Knowledge your other computers already use cannot be marked. To stop using it everywhere, forget it
- Note: putting back a backup made before you marked it can remove the mark. Mark it again afterwards
- Note: an older Hive on this computer cannot read a marked knowledge file

A first connection sends current knowledge only. After that, the steps in between and a forgotten last text that follow from knowledge in the cloud are sent too, as replaced or forgotten, so your other computers reach the same answer. Marked knowledge and text that holds a password or a folder of a computer are not sent.

- Note: personal text you wrote by mistake can reach the cloud even if you correct or forget it right away. Mark what must stay on this computer before the next sync
- Note: a confidential label does not stop sending. Confidential text you wrote by mistake can reach the cloud even if you correct or forget it right away. Mark it to stay on this computer first
- Held back: when your other computers could not follow a history to its newest text (marked knowledge in it, or texts in a row that cannot be sent), Hive holds back the newest text together with the record that the old one was replaced. Until then they keep using the old one. `status` names the knowledge and the reason
- Releasing it: when a mark holds it, remove the mark, which also sends that text to the cloud. When text that cannot be sent holds it, forget the old knowledge on another computer; the newest text then goes
- Note: when forgotten knowledge passed its end date and was deleted before it was first sent, your other computers keep using the old one
- Note: when marked knowledge passes its end date and is deleted, other knowledge with the same text no longer stays here

To stop your other computers using the old text, forget it on one of them. If this computer then asks which content to use, either answer leaves it forgotten everywhere; "Use the cloud's" is the simple one.

When connecting asks what to do, keeping knowledge on this computer (`--local-only keep`) marks it the same way. Sending (`--local-only upload`) sends only unmarked knowledge and never removes a mark.
