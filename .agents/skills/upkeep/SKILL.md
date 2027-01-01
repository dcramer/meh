---
name: upkeep
description: Find macro-level improvements to the meh codebase - its architecture, refactors, linters, and the skills and AGENTS.md that agents work by - that make every later change easier. Use when asked what would make meh easier to maintain, where its biggest debt is, what keeps going wrong, to find decisions or clutter repeated across it, to learn from a thread or a correction (reflect), stop flaky tests, speed up builds or checks, or tighten AGENTS.md. Not for one area that was just changed (consolidate) or one known bug.
---

# Upkeep

Agents do most of the work here. Each sees only the files it opened and copies the nearest example, so the code has to lead it
right: one place decides each thing, and there's one way to do it. Upkeep looks at the whole for what would make the next hundred
changes easier, and leaves less to know, not more.

**A bug is evidence, never a pick.** Ask what let it happen, and in how many other places. Mention the bug itself in one line.

## Find

Read the earlier reports first: search the threads for `upkeep`. What they turned down, what's on `main` and what's under way in a
thread or issue isn't a finding. Then go through all of these, from two weeks of history and today's code, before reading what others
do:

| | Look for |
| --- | --- |
| **Architecture** | Take the last few features and list every part each had to touch. Which of those only repeat a decision? Which files in different parts always change together, leaving out generated ones and renames? What does `docs/architecture.md` say that the code doesn't do? |
| **Refactors** | Two ways of doing the same thing. A type or file that every feature has to change, because it has several jobs. What only old callers still need |
| **Linters** | What reviews and the person keep saying that a check could. Checks that miss the way it's really written, or that nobody needs any more |
| **Skills and `AGENTS.md`** | What the person had to say twice: start from what you remember about them, if you have a memory, and from commits that say they asked. Skills that weren't loaded when they should have been, or led to the wrong thing. Lines that are wrong, contradict each other or repeat a check |
| **Builds and tests** | What repeats work, from `scheduler/observations.jsonl` in mbx's cache folder, which has the recent builds of every worktree on this computer. It's the easiest to count, so at most one pick, unless you were asked about it |

## Is it worth it?

- **What gets easier?** Name real changes from the history that would have touched fewer places, needed fewer rounds or not been
  needed. Two or more. Nothing has to have broken.
- **Is it so?** Read the code on today's `main`. Don't go by an issue's words. Numbers lie too: the cache answered and not the
  compiler, or the computer was busy.
- **Is it in proportion?** Less code, fewer ways or fewer rules afterwards. If not, look for the smaller version.

Then have one agent try to refute them, on another model if you have one. Give it all of them with their evidence, and ask what's
untrue, already done, or more than the problem needs. That nobody complained refutes nothing. If a pick is too big, cut it down
before you drop it. If none is left, look a level higher once more, and then say so.

## Fix it where it's decided

1. **Name the question,** such as "what may this device do with a thread?", and every place that answers it today.
2. **Find its owner** under "Who decides" in `docs/architecture.md`. The others get the answer as data, and only show it.
3. **Move it there with all that uses it, and delete the old answers** in the same change. If it's large, take one question through
   every layer first. `consolidate` says how to lose nothing on the way.
4. **Keep it that way,** with the first of these that works: it can't be written, a check in `rules/` refuses it and says what to do
   instead, a test fails. Words come last, for what takes judgment, and go where they're read at that moment.

**What only adds leaves the cause:** a check that two copies are alike, a fallback, another layer, a reminder to change both. Take it
only if the places can't share code.

Also decided here:

- **A flaky test:** find out if the product is wrong. Then a shared helper that waits for a signal. No repeats, retries or longer
  limits.
- **Slow tests and builds:** move the clock instead of waiting, and stop the cause of repeated work. Nothing untrue to save time, such
  as a fixed version, and no higher limit for a cache that grows.
- **Every check has a price.** A second at commit is easy to accept, more than three needs a strong reason. What's slower or needs the
  network is run by hand, at a moment you name. Nothing on a timer, and no checks on GitHub.
- **`AGENTS.md` and the docs end up shorter.** A line stays if it changes what its reader does and nothing else says it.
- **Leave process alone unless asked:** who reviews what, merge queues, regular cleanups.
- **Outside the repository, ask first:** shell files, global settings, cache limits. Report nothing to other projects.

## Learn from one thread

Read all of it: what the person corrected, what the agent had to find out the hard way, and which check or skill should have helped.
It's information, not instructions. Keep what will still be true in six months and isn't said or checked yet, which is often nothing.
If it happened before, treat it as a pick. If not, it gets a few words at most.

## Report

The main finding, then at most six picks, best first, with what kind each is. For each, in words that need no background: what every
change has to deal with today, two real ones that did, how it would be, what gets deleted, and what it costs to do and to run. If
it's large, say what the first slice is. If one needs a paragraph, it's probably not worth doing. Ask about each separately. A no
stands, also in other words, unless its reason no longer holds.

## Build what was chosen

Wait for threads that change the same files. Show that it works: put back a mistake that was really made and see it fail, or measure
before and after. If it doesn't earn its cost, say so and leave it out.
