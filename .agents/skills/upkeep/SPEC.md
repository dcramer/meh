# upkeep

## Intent

Have an agent find what really makes this codebase hard to maintain, and suggest only the kind of fix
its owner wants: one that removes the cause, stays small and doesn't spend compute on symptoms.

## Scope

- In: exploring, choosing, reporting and proving changes to builds, tests, checks, structure and
  instructions for agents.
- Out: fixing one known bug, reviewing a diff, designing features, and how a screen looks (`look`).
  Rules that hold for all work are in `AGENTS.md`, and aren't repeated here.

## Triggers

- Should: "find things that help us manage the codebase better", "what are others doing with agents
  that we've missed", "why is the gate so slow", "tests keep flaking", "tighten AGENTS.md", "where has
  this become a mess".
- Should not: "fix #143", "review this commit", "this test fails after my change", "design queued
  messages".

## Runtime contract

`SKILL.md` is all an agent reads. It needs meh's tools for threads only when it splits the work.

## Evidence

The round of 17 and 18 December 2026: six threads explored, and each suggestion got an answer.

| Suggested | Answer |
| --- | --- |
| A fixed version in everyday builds, to rebuild less | No: then nothing can be updated |
| Compiling the extension engine on all cores | Yes. 27 s became 4, with the same bytes |
| Running new tests 20 times before they land | No: build better test patterns. Those also found four bugs in `mehd` |
| Made-up histories of a thread | Yes, if it wastes no compute. It takes 0.6 s at commit |
| Reviews by risk | No: not ours to improve |
| Raising the build cache limit from 150 to 500 GiB | 250, and that's a lot |
| New lines in `AGENTS.md` | One of three, and seven others out: less is more |
| A test for one serialization rule | Wasn't understood from one line, so it was dropped |
| Reporting a bug in a tool to its makers | No |

Checking the research also paid off. One suggested test had landed that evening, a database rule said
to be enforced was only half so, and the first timing of the engine had measured the cache.

An earlier round asked where the code had become "bolted on". What was wanted was a clean design that
lasts, not patches: issue #146.

## Maintenance

- A suggestion gets an answer this skill wouldn't have predicted: change the row or rule it belongs
  to, and add it above if it's a new kind. Take out what no longer decides anything.
- A single no isn't a rule. Keep it here until it happens again, unless its reason is general.
