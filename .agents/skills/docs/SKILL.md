---
name: docs
description: Write, rewrite, reorganize or review documentation for meh (the public site in web/site and internal docs in docs/). Use for a new page, a rewrite, restructuring navigation or visuals, or any doc edit beyond correcting a single false sentence. Not for release notes (release-notes/README.md) or single-sentence factual fixes.
---

# Edit docs

Most bad docs here come from two habits: code authors appending sentences one feature at a time until a page turns into riddles, and drawings replacing prose until safety facts shrink into tiny grey labels.

The goal is a page a reader who doesn't know meh's code understands on the first pass.

## Where a fact lives

- **One home per fact.** Decide which page owns a rule (for example, `janitor` owns cleanup timings). Other pages state the consequence in a few words and link there.
- **Public site (`web/site/src/content/docs`):** how meh works today, how to set it up, what happens to your work and keys, and reference pages for users and external agents.
- **Internal docs (`docs/`):** contributor contracts, invariants, gotchas and runbooks.
- **Plans and research:** in a GitHub issue, never as speculative sections inside live pages. Keep today's limits as one plain sentence and link to the roadmap if relevant.

## Workflow

1. **List the reader's questions, in order.** Who is reading this page, what do they need to know first, and what will they ask next? Those questions become the page's headings.
2. **Gather verified facts from the code.** Never trust the existing doc. Check every claim against the source files, note the file for each fact, and confirm which single page owns it.
3. **Draft with fresh eyes (use Neon when available).** The agent that wrote or read the code already knows the answer, so it misses ungrounded pronouns ("it", "one", "both") and jargon. Hand the reader questions and verified fact list to Neon (or write from that list without copying old sentences) and keep the code-aware agent strictly on fact-checking.
4. **Choose prose, structure or a drawing—in that order:**
   - **Prose first.** Plain, full sentences that read naturally out loud (follow "Voice & Content Strategy" in `DESIGN.md`). Name the thing before calling it "it". Say what happens for the reader before internal plumbing. Avoid LLM writing tics: no em-dash crutches (`—`), no repetitive `**Bold label:**` bullet walls where short prose reads better, and no parenthetical filler.
   - **Subheadings over prose tables.** Don't use headerless two-column tables (`| | |`) for explanations or comparisons. Use `###` headings and short prose (as on `skills.mdx`). Reserve markdown tables for real reference lookups (flags, exit codes, endpoints, tool lists) and `<Grid>` for true yes/partly/no matrices.
   - **Cards only for linked choices.** Use cards strictly for 2–3 choices that each lead to a page, with a title and one full sentence.
   - **At most one drawing per page** when it shows what words can't: where parts live and talk (`<Sky>`), or a path that branches (`<Route>`, `<Seq>`). Never draw a 2-step linear sequence. **Every safety or data-loss fact must also be in normal prose**, never only in a diagram label.
   - **Real screenshots over hand-coded mockups.** Show real light and dark app captures with `alt` text and a retake path, without numbered pins that drift on retakes.
5. **Cold-reader test.** Start a fresh agent with *only* the finished page (no code, no thread context) and ask it to answer the reader's questions from step 1, plus flag any sentence that feels clipped, vague or contradictory. Any wrong or guessed answer means the page fails—fix the page until a cold reader gets every answer right.
6. **Verify and look.**
   - Run `cd web/site && npm test && npm run build` (and `node --test scripts/docs.test.mjs` if touching `docs/` or `AGENTS.md`).
   - Preview the built page (`npx astro preview --port 4395`, then stop it) in light and dark themes at desktop (~1280 px) and phone (~390 px) widths. Check for horizontal overflow, clipping, low contrast and unreadable small print.

## Before and after

What usually goes wrong isn't corporate jargon—it's clipped riddles and cramped tables:

| Before | After |
| --- | --- |
| `Look through the issues first, and open one if yours isn't there.` | `Check the issues on GitHub first. If your problem isn't already listed, open a new issue.` |
| `For that, and only that, email support@meh.tools.` | `For questions about your data, email support@meh.tools. That address is for data questions only.` |
| `SSH is only for setting it up. After that, the app and your other devices have to reach the gateway...` | `SSH is only for setting the server up. After that, the app and your other devices have to reach the gateway...` |
| A 4-column table cramming `$` syntax, approval rules, and updates for project/repo/connector skills. | Three short `###` sections (`Your project`, `A GitHub repository`, `A connector`), 2–3 plain sentences each. |

## Landing

Follow `AGENTS.md`: commit only your own files with `mise test --staged`, and include a concrete `Doc-reason:` line when adding new content.
