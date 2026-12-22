# catchup

## Intent

Someone comes back after a day and knows within a minute what's different, what others did and what waits for them, without
reading hundreds of commits. Asked for on 22 December 2026: the last 24 hours, with open pull requests and new issues, and if
possible since the last time it ran.

## Scope

- In: `main`, pull requests, issues, comments, workflow runs, releases, and threads that wait for the person. A report in the
  answer.
- Out: changing anything, judging whether issues still hold (`garden-github`), reviewing code (`review-change`), release notes,
  and crashes in Sentry. Nothing runs on a timer.

## Triggers

- Should: "catch me up", "what happened since yesterday?", "what did I miss this week?", "what have the others been doing?", "give me
  a standup".
- Should not: "which issues can we close?", "review the open pull request", "write the release notes", "what did this thread do?".

## Runtime contract

`SKILL.md` is all an agent reads. It needs `gh`, signed in, and `jq`. The mark is one line, a time and a commit, in the file
`catchup` in the git folder that all worktrees on a computer share.

## Evidence

From this repository on 22 December 2026, for the 24 hours before.

| What was seen | What it led to |
| --- | --- |
| 277 commits, 42 new issues, 55 closed, and no open pull request | Most of the skill is about what to leave out |
| `updated:` found at least 200 issues, most of them days old. Labels had just been added to many | Only `created:` and `closed:`, and comments by their own time |
| 14 of 80 comments were a bot's | They're left out |
| Two people push, one of them 19 of 278 commits | What others did has its own part, with more room than its share |
| Of nine runs, five had failed or were cancelled. A later release worked, and a nightly was still running | Only the last run of each workflow counts |
| A mark in the worktree would go with it, and one in a commit would be everybody's | It's in the shared git folder |
| The commit is remembered beside the time | `git log --since` goes by the date in a commit, not by when it got to `main` |
| `date -d` isn't on a Mac | Times come from `jq` |
| One after another, the calls to GitHub took 5 s, and side by side 1.6 s | They run side by side |

**Tried the same day.** An agent with only the skill reported on those 24 hours in under 2 minutes, with 109,000 tokens and about
75 of 278 messages opened. The report was right about what mattered, but too long, at about 35 items. Its notes led to these:

| What it ran into | What changed |
| --- | --- |
| "About 25 lines" and six parts don't fit together | Each part has its own limit |
| The best of "Waits for you" wasn't collected: a missing key, a setting, something tried only against a pretend service | A step that looks for what a person still has to do |
| A cancelled nightly hid the failed one before it, and nobody may repeat either | How releases and nightlies stand, and when one waits for the person |
| Nothing said who waits for an answer on an older issue | `outside`, with who had the last word |
| A failed call looked like nothing found | It says `FAILED` |

## Maintenance

- Someone says "I knew that", or asks about something it left out: change what the report puts first.
- It's asked for on several computers a day, and repeats itself: the mark would have to be with the gateway.
- Take out what no longer decides anything.
