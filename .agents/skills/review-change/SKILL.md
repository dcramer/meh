---
name: review-change
description: Have a change to meh reviewed before it lands, by an agent that hasn't seen the reasoning behind it. Use before landing more than a small change, before building anything about updates, releases, stored data, sign-ins, keys or the sandbox, and when asked to review, audit or get a second opinion on a change, commit or branch. Not for somebody else's pull request (garden-github).
---

# Review a change

Whoever made a change is the last to see what it broke. So someone else looks, who knows what was decided but not why you think it
works.

## How much

If more than one fits, take the lowest.

| The change | Its review |
| --- | --- |
| Comments, docs, a test, or a few lines whose test shows they're right | Your own look at the level, below |
| Anything more | One reviewer |
| What's hard to undo, or decides who gets in: updates, releases, stored data, sign-ins, keys, the sandbox | Two on different models, who don't see each other's findings. They review the design too, before you build it |

**New or changed text that people read** also goes to another model than yours, whatever else the change needs. Give it only the
strings, where each one shows, and "Voice & Content Strategy" in `DESIGN.md`. It rewrites each one it wouldn't expect in a
well-made app. Take its version unless it's wrong about the facts.

## Is it at the right level?

Answer these yourself first. A review of the wrong change finds only details.

1. **What makes it happen?** Show it with a test, a trace or the lines that do it. If you can't, you have a symptom.
2. **Does the fix remove that?** A retry, a longer limit, a fallback or a special case usually doesn't.
3. **Is it where that's decided?** `docs/architecture.md` says who decides what. An app that corrects what the gateway said is the
   wrong place, also when it works.
4. **Who else answers the same question?** Look in the gateway, the worker, the desktop app, Swift, Kotlin, the page and what runs
   after a restart. Bring them together instead of fixing each.
5. **Is there anything in it that the fix doesn't need?** Take it out.
6. **What shows that it works?** For a fix, a test that fails once you undo it. For something faster, a number from before and
   after.

## Ask for it

Commit on your branch, with only the tests around it run. If it changes how messages get from an app to an agent, in the outbox,
the gateway or the worker, also run `mise stories`: it plays new random ones, which `mise test` doesn't. Keep each that finds a bug
as a test of its own.

The reviewer starts without your conversation, on another model than yours if you have one. Give it:

- **The commit and its parent,** and how to get them.
- **What people should notice,** and what's decided and by whom, so it doesn't argue with that.
- **Where to look:** each caller, what happens when it's interrupted, fails or restarts, and other versions of the app and `mehd`.
  Name the places, not what you think is wrong or right there.
- **What to answer:** what this breaks or loses compared with its parent, if it's fixed in the right place, and if its message is
  true. Worst first, with file and line, the steps, what someone sees, and if it was run or only read. One line if there's nothing.
- **What it may do:** read, and run single tests. Change, commit and push nothing, and leave the meh that runs on this computer
  alone.

## Act on it

1. **Check each finding in the code.** Reviewers are sure of things that aren't so. Turn one down with the reason, not because it's
   rare.
2. **Fix the rest at the source:** ask the six questions above of each fix, and give it a test where it can have one. If that changed
   the design, the same reviewer looks at that part once more. Then stop.
3. **Now run `mise test`, once.** `--staged` would leave out what you committed before.
4. **Report** what it found that mattered, and what you turned down and why.

For somebody else's pull request, use `garden-github`.
