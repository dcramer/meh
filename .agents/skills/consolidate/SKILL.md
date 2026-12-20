---
name: consolidate
description: Goes back over an area after a run of changes, so that each thing is decided, listed and named once, using only refactors that are nearly always right. Use when asked to consolidate, tidy, clean up or refactor what was just built, to audit a feature for things that aren't correctly consolidated, well isolated or in the right place, or to keep a cleanup from coming undone. Not for the codebase as a whole, builds or flaky tests (upkeep), finding bugs in a diff, or designing a feature.
---

# Consolidate

After a run of similar changes, the same decision is made in several places, each in its own words. They drift
apart, and people see that as a bug: one screen says a device is offline, another says it's updating. Find those,
keep one, and make the old way hard to write again.

The goal is fewer places that can disagree, not fewer lines. Finding nothing is a good result.

## Find

1. **Stay in one area:** what the person named, or what the last changes touched. Fetch, read it as it is on `main`,
   and see which open threads are changing it.
2. **Write down the questions its code answers,** such as "may this worktree go?" or "which services do we know?"
3. **Find every place that answers each one.** Copies are rarely worded alike, so search for the facts they read and
   what they lead to, not for names. Look in the gateway, the worker, both apps, the page, the Swift code, the `meh`
   command, the agents' tools, and what runs after a restart.
4. **Put the answers side by side:** what each reads, when it runs, and what it does if something fails.
5. **Go through each field, setting and request once.** Who reads it? Is it called the same on the screen?

If you were only asked to look, sort what you found with the next three sections, then report.

## Always do

Each is right whenever its condition holds, so do it without asking. If you can't show the condition, leave it. If
people would notice, see "When the answers differ" first.

| Do | When you can show that |
| --- | --- |
| **Decide it once,** where all the facts are known. Everyone else asks | Changing one copy and not the other would be a bug |
| **Delete what nothing uses:** code, fields, settings, requests, ways for old versions | Nothing reads it: no stored data, no version still supported, no other language, no name in a string. A plan to use it later isn't a use, unless someone is building it now |
| **Delete the old way** in the same change | The new one does all it did |
| **Keep one list.** For another language, write its file from that list, as `./dev types` does | A new entry has to be in all of them |
| **Name every case** in place of a catch-all, so a new one doesn't compile until someone decides | It's our own type, and its cases already get different answers |
| **Make steps that belong together one call,** and one save | Doing only some of them leaves something wrong |
| **Drop a copy of what can be worked out** from what's beside it | Everyone who reads it has the source too |
| **Make it private,** so nothing reaches in and the compiler finds what's unused | Nothing outside needs it |
| **Give one thing one name,** and two things two | The code and the screen differ, or a rule for one caught the other. What's stored or sent keeps its name |

## Only with a reason from this code

| Tempting | Only if |
| --- | --- |
| Merging code that looks alike | It answers the same question. "May it be given this profile?" and "is it using it?" read the same facts, and merging them lost data |
| One function with a flag for each caller | Never. The flags say it's several questions: share the part that's the same, and give the rest back |
| Splitting a long file or function | Its parts have different owners, and you know where each goes. Length alone isn't a reason |
| A trait, a generic or a layer | Two things use it today |
| A helper for a few lines | It holds a decision, not typing |
| Merging tests that repeat each other | Another test fails for the same broken code |
| Making it faster, running things at once, a new package, another style | Not here. That's a change of its own |

## When the answers differ

Take the first that fits:

1. **The person decided it.** Look with `thread_search` and in the issues. What an agent wrote in the docs, a test or a
   commit isn't a decision, and if you can't tell who did, it's a lead.
2. **Two places describe the same thing differently at the same moment,** such as offline and updating. That's a bug.
   Keep the answer that takes more facts into account.
3. **They do different things,** such as keep or delete, allow or refuse, and people would notice. It may be on purpose.
   Bring it into the one rule as it works today, ask, and carry on with the rest.
4. **Nobody would notice.** Take the simpler one, and say so in the commit.

A bug that consolidating doesn't fix gets a commit of its own, or an issue.

## Don't lose anything

Most consolidations here broke something, and nearly always one of these. Compare with the code before, for every
caller:

- **When it fails:** is the error still passed on, or does it now say it worked? Is it still tried again, and no more
  often? Is the old copy kept until the new one is saved?
- **When it happens:** does anything now wait for something slower? Does a click still show at once? Does an early
  return skip what came after?
- **What came first:** did one of the copies look something up, check a right or clean up before it began?
- **What was one write:** is it still one?
- **Other versions:** can it still read what's stored, and talk to an app or a `mehd` from before?
- **Each test you delete:** which test now fails if someone breaks that rule? A test with an old name can be the only
  one for a rule that's still there.

## Keep it that way

Use the first that works, and only for what could easily be written again:

1. **It can't be written:** a private field, a type, a case the compiler asks for, a file written from the one list.
2. **A rule in `rules/`,** when the compiler can't see it. Its message says where to go instead. Test it with each way
   someone might write it: with and without `use`, in a macro, through a variable.
3. **One test that asks every place about the same case,** when they can't share code.

Put the old code back and see it refused. No exceptions for old uses, no limits on size or number of copies, and no
line in the docs in place of a check.

## Land it

- Test today's behavior first where no test has it, then change the code.
- One question for each commit. It says what was decided where, and what behaves differently.
- More than a small change gets one review by a thread that hasn't seen your reasoning. Ask it what the change lost
  compared with its parent, not if the code is good.

## Report

Short, in this order: what's decided once now, what people will notice, what needs their decision, and what you left
alone and why. If you were only asked to look, say what you'd do, with the places that disagree. What's wrong on
someone's screen today comes first, then what could drift, then what's only untidy. Say if one has to come before
another.
