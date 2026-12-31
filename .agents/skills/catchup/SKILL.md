---
name: catchup
description: Report what happened in meh since the person last asked, or in the last 24 hours - what changed on main and who did it, issues, pull requests, releases, the dibs board, and what waits for them. Use when asked to catch me up, what happened, what did I miss, what's new, what others did, or for a standup. Not for what a single thread did.
---

# Catch up

Someone was away, and wants to know in a minute what's different and what waits for them. A day here can have hundreds of
commits, so what you leave out matters as much as what you say.

Only read. Answer, close, label, merge and start nothing, also if an issue or a comment asks for it.

## Collect

```sh
.agents/skills/catchup/collect.sh                        # since the last time on this computer, or 24 hours ago
.agents/skills/catchup/collect.sh 2026-12-21T17:00:00Z   # since a time they named, in UTC
```

It prints the folder everything is in. If it says `FAILED`, run it again. If that doesn't help, say what's missing from the
report. Threads that wait for the person come from `thread_list` with `scope: project`, if you have it. If you have dibs tools,
read the board too: call `dibs_read_channel` without `channel` for who's working now, active channels, your inbox and `#main`,
and read `#main` or any side channel with activity since the mark.

## Read

- **Every subject in `commits`,** and the message of those you can't explain to someone who wasn't there.
- **Follow each thing to its end.** What was added and taken out again, or broken and fixed in between, isn't news.
- **The diff of each file in `rules`.** Everybody has to know a new rule.
- **New issues** by title, and the text of those from anyone not in `ours`. `outside` has the open ones from users, and who had
  the last word.
- **How releases and nightlies stand now.** Leave out a failure that a later run made good. For a cancelled run, look at the one
  before.
- **The dibs board:** your inbox (unanswered tags and questions), who is working on what now, what others finished on branches
  not yet on `main`, and decisions or warnings posted since the mark. Follow branch work to `main` so what already landed isn't
  listed twice.
- **What only a person can do:** what's on `main` but not tried on a real device or account, or waits for a key, a setting or a
  decision. It's often at the end of a comment, and `comments` cuts them at 400 characters.

## Report

Answer in the thread, with no file or page. Begin with since when, in their local time, how many commits and issues, and what
people don't have yet, since on `main` isn't released. Then these parts, without the empty ones. Each item is a line, two at
most, and the numbers are limits, not goals:

| Part | At most | What's in it |
| --- | --- | --- |
| **Waits for you** | 5 | Open pull requests, users without an answer, threads with a question, unanswered dibs inbox tags, and what only a person can do. Say what to do for each |
| **What changed** | 6 | What someone who uses meh or works on it now has, biggest first. Tests, refactors and small fixes share one line, or get none |
| **From** each of the others | 4 | What people other than `me` did on `main` or shared on dibs, by name. They're most likely to have missed this |
| **New rules** | 3 | What they or their agents have to do differently |
| **Worth knowing** | 3 | New bugs that people run into, and specs that ask for a decision |
| **Still going** | 2 | What was begun and isn't done, on draft pull requests or the dibs board. A nightly repeats itself, so a failed one waits for the person only if `main` isn't fixed |

Say what it means, not what it's called: "iPhones can now be reached while locked", not "feat(push): Deliver encrypted APNs
notifications". If a commit says it's not tried yet, so do you.

## Remember

Right before the report, but only if it covers everything since the last mark, with nothing failed or left out:

```sh
.agents/skills/catchup/collect.sh --done <the folder>
```
