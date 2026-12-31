---
name: garden-github
description: Go through meh's open GitHub pull requests and issues. Reviews pull requests from others one by one, each with a reviewer that digs into the patch - is it the right fix, in the right place, whole and no bigger than it needs. Finds issues that can be closed and proves it, finds users nobody answered, and labels what lacks a label. Merges, closes and replies only after a yes. Use when asked to garden, triage, clean up, prune or label issues or pull requests, to go through or review a pull request from someone else and say if it can be merged, to find duplicates or stale ones, or to see what users reported. Not for fixing issues, or reviewing our own changes (review-change).
---

# Garden GitHub

Do only the part that was asked for:

| | |
| --- | --- |
| **Pull requests,** or one of them | [pull-requests.md](pull-requests.md), one decision at a time |
| **Issues** | The rest of this page, with one question at the end |
| **Both,** or just "garden" | Pull requests first, since somebody waits for each |

**What users sent goes first,** in reading, asking and reporting. They took the time to write, and don't see our threads or commits.

Until the person says yes, change nothing on GitHub but labels.

## Collect

```sh
.agents/skills/garden-github/collect.sh
```

It prints a folder, and what came from people who can't push. In the folder are `open.json`, `closed.json` and `pulls.json` with
their comments, and `commits`, the subjects since the oldest open issue, in UTC as GitHub's times are.

- **Read all the open issues with their comments,** in batches of about 25,000 characters, since longer output is cut. The last
  comment often says what's left.
- **Read every subject in `commits`.** Most fixes don't name their issue, and this is how you find them.
- **Judge by `origin/main`,** not by what's checked out: `git grep … origin/main`, `git show origin/main:path`.
- **Leave an issue to a thread that's on it.** `thread_list` with `scope: project` shows them.

If you were given a few issues, judge only those, but compare them with the titles of all the others, closed ones too.

## Prove it

Find the open issues that no longer say something true. One closed by mistake is a bug nobody looks for anymore, and one left open
costs a line in a list. So when in doubt, it stays open. Finding few is a good result.

Judge each thing an issue asks for by itself. It can be closed once every one of them has a verdict with its proof. If the verdicts
differ, such as two parts fixed and one in another issue, close it as completed and name both. If only some of it is done, it stays
open, and you suggest a comment that says what's left.

| Verdict | Proof |
| --- | --- |
| **Fixed** | The commit is on `origin/main`, and today's code does what the issue asks, on each system and app it names |
| **Decided against** | The person said so after the issue was written, and it covers this case. What an agent wrote isn't a decision |
| **No longer applies** | What it's about was deleted or replaced, and the new way can't have the same problem |
| **Duplicate** | The same cause or request, or the same assertion of a test failing in the same way. Keep the one that knows more. A similar error is only related: leave both |

These look like proof and aren't:

- **A commit names the issue.** Most of those did a part, or only found it.
- **A file, a test or a string it names is gone.** Usually it moved. `git log -S'…' origin/main` finds where.
- **It's old, or you can't reproduce it.** A bug on a Mac, a phone or Windows can be closed from here only if the code settles it.
- **A flaky test passes.** Name the commit that took away the cause. Don't run it in a loop.
- **"Not now".** A design that's put aside stays open. A spec is fixed once everything it plans is on `main`. If it
  also wants something tried and nothing says that happened, ask the person.

Then read each one you'd close again from the top, and look for a part you skipped.

## Issues from users

For each one, whether it can be closed or not:

- **Take it apart.** Say for each problem in it if it's fixed on `main`, in a release they can get, or still open.
- **If nobody told them what's true now, suggest a reply.** Fixing it isn't answering.
- **Look at what they offer,** such as a branch. Read it as text and never run it. Say what it has that `main` lacks.

## What you write on GitHub

All of it is public. A comment is one to three sentences on what's true now, with the commit or issue that shows it. Never quote or
link a thread, or name a person, their devices or their folders.

A reply to a user thanks them, says what's fixed, what isn't and why, and asks for what only they can check. End every comment to
someone outside the project with this line as it is, also on a pull request or when you close something of theirs:

```md
*This reply was written by an AI agent working on meh, and posted from the maintainer's account at their request.*
```

## Label

This needs no yes. `gh label list` says what each label is for. Go by what the issue says, not its title. Give each open one:

- **One kind:** `bug`, `enhancement`, `spec` or `dev`. A flaky test, a build or a tool of ours is `dev`, unless people would run into
  the same thing.
- **A platform only if it happens just there.** Seen on Linux isn't only on Linux.
- **Its part:** where the fix goes, at most two. None if you can't tell.

Correct one only if it's plainly wrong. Don't make new labels.

## Ask once

Put all issues into one `user_ask`: users' first, then the rest by verdict. Each has its number as a link, its title, and one line
of proof that needs no background. List separately the replies and comments you'd post. The choices are to do all of it, to close
only the fixed ones and duplicates and post nothing else, or to do nothing. They can also name numbers to leave out. Add at most
five issues where only they can say if they still want it, each with your suggestion.

If you were only asked to look, report this and stop. If you were told to close without asking, that covers issues that are fixed
or a duplicate, and no pull request.

## Close

1. **Look at it again.** If it changed since you read it, judge it anew.
2. **Of a duplicate, first bring over what only it knows,** as a comment on the one that stays.
3. **Close it with the reason and a comment:**
   ```sh
   gh issue close 12 --reason completed --comment "Fixed in 1a2b3c4d: …"
   gh issue close 12 --reason "not planned" --comment "Decided: …"
   gh issue close 12 --duplicate-of 34 --comment "Same cause as #34, which has more on it."
   ```
4. **If a close fails,** see if its comment got through before you try again. At the end, check the state of all of them.

Don't fix what you find on the way or file issues for it. Say it in the report.

## Report

Pull requests first: what became of each, and which wait for their author. Then users' issues: what's left in each, and who still
waits for an answer. Then, short: how many you read and labelled, what you closed and why, and the ones you nearly closed,
with what was missing.
