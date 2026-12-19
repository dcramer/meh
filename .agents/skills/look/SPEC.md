# look

## Intent

Have an agent see a screen, in the states people meet it in, before saying it's done.

## Scope

- In: opening, using and photographing the Linux desktop app with pretend agents, which
  states to look at, and where the conversation page's own pictures come from.
- Out: the Windows and Mac apps, real agents (`crates/mehd/tests/all/harness/real.rs`), the
  conversation page's tests (`web/conversation/test/browser`), and design rules
  (`docs/motion.md`).

## Triggers

- Should: "does this look right", "screenshot the settings page", "QA onboarding", "the
  menu overlaps the composer", finishing a change in `crates/meh-app/src`.
- Should not: "run the app for me" (`./dev run`), "why does this test fail", a change to
  mehd that nobody sees, meh.tools.

## Runtime contract

`SKILL.md` is all an agent reads, and `pretend.md` when it needs a prompt from there. The program is `scripts/look/look.mjs`, run by
`./dev look`; its own usage text is the reference for options and steps, so `SKILL.md`
doesn't repeat it.

## Evidence

The session that built v1. Nearly half of its tool time went on opening the app, clicking
at guessed positions and rebuilding first runs by hand. Its owner still found, within
minutes: no WSL systems in setup, a connect screen that only asked for a host and a code,
ticks missing on Windows, setup that wanted both agents, and pages stuck to the top of a
tall window. Each is a row in the table.

The session that built v2 spent a quarter of its tool time here. 16 of its 68 runs stopped at a
name that wasn't there, 6 of them because it was further down the page.

## Maintenance

- Someone finds a fault in a screen that was called done: add the state it shows in as a
  row, or widen one. Take out rows that stop finding things.
- An option or step changes: change the usage text in `look.mjs`, and `SKILL.md` where it
  uses it.
