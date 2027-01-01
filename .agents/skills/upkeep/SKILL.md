---
name: upkeep
description: Find why the same mistakes and the same work keep coming back in meh, and fix that in the layer that decides it. Use when asked what keeps going wrong, to learn from a thread or a correction (reflect, "don't let that happen again"), to make the codebase easier to maintain, find decisions or clutter repeated across it, stop flaky tests, speed up builds or checks, or tighten AGENTS.md. Not for one area that was just changed (consolidate) or one known bug.
---

# Upkeep

Agents do most of the work here. Each sees only the files it opened and copies the nearest example, so the code has to lead it
right: one place decides each thing, and there's one way to do it. Upkeep should leave less to know, not more. Finding little is a
good result.

## Find

Read the earlier reports first: search the threads for `upkeep`. What they turned down, what's on `main` and what's under way in a
thread or issue isn't a finding. Then count what hurts here before reading what others do, in this order:

1. **What changes together.** From two weeks of commits, list the files in different parts of the repository that nearly always
   change together. Leave out generated ones and renames. Read a few of those commits: which decision is written in each place?
2. **What was fixed twice.** Search the messages of fixes and reverts by cause. Grouped by file, they only show what's busy.
3. **What the person had to say twice.** Start from what you remember about them, if you have a memory, and from commits that say
   they asked. Then read their own messages in those threads. Searching threads for words such as "again" finds what agents wrote.
4. **What reviews keep finding,** and which issues have the same cause. Those from other people show what was noticed.
5. **What builds and checks cost,** from `scheduler/observations.jsonl` in mbx's cache folder, which has the recent builds of every
   worktree on this computer. It comes last because it's the easiest to count. Unless you were asked about it, at most two picks are
   about time.

Something counts once it happened twice, in separate changes.

## Is it worth it?

Drop a pick that doesn't pass all of these:

- **Did it matter?** Either people saw it: say what, and for how long, from when it reached `main` until its fix. What the next agent
  fixed within the hour, or what takes two rare failures at once, usually didn't. Or it costs work: say how many changes had to
  be made in each place, without any bug.
- **Is it so?** Read the code or the test that shows it, on today's `main`. Don't go by an issue's words. Numbers lie too: the cache
  answered and not the compiler, or the computer was busy.
- **Was the rule there already?** Then words aren't what's missing.

Then have one agent try to refute the rest, on another model if you have one. Give it all of them with their evidence, and ask
what's untrue, already done, more than the problem needs, or fine to leave alone.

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

The main finding, then at most six picks, best first. For each, in words that need no background: what goes wrong, two times it
happened and why it mattered, where it's decided now and where it would be, what gets deleted, and what it costs to run. If one
needs a paragraph, it's probably not worth doing. Ask about each separately. A no stands, also in other words, unless its reason
no longer holds.

## Build what was chosen

Wait for threads that change the same files. Show that it works: put back a mistake that was really made and see it fail, or measure
before and after. If it doesn't earn its cost, say so and leave it out.
