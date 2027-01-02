import assert from "node:assert/strict";
import { test } from "node:test";
import { wayOf } from "../src/bidi.ts";
import { parse } from "../src/markdown.ts";

const way = (source: string) => wayOf(parse(source)[0]!);

test("words go the way their first letter does, whatever code or address comes before it", () => {
  assert.equal(way("Run `x` نعم"), "ltr");
  assert.equal(way("شغّل `cargo test` now"), "rtl");
  assert.equal(way("`npm ci` ثم https://x.test"), "rtl");
  assert.equal(way("https://x.test/a نعم"), "rtl");
  assert.equal(way("meh://thread/01MB6WHK4PNRQ6F5EH04ENAH6M نعم"), "rtl");
  assert.equal(way("[Docs](https://x.test) نعم"), "ltr");
  assert.equal(way("12. **שלום** x"), "rtl");
  assert.equal(way("日本語"), "ltr");
  assert.equal(way("12 + `x`"), null, "nothing says which, so it goes as what's around it does");
});

test("a list, a quote or a table goes one way, and code always from left to right", () => {
  assert.equal(way("- `x`\n- نعم\n- yes"), "rtl");
  assert.equal(way("> ```\n> x\n> ```\n> نعم"), "rtl");
  assert.equal(way("| 1 | الاسم |\n|---|---|\n| a | b |"), "rtl");
  assert.equal(way("```\nنعم\n```"), "ltr");
});
