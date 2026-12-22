---
name: consolidate
description: Go back over one area after a run of changes, so that each thing is decided, listed and named once, without losing behavior. Use when asked to consolidate, tidy, clean up or refactor what was just built, to audit a feature for things that aren't well isolated or in the right place, or to keep a cleanup from coming undone. Not for the whole codebase, builds or flaky tests (upkeep), or finding bugs in a diff.
---

# Consolidate

After a run of similar changes, the same decision is made in several places. They drift apart, and people see that as a bug: one
screen says a device is offline, another says it's updating. Keep one, and make the old way hard to write again.

The goal is fewer places that can disagree, not fewer lines. Finding nothing is a good result.

## Find

1. **Stay in one area,** as it is on `main`. If an open thread is changing the same decision, send it what you found and leave
   that decision to it.
2. **Write down the questions the code answers,** such as "may this worktree go?" or "which services do we know?"
3. **Find every place that answers each one.** Copies are rarely worded alike, so search for the facts they read. Look in the
   gateway, the worker, the desktop app, Swift and Kotlin, the page, the `meh` command, the agents' tools, and what runs after a
   restart.
4. **Put the answers side by side:** which cases each accepts, which facts it reads and from where, when it runs, and what it
   does if something fails.
5. **Go through each field, setting and request once.** Does anything read it? Is it called the same on the screen?

If you were only asked to look, change nothing. Sort what you found with the next two sections, then report: what's wrong on
someone's screen today, then what could drift, then what's untidy.

## Change

Do these without asking, once you can show the condition:

| Do | When |
| --- | --- |
| Decide it once, where all the facts are known | Changing one copy and not the other would be a bug |
| Delete what nothing uses | No stored data, supported version, other language or name in a string needs it |
| Keep one list, and write other languages' files from it, as `./dev types` does | A new entry has to be in all of them |
| Name every case in place of a catch-all | It's our own type, and its cases already get different answers |
| Make steps that belong together one call and one save | Doing only some of them leaves something wrong |
| Give one thing one name | The code and the screen differ. What's stored or sent keeps its name |

Leave these:

- **Code that only looks alike.** "May it be given this profile?" and "is it using it?" read the same facts, and merging them lost
  data. A flag for each caller means it's several questions.
- **A long file.** Split it only if its parts have different owners. Ten of twelve such files had moved again two days later.
- **Anything it couldn't do before,** making it faster, a new package, another style. That's a change of its own.

## When the answers differ

Take the first that fits:

1. **The person decided it.** Look with `thread_search` and in the issues. What an agent wrote in a doc, a test or a commit isn't
   a decision.
2. **Two places describe the same thing differently at the same moment.** That's a bug. Keep the answer that takes more facts
   into account.
3. **They do different things,** such as keep or delete, and people would notice. Bring it into the one rule as it works today,
   ask, and carry on with the rest.
4. **Nobody would notice.** Take the simpler one, and say so in the commit.

## Don't lose anything

Most consolidations here broke something, and nearly always one of these. Test today's behavior first, with cases that tell the
copies apart. Then compare with the code before, for every caller:

- **Which cases:** does each still get the answer it got? A merged rule often reads fewer facts.
- **When it's interrupted:** what if `mehd` restarts or the link drops? Is anything now only in memory that was saved? Is what was
  one write still one?
- **When it fails:** is the error still passed on, and is it tried again no more often? Is the old copy kept until the new one is
  saved?
- **When it happens:** does anything now wait for something slower? Does an early return skip what came after?
- **What came first:** did a copy look something up, check a right or clean up before it began?
- **Other versions:** can it still read what's stored, and talk to an app or a `mehd` from before?
- **Each test you delete:** which test now fails if someone breaks that rule?

## Keep it that way

Best is that the old way can't be written: a private field, a type, a case the compiler asks for. If the compiler can't see it, add
a rule in `rules/` whose message says where to go instead. Try it on the ways it was really written and on similar code that's
right, and leave it out if it can't tell them apart. Where places can't share code, one test asks them all about the same case.

## Land it

One question for each commit, which says what was decided where and what behaves differently. For the review, as `review-change`
says, ask what each commit lost compared with its parent.

Report what's decided once now, what people will notice, what needs their decision and what you'd pick, and what you left alone
and why.
