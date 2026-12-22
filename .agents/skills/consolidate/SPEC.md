# consolidate

## Intent

After several similar changes, have an agent go back and bring together what they decided separately. It does what's
nearly always right by itself, leaves what's a matter of taste, and doesn't break anything on the way.

## Scope

- In: one area or a run of changes, and the checks that keep it from coming undone.
- Out: what to improve in the codebase as a whole, builds and tests (`upkeep`), bugs in a diff, new designs. Rules for
  all work are in `AGENTS.md`, and where code goes is in `docs/architecture.md`. Neither is repeated here.

## Triggers

- Should: "audit our harness code for things that are not correctly consolidated", "does the janitor need refactoring
  now that we've made lots of changes", "tidy up what we just built", "make sure this can't drift again".
- Should not: "where has the codebase become a mess", "why is the gate slow", "review this commit", "fix #143",
  "split this file up".

## Runtime contract

`SKILL.md` is all an agent reads.

## Evidence

From this repository, 16 to 20 December 2026.

**What always paid off.** Each row fixed something people could see.

| Change | What had drifted |
| --- | --- |
| `6b1f7204c`, `7b48aa036` | How a thread or device is, worked out in five places |
| `d33005c57` | "Nothing for you", decided by `mehd` and the page. A catch-all forgot timers |
| `6bd3720dc` | Margins, copied three times |
| `31045eecc` | Two lists of known services |
| `41aa48114` | The page's types, copied by hand |
| `a605a4814` | Five of eight capabilities that nothing read |

**What didn't.**

| Change | What happened |
| --- | --- |
| `5c7e1430f` | Pinned threads kept their worktree once archived, since a doc said so. An agent had written that doc. David: "why would you change that?" |
| `b91073396` | A check for who may be given a profile was used for who's using one. It would have dropped limits without an error. A review caught it |
| Twelve files split off `gateway.rs` on 18 December | Ten had moved or gone two days later, once it was clear who owns what |

**What consolidating broke.** Ten of eleven reviews of such changes found something it had caused. "Don't lose
anything" is the list of what they found:

| Lost | For example |
| --- | --- |
| What happens on failure | Archive said it worked with nothing saved. One error was reported every 5 seconds |
| Timing | A quick list waited for a slow one. A setting showed only after the gateway answered |
| A first step | A move no longer looked for a new release |
| One write | A message and its draft became two, and a crash between them left the words in both |
| Older versions | An older gateway never heard that a move was called off |
| A test | The only one for a pairing code whose maker is in doubt had an old name |
| The rule meant to guard it | It missed six ways to write the same mistake |

**The first 18 passes with this skill, 20 to 22 December.** No later fix clearly repaired one, but that's only two
days, and few were tried in the running app. Of the 17 that were reviewed, 13 had lost something, and it was nearly
always the review that found it. In about five, some of it was new work done in the same pass.

| Seen | So the skill says |
| --- | --- |
| In 7 of the 13, a case got another answer. Splitting off a sandboxed thread was refused since the project's saved remote was empty, though the checkout was on GitHub | "Which cases" |
| In 5, something was interrupted. The count of failed tries was only in memory, so an archived worktree could stay forever | "When it's interrupted" |
| Tests passed since they didn't tell the copies apart. The one for that worktree gave the answer itself | "Test today's behavior first" |
| Several full checks had to run again after the review | The full check comes after it |
| The second look at deleting and archiving still found four blockers | One more look at a new design |
| `95ac95ae9` added a download for projects nobody had cloned. `3c85bea5c` took it out 25 minutes later | Nothing it couldn't do before |
| Three of four new rule files refused code that was right, and one missed four ways to write the mistake | Try a rule on both |
| People answered the end of a report with "Do what GitHub does" and "give me recommendations" | "Report" |

Gemini Neon and Astra reviewed these changes. They turned down three: a rule only for what came back a second time,
asking before deleting what a screen once showed, and an issue for each open question.

**From outside.**

- [Juergens and others, 2009](https://arxiv.org/abs/1701.05472): about half of the copies had changed differently. Of
  those that did so by accident, half were bugs. So the ones that differ matter most.
- [Kapser and Godfrey, 2008](https://doi.org/10.1007/s10664-008-9076-6): up to 71% of the copies in two projects may
  have done more good than harm. So looking alike isn't enough.
- [Metz, 2016](https://sandimetz.com/blog/2016/1/20/the-wrong-abstraction): parameters and conditions for each caller
  mean that the shared code is wrong.
- [Agentic Refactoring, 2025](https://arxiv.org/abs/2511.04824): agents mostly make small, consistent edits, and the
  number of design problems stays the same. So it starts from questions, not from style.
- [Refactoring and bugs, 2025](https://arxiv.org/abs/2505.08005): simple steps such as extracting a method cause bugs
  too. So small ones are compared with the code before as well.

**Tried on 20 December.** An agent with only the skill and the code from before `5c7e1430f` found the worktree rule in
four places, and asked about pinned threads instead of deciding. It missed a field nobody read and a limit with another
name than on the screen, which is why each field is gone through once. A second one audited the panel on that day's
`main`. Both found "When the answers differ" contradictory, so it's now a list in order.

## Maintenance

- A row under "Always do" caused harm although its condition held: tighten the condition, or move the row.
- A review finds a loss that isn't in the list: add it if it's a new kind.
- A question comes back about what a consolidation changed: that's for "When the answers differ".
- Take out what no longer decides anything.
