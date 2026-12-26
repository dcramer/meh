---
name: docs
description: Write, rewrite, reorganize or review documentation for meh (the public site in web/site and internal docs in docs/). Use for a new page, a rewrite, restructuring navigation or visuals, or any doc edit beyond correcting a single false sentence. Not for release notes (release-notes/README.md) or single-sentence factual fixes.
---

# Edit docs

The goal is a page that somebody who doesn't know meh understands on the first pass, and that sits where they'd look for it.

**Read two pages before you write any:** `compare.mdx` ("Where meh fits") and `design.mdx` ("Principles and trade-offs"), in
`web/site/src/content/docs/docs`. The maintainer worked on both and likes them. When a rule here leaves you unsure, do what they do.

What makes them good: plain paragraphs that read well out loud, headings that say what you'll learn, each choice with its reason
and its cost, and nothing that isn't needed to understand the page.

**The docs are some user explanation and a lot of overarching technical design,** for people and agents alike. A page starts with what
the thing is and what it means for the person using it. Then it explains the design: which part owns what, how the parts work
together, where work and keys are kept, and why it's built that way. Keep that depth when you simplify the writing. Leave out click
paths the screen already shows, and details of the code that explain neither.

**Don't explain the obvious.** The reader uses coding agents and knows what Git, a branch, an API key or a login is. Nobody needs to
hear that a search finds things, that a closed laptop is off, or what a button does that says it. Spend the words on what's
particular to meh: what surprises people, what it costs, and why it works that way.

## Where a page goes

- **Group pages by what a reader is looking for,** never by which part of meh does the work. Cleaning up threads is under
  Threads, though it also deletes worktrees. The groups are in `web/site/astro.config.mjs`.
- **Ask of each page in a group: would somebody who wants this look here?** Check the whole group when you add or move a page, not
  only the new one.
- **A title is something people already know before they read the page,** or a name they see in the app. "Archiving and cleanup",
  not "Janitor", which the app never says. "Principles and trade-offs", not "Why it's like this". If one of our own names has to be
  there, say what it is: "Background service (mehd)".
- **Something people do a lot, or that several pages link to, gets a page of its own,** not the last section of another.
- **Setting up, changing, repairing and removing are different visits.** Don't pile them on one page.
- **Never change a page's URL.** Change its title and leave the file's name. If a section moves to another page, leave one
  sentence with a link where it was, with its old anchor (`<a id="remove-meh" />`), and list the anchor in `once` in
  `web/site/src/docs.test.js`.

## Where a fact lives

- **One home per fact.** Decide which page owns a rule. Other pages say what it means for them in a few words and link there.
  Before you explain something, search the docs for it: what happens when the gateway is off was once told in five ways.
- **Public site (`web/site/src/content/docs`):** how meh works today, how to set it up, what happens to your work and keys, and
  reference pages for users and external agents.
- **Internal docs (`docs/`):** contributor contracts, invariants, gotchas and runbooks.
- **Plans and research:** in a GitHub issue. Say today's limit in one plain sentence, and link to the roadmap if it's there.

## How a page is written

- **Paragraphs first.** Two to four sentences each, about one thing. If a heading holds one sentence, it doesn't need the heading.
- **No tables for explaining,** and nothing that looks like one, such as a grid of ticks. They're hard to read. If things differ,
  say how in a sentence, or give each a `###` heading and a short paragraph. A table is only for a long list that people look one
  thing up in, such as error codes or the fields of an API. `docs.test.js` names the pages that may have one.
- **No walls of bullets that start with a bold label.** Several ideas in a row are paragraphs that start with a few bold words, as
  in "Principles", or short `###` sections. Bullets are for short items of the same kind, and numbers only for steps in order.
- **Say what it costs.** Each choice has a reason and a downside, and the reader gets both, plainly. Say when meh is the wrong tool.
- **What it means for the reader first,** then how it's designed and why. Leave out numbers and names of parts that neither explain
  the design nor change what somebody would do.
- **No brackets that carry a second sentence.** Give it its own sentence, or drop it.
- **Name a thing before you call it "it",** and explain one of our words where the page first uses it.
- **An analogy has to fit all the way through.** The gateway isn't a Wi-Fi router, since it's in charge. If it stops fitting at the
  second question, say it plainly instead.
- **Explain kinds, not products.** Say "a typical meta-harness" and name a product once, as an example. No comparison tables. Check
  what you say about others against their docs that day.
- **Get names right.** Claude Code is a harness, Claude is a family, Opus is a model.
- **No filler and no selling:** no em-dash crutches, no "seamless", no sentence that repeats its heading.
- **At most one drawing on a page,** when it shows what words can't: layers, where parts live and talk (`<Sky>`), or a path that
  branches (`<Route>`, `<Seq>`). Never two steps in a row, and never wiring that the text already says. The introduction is the
  only exception. Whatever a reader must know to stay safe or keep their work is always in the text too.
- **Cards only for two or three choices** that each lead to a page. Screenshots are real, in light and dark, with `alt` text.

"Voice & Content Strategy" in `DESIGN.md` applies too.

## Workflow

1. **List the reader's questions, in the order they'd ask.** They become the headings.
2. **Check every claim against the code.** Never trust the page that's there. Note the file for each fact.
3. **Let Neon write or edit it,** when it's available (`profile_list`). Whoever knows the code no longer notices what's
   unexplained. Give it the questions, the facts and this skill. Then compare its facts with the code: it sometimes says more than is true.
4. **Give the finished page to a fresh agent** that sees nothing else. It answers the questions from step 1, and names each sentence
   that's clipped, vague or contradicts another. A wrong or guessed answer means the page isn't done.
5. **Look at it,** and at the pages before and after it in the sidebar. `cd web/site && npm test && npm run build`, then
   `npx astro preview --port 4395`, in light and dark, about 1280 and 390 pixels wide. For `docs/` or `AGENTS.md`, also run
   `node --test scripts/docs.test.mjs`.

**When the maintainer corrects a page,** fix every page with the same fault, and put the rule here if it's missing.

## Before and after

| Before | After |
| --- | --- |
| `Look through the issues first, and open one if yours isn't there.` | `Check the issues on GitHub first. If your problem isn't already listed, open a new issue.` |
| `For that, and only that, email support@meh.tools.` | `For questions about your data, email support@meh.tools. That address is for data questions only.` |
| `**Offline device:** if you start a thread from an app targeting a specific offline device, the thread waits on the gateway and starts automatically when that device returns.` | `If the device you picked is offline, the thread waits and starts once it's back.` |
| A table with a row for each choice, why, and what it costs. | A `###` section for each, with a sentence for why and one for what it costs. |

## Landing

Follow `AGENTS.md`: commit only your own files with `mise test --staged`, and add a concrete `Doc-reason:` line when you add content.
