import assert from "node:assert/strict";
import { test } from "node:test";
import { looks } from "../dev/looks.ts";
import { inline, parse } from "../src/markdown.ts";
import { themeSignatureOf, themeVariablesOf } from "../src/mermaid/theme.ts";

test("fenced code blocks record whether the closing fence was present", () => {
  const [closed] = parse("```mermaid\ngraph TD\nA --> B\n```");
  assert.equal(closed?.is, "code");
  if (closed?.is === "code") {
    assert.equal(closed.lang, "mermaid");
    assert.equal(closed.closed, true);
  }

  const [unclosed] = parse("```mermaid\ngraph TD\nA --> B");
  assert.equal(unclosed?.is, "code");
  if (unclosed?.is === "code") {
    assert.equal(unclosed.lang, "mermaid");
    assert.equal(unclosed.closed, false);
  }

  const [titled] = parse("```mermaid title=\"Auth flow\"\ngraph LR\nA --> B\n```");
  assert.equal(titled?.is, "code");
  if (titled?.is === "code") {
    assert.equal(titled.lang, "mermaid");
    assert.equal(titled.title, "Auth flow");
    assert.equal(titled.closed, true);
  }
});

test("inline code paths auto-link .mmd and .mermaid files", () => {
  const nodes = inline("See `docs/flow.mmd` and `diagrams/arch.mermaid`.", { linkCodePaths: true });
  const links = nodes.filter((node) => node.is === "link");
  assert.equal(links.length, 2);
  assert.deepEqual(links[0]?.is === "link" ? links[0].to : null, { path: "docs/flow.mmd" });
  assert.deepEqual(links[1]?.is === "link" ? links[1].to : null, { path: "diagrams/arch.mermaid" });
});

test("every meh theme maps to valid Mermaid base themeVariables and honors surface", () => {
  const signatures = new Set<string>();
  for (const [name, look] of Object.entries(looks)) {
    const vars = themeVariablesOf(look);
    assert.equal(vars.darkMode, look.isDark, name);
    assert.equal(vars.background, "transparent", name);
    assert.equal(vars.primaryColor, look.colours.raise, name);
    assert.equal(vars.primaryTextColor, look.colours.text, name);
    assert.equal(vars.nodeTextColor, look.colours.text, name);
    assert.equal(vars.lineColor, look.colours.faint, name);
    assert.equal(vars.edgeLabelBackground, look.colours.deep, name);
    const bubbleVars = themeVariablesOf(look, "raise_3");
    assert.equal(bubbleVars.edgeLabelBackground, look.colours.raise_3, name);
    const sig = themeSignatureOf(look);
    assert.ok(sig.startsWith(look.isDark ? "d:deep:" : "l:deep:"), name);
    assert.notEqual(sig, themeSignatureOf(look, "raise_3"));
    signatures.add(sig);
  }
  assert.ok(signatures.size >= 2);
  assert.notEqual(themeSignatureOf(looks.meh_dark), themeSignatureOf(looks.meh_light));
});
