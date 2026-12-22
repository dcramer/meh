---
name: upkeep
description: Finds what makes the meh codebase hard to maintain, and picks fixes that remove the cause without wasting compute. Use when asked to explore ways to manage the codebase better, make it more maintainable, look for prior art or new practices for working with agents, speed up builds or checks, stop flaky tests, find duplication or clutter across the codebase, or tighten AGENTS.md. Not for tidying one area after a run of changes (consolidate), fixing one known bug, going through GitHub issues (garden-github), reviewing a diff or designing a feature.
---

# Upkeep

Make the code easier to change for the agents who do most of the work. Compute and attention are
the budget: a good fix makes something unnecessary.

## Explore

1. **Count what hurts here before reading what others do.** Use the git history, issues,
   `./dev trace`, logs in `target/failed` and earlier threads. Count causes and sessions, not
   mentions.
2. **See what's decided or under way.** Read the open threads, the issues and the docs. A good idea
   that's already on `main`, or was turned down, isn't a finding.
3. **Choose a few paths,** each with a question and the number that makes it worth asking. If they're
   independent and exploring is what was asked for, give each a thread that only reports. Its brief
   says what's known and how sure that is, what belongs to another path, and what it may run. Only
   one of them builds.
4. **Take prior art as a lead.** Note its date and what it measured. Much of it is for large teams
   with pull requests and CI, so say what still holds here.
5. **Check what your top picks rest on yourself,** on today's `main`. Look for the ways a number
   lies: the cache answered, not the compiler; the computer was busy; a check covers half of what it's
   said to.

## Choose the fix

| What hurts | Fits | Doesn't |
| --- | --- | --- |
| A test is flaky | A shared helper that waits for a signal, and a check that refuses the old way. First find out if the product is what's wrong | Repeats, retries, longer limits |
| The same kind of bug comes back | One owner for the decision. Then a small test that makes up cases, with seeds that can be run again | A patch in each place, a fallback |
| The same thing is written twice | One place that both use. First see if they differ on purpose | A tool that only counts copies |
| Something was bolted on over time | A clean design, landed in slices | Another layer around it |
| Builds or checks repeat work | Stop the cause, with the same result, byte for byte if you can | Making something untrue to save time, such as a version that updates depend on |
| Tests are slow or repeat each other | Moving the clock instead of waiting. Deleting one, once another fails for the same broken code | Running them less often |
| A cache or folder grows | Using less | A higher limit |
| Agents break a rule | A check whose message says what to do, and then the line can go | A firmer line in `AGENTS.md` |

- **Every check has a price.** Say what it costs at commit and give it a limit: a second is easy to
  accept, more than three needs a strong reason. What takes longer or needs the network is run by hand,
  at a moment you name. Nothing on a timer, nothing nightly, no checks on GitHub.
- **Say what it replaces, and when to delete it.** Such as: if it found nothing by the end of that work.
- **Leave process alone unless asked:** who reviews what, merge queues, regular cleanups.
- **`AGENTS.md` and the docs end up shorter.** A line stays if it changes what its reader does, no check says it and no
  file it points to does.
- **Outside the repo, ask first:** shell files, global settings, cache limits. After a yes, make it apply
  to agents only, and show that nothing else changed. Don't report anything to other projects.

## Report

Lead with the main finding. Then at most six picks, best first, and one line each for what can wait,
what to skip and what's already right. For each pick say, in words that need no background:

- what goes wrong today, and how often
- what would change
- what it costs to run

If one needs a paragraph to explain, it's probably not worth doing. Ask about each separately: a yes to
one isn't a yes to the rest. A no stands, also in other words. Only if its reason no longer holds, say so
once, with what changed.

## Build what was chosen

- A small one you do yourself. A larger one gets a thread, and a review as `review-change` says.
- Wait for threads that are changing the same files.
- Show that it works: undo a fix it should catch and see it fail, or measure before and after with the
  load beside it. If it doesn't earn its cost, say so and leave it out.
