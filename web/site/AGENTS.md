# The site and its docs

- It's some user explanation and a lot of overarching technical design, as meh works today: what happens to people's work, which part
  owns what, and why. No code-level details, speculative plans or feature pitches.
- **Load the `docs` skill** (`.agents/skills/docs/SKILL.md`) for any new page, rewrite, or change beyond fixing a single false sentence.
- **Write like `compare.mdx` and `design.mdx`:** plain paragraphs, each choice with its cost. No tables or bullet walls to explain
  something.
- **Put a page where a reader would look for it,** with a title they'd understand before reading it. Never change its URL.
- **Whatever a reader must know to stay safe is always in normal prose**, never only in a drawing.
- Test with `npm test` and `npm run build`. Pushing `main` publishes it: check that it deployed.
