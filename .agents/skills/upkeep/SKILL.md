---
name: upkeep
description: Find what makes the meh codebase hard to maintain, and pick fixes that remove the cause. Use when asked to make the codebase more maintainable, look for new practices for working with agents, speed up builds or checks, stop flaky tests, find duplication or clutter across the codebase, or tighten AGENTS.md. Not for one area that was just changed (consolidate) or one known bug.
---

# Upkeep

Agents do most of the work here, and compute and attention are the budget. A good fix makes something unnecessary.

## Explore

1. **Count what hurts here before reading what others do:** git history, issues, `./dev trace`, `target/failed`, earlier
   threads. Count causes, not mentions.
2. **See what's decided or under way** in open threads, issues and docs. What's on `main` or was turned down isn't a finding.
3. **Take prior art as a lead.** Much of it is for large teams with pull requests and CI. Say what still holds here.
4. **Check what your top picks rest on yourself,** on today's `main`. Numbers lie: the cache answered and not the compiler, the
   computer was busy, or a check covers half of what it's said to.

If you split it over threads, each only reports, and only one of them builds.

## Choose the fix

| What hurts | Fits | Doesn't |
| --- | --- | --- |
| A flaky test | Find out if the product is wrong. Then a shared helper that waits for a signal, and a check that refuses the old way | Repeats, retries, longer limits |
| The same kind of bug comes back | One owner for the decision, and a small test that makes up cases from a seed | A patch in each place, a fallback |
| Something was bolted on over time | A clean design, landed in slices | Another layer around it |
| Builds or checks repeat work | Stop the cause, with the same result | Making something untrue to save time, such as a fixed version: updates depend on it |
| Slow tests | Moving the clock instead of waiting. Deleting one, once another fails for the same broken code | Running them less often |
| A cache or folder grows | Using less | A higher limit |
| Agents break a rule | A check whose message says what to do. Then the line can go | A firmer line in `AGENTS.md` |

- **Every check has a price.** A second at commit is easy to accept, more than three needs a strong reason. What's slower or
  needs the network is run by hand, at a moment you name. Nothing on a timer, and no checks on GitHub.
- **Leave process alone unless asked:** who reviews what, merge queues, regular cleanups.
- **`AGENTS.md` and the docs end up shorter.** A line stays if it changes what its reader does and nothing else says it.
- **Outside the repository, ask first:** shell files, global settings, cache limits. After a yes, make it apply to agents only, and
  show that nothing else changed. Report nothing to other projects.

## Report

The main finding, then at most six picks, best first. For each, in words that need no background: what goes wrong and how often,
what would change, and what it costs to run. If one needs a paragraph, it's probably not worth doing. Ask about each separately.
A no stands, also in other words, unless its reason no longer holds.

## Build what was chosen

Wait for threads that change the same files. Show that it works: undo a fix it should catch and see it fail, or measure before
and after. If it doesn't earn its cost, say so and leave it out.
