# garden-github

## Intent

Have an agent go through the open issues now and then, and find those that no longer say something true: they're fixed,
a later decision settled them, or another issue covers them. It proves each one, and the person says yes once. What users
reported comes first, and none of them is left without an answer. It's also where the contribution policy is held to: nothing
on GitHub checks it.

## Scope

- In: judging the open issues of this repository, closing them after a yes, a comment where only a part is left, replies
  to users, and labels. Whether pull requests from others are something we take, and have what `CONTRIBUTING.md` asks for.
- Out: fixing issues, filing new ones, priorities beyond users first, what to work on next, and the code of a pull request,
  which is for `review-change`. Nothing runs on a timer.

## Triggers

- Should: "garden the issues", "which issues can we close?", "are there duplicates in GitHub?", "is #123 still valid?",
  "label the issues", "did any users report something?", "are there pull requests we don't take?".
- Should not: "fix #143", "file an issue for this", "what should we build next?", "review this pull request".

## Runtime contract

`SKILL.md` is all an agent reads. It needs `gh`, signed in.

## Evidence

From this repository on 21 December 2026, with 141 issues open.

| What was seen | What it led to |
| --- | --- |
| #406, #413 and #415 were fixed by `aaf2a9201`, `4e540e16b` and `5f8f31bc3`. None of these names an issue | Reading the subject of every commit, and searching for what an issue quotes |
| 36 open issues are named by a commit on `main`. The 13 commits that were read did a part, or only found it | A commit that names an issue is a lead |
| Of 14 files that open issues name and `main` doesn't have, six had moved, five were never in this repository, and three were deleted | So is a missing file |
| #417 and #430 are the same assertion of the same test, filed 13 hours apart | Comparing issues with each other |
| #320, #331 and #398 are designs that were put aside on purpose | "Not now" isn't "no" |
| On 22 December #460 was the only one of 411 issues from a user. Six commits had fixed most of its 12 problems, nobody had answered, and the user's own branch had fixes that `main` lacked | Users' issues first, taken apart, with a reply |
| An agent's doc was once taken for a decision, see the SPEC of `consolidate` | Only the person decides |

**Tried on 21 December.** An agent with only the skill looked at the 46 open issues from #380 up, and changed nothing.
It found the fixed ones and the duplicates above, and also #382, #385, #407, #411 and #422. It left #388 and #391 open,
which are still wrong. It took 4 minutes and 257,000 tokens. It had no verdict for an issue whose parts end differently,
and wasn't told to read the commits, which is how it found most fixes. Both are in the skill now.

**The first full run, the same day.** Three agents with the new wording read the other 91, in 4 minutes and with 895,000
tokens. They found six to close and three finished specs, and the person agreed to all nine. With the nine from the
first try that's 18 closed. Two closings failed after their comment was posted. Someone else was closing
and narrowing issues at the same time.

**Labels, on 21 December.** 46 of 120 open issues had none, and about 20 of those marked as bugs or without a label were
about our own tests and builds. Agents file nearly all issues, so the one that files it labels it, as `AGENTS.md` says,
and this finds what was missed. There are no priorities: agents would guess them.

**Pull requests, on 22 December.** The repository was about to take fixes from anyone, and features from nobody. The person
asked for this skill to hold them to it. Not tried yet, since there were none from outside.

## Maintenance

- Someone reopens an issue that this closed: find which proof was missing, and tighten that row.
- A fix or duplicate was missed: add the lead that would have found it.
- Take out what no longer decides anything.
