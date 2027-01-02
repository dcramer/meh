# How release notes are written

The same model proposes notes for releases and nightlies. It gets this whole file.

## Who reads them

People who use meh. It runs coding agents, such as Claude Code, Codex and Pi, on your own computers, and you follow them from a
desktop app or your phone. Readers want to know what they can do now, what to look out for, and if the bug they ran into is gone.

- **They know these words:** thread, subthread, device, project, profile, worktree, connector, extension, skill, plan, key,
  sandbox, the bell, Settings, Stable and Nightly.
- **They don't know the code,** or how a thing is built. Words such as gateway, worker, mehd, client, harness, session, registration,
  metadata, turn, and the names of protocols and standards are never in a line. Say what someone sees or can do instead. If that can't be
  said, leave the line out.

## The sections

Always these three, in this order. One without lines is left out.

**New:** what you can do or see now, and couldn't before. It starts with what you do.

- **Use any VPN.** NetBird, WireGuard and ZeroTier work like Tailscale.
- **Use models from OpenRouter** with one key, in Claude Code, Codex and Pi.
- **See every update in the bell,** and why a device can't update.
- **What you're writing is kept as you type,** with its files, also when you restart the app.

**Changed for you:** what you already use and now works differently, or needs something from you. It starts with what's different, or
with what you have to do.

- **Sign in to Claude once more on each device.** Its threads there wait until you've done that.
- **Finished threads nobody used for 30 days are archived.** Pinned and unread ones stay, and so do those with an open pull request.
- **Subthreads only ring when they need you.**

**Fixed:** what went wrong for people, and doesn't any more. It starts with the thing that went wrong, and says what it does now or no
longer does. It never tells someone to do something.

- **Send now** interrupts the agent without ending its work.
- **The app for Intel Macs starts.**
- **On Linux,** pasting from a conversation no longer freezes the app.
- **Agents pick up in the right order** after they were cut off.
- **Cmd+C** copies in the terminal again.

## What's in, and what comes first

- **In each section, what someone has to do comes first.** Then what most people notice, or what costs them most if they miss it. How
  much work it was doesn't matter. Windows, keys, menus, typing and messages come before sandboxes, dev servers, connectors and what
  agents do inside.
- **Each thing is there once.** What's new and was fixed before anybody had it is one line under New. What was added and taken back
  isn't there.
- **A whole new part of meh comes first under New,** and its line says what it's for. If it arrived since the last release, it's never
  under Changed, also if the last commits only turned it on for everyone.
- **Left out:** refactoring, tests, tools for working on meh, how releases are made, the website, and what only a developer of meh
  would notice.
- **True, and no more than that.** Don't guess, promise or praise. Use the names that things have in the app, and say where they are
  exactly. Say so if something is experimental.
- meh updates itself, one part after the other. So don't say which part needs the update.

## A line

A lead in bold, about 3 to 8 words, then the rest if it needs any. Together they read as one or two ordinary sentences: the lead begins
a sentence that the rest goes on with, or is a sentence of its own, with its full stop. Someone who only reads the leads knows what
happened.

- **The rest answers what a reader asks next:** where it is, what it's for, or what happens to what they have. That's one short
  sentence, or two if there's something to do. Most lines under New and Changed need it. A line under Fixed often doesn't. Never say
  the lead again in other words, or add what nobody would ask.
- **One line is about one thing.** Join two only if they'd be one thing to the reader.
- **Name what someone recognizes:** the button, the key, the system. "Shortcuts work as expected" helps nobody.

## How it sounds

Like telling someone at the next desk. Short, plain, everyday words, contractions, and "you". No jokes about what broke, no
exclamation marks, no emoji. Full stops and commas, never a semicolon or a dash between two thoughts: that's two sentences, or one
too many.

Read it out loud, then take out every word it can do without.

| Write | Not |
| --- | --- |
| **The bell lists every connector that needs a sign-in.** | **The bell lists connectors that need a sign-in.** Sign in or remove one that's new, signed out or expired; phone alerts use the extension's name. |
| **Give an agent a key** without it ending up in the conversation. | **Provide agents with secrets.** Agents can now request keys, which are stored outside the session. |
| **See what your agents did and used,** over any time. The icon is next to the bell. | **See agent activity over time.** |
| **Copied text** keeps its line breaks. | **Copy text with line breaks.** Clipboard handling is more reliable. |
