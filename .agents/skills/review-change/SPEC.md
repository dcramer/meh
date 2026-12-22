# review-change

## Intent

Write down how changes to meh are reviewed, so that our own work and somebody else's fix are held to the same. The person
asked for it when opening the repository to pull requests: a fix is welcome, but isn't ready until it's audited and made at the
right level.

## Scope

- In: how much review a change needs, whether it's at the right level, asking for the review and acting on it, and pull
  requests from others.
- Out: what we take, which is in `CONTRIBUTING.md`. Conventions, in `AGENTS.md`. Who decides what, in `docs/architecture.md`.
  Refactoring (`consolidate`), and nothing that runs on GitHub or a timer.

## Triggers

- Should: "review this before it lands", "get a second opinion on this fix", "audit this change", "look at PR #12", "can we
  merge what they sent?".
- Should not: "tidy up what we just built", "which issues can we close?", "review the codebase", "fix #143".

## Runtime contract

`SKILL.md` is all an agent reads. It works without meh, since contributors may not use it. It needs `gh` for a pull request.

## Evidence

From reviews in this repository in December 2026.

| What was seen | What it led to |
| --- | --- |
| A review of "Send now" found 13 problems, some of which lost a message. Ten were fixed, one went into the commit message and one was left on purpose | Anything more than a small change is reviewed |
| One of the 13, called certain, was wrong: Tokio does what the reviewer said it doesn't | Check each finding |
| The second look at those ten fixes found two more ways to lose a message or stop a thread | The same reviewer looks once more |
| Three commits about limits and ports: ten findings, among them a commit message that wasn't true, and a rule that missed code already here | Ask if the message is true |
| Signing releases: seven findings, then five more when the change was reworked meanwhile | Review the design first |
| The briefs that worked named the commits, what's decided and where to look, and allowed no changes | "Ask for it" |
| 13 of 17 consolidations had lost something, and nearly always only the review saw it | The SPEC of `consolidate` has them |

**Two models reviewed this skill** before it landed, and agreed on most of what they found. It read a pull request and checked
it out later, so somebody could push in between. It listed what runs by itself without `.cargo/`. `gh pr view --comments` leaves
out the description when it isn't a terminal. A small change to the updater never reached the row that asks for two reviewers.

`AGENTS.md` told every agent to push to `main` or merge its own pull request, also one that works for somebody else. It now
sends those to `CONTRIBUTING.md`.

**Not tried yet:** a pull request from outside. There were none until now.

## Maintenance

- A bug lands that a review should have found: see what the brief left out, and add that to "Where to look".
- A pull request from outside goes wrong: change the step that should have caught it.
- Take out what no longer decides anything.
