# The site and its docs

- It explains to people how meh works today and what happens to their work, not implementation details, speculative plans or feature pitches.
- **Load the `docs` skill** (`.agents/skills/docs/SKILL.md`) for any new page, rewrite, or change beyond fixing a single false sentence.
- **Give a page at most one drawing** when it shows what words can't: where parts live and talk (`Sky`), or a path that branches (`Route`, `Seq`). Never boxes and arrows. **Whatever a reader must know to stay safe is always in normal prose**, never only in a diagram label.
- **No headerless prose tables.** Use `###` headings and short sentences instead; keep tables for real reference lookups.
- Test with `npm test` and `npm run build`. Pushing `main` publishes it: check that it deployed.
