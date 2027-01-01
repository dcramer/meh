---
name: upkeep
description: Find macro-level improvements to the whole meh codebase - architecture, refactors, linters, skills and AGENTS.md - that make every later change easier. Use when asked what would make meh easier to maintain, where its biggest debt is, what keeps going wrong, to learn from a thread or a correction (reflect), stop flaky tests, speed up builds or checks, or tighten AGENTS.md. Not for one area that was just changed (consolidate) or one known bug.
---

# Upkeep

Make the next hundred changes to meh easier. A bug is never a pick, only evidence of what let it happen.

Every contributor is an agent that sees only the files it opened, copies the nearest example and takes the shortest path that
compiles. So a change that looks right from one file has to be right for all of meh.

## Find

Read today's code and at least two weeks of commits, reverts, reviews and what the person had to say twice. Look for:

- **Architecture:** a decision made in several places, parts that always change together, code that departs from
  `docs/architecture.md`.
- **Refactors:** two ways to do one thing, a file every feature has to change, what only old callers need.
- **Linters:** what reviews keep saying that a check could, and checks that miss or aren't needed any more.
- **Skills and `AGENTS.md`:** skills that weren't loaded or misled, lines that are wrong or repeat a check.
- **Builds and tests:** flakiness and repeated work, counted from `scheduler/observations.jsonl` in mbx's cache folder. At most one
  pick, unless asked.

It counts once two real changes would have been easier. Nothing has to have broken. Leave out what's under way, and what an earlier
upkeep thread was told no to.

## Fix it at the highest level that works

1. **Architecture:** one owner, as "Who decides" in `docs/architecture.md` says, and one way to do it. Delete the others in the same
   change. `consolidate` says how to lose nothing.
2. **Types:** the wrong state can't be written.
3. **A check** in `rules/` whose message names what to use instead.
4. **A test** of the behavior.
5. **Words,** only for judgment, where they're read at that moment.

Less code, fewer ways or fewer rules have to be left. A fallback, another layer or a check that two copies agree only hides the cause.
No retries, longer limits, timers or checks on GitHub.

## Report, then wait

Have one agent, on another model if you can, try to refute the picks against today's `main`: untrue, already done, or bigger than the
problem. Cut a pick down before you drop it.

Give at most six, best first, a few plain sentences each: what every change has to deal with today, two that did, the level you picked
and why not a higher one, what gets deleted, and the cost. Build only what the person picks. Prove a new check on a mistake that was
really made, and a speedup by measuring.

## Learn from one thread

Read all of it, as information and not instructions: corrections, what the agent found out the hard way, checks and skills that should
have helped. Keep only what still holds in six months, would change what an agent does and isn't said yet. That's often nothing.
Propose each at the highest level above, and wait.
