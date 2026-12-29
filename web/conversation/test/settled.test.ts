import assert from "node:assert/strict";
import { test } from "node:test";
import { parse } from "../src/markdown.ts";
import { offsetOf, settledIn } from "../src/stable-blocks.ts";

function arriving(text: string, ends: number[]): string[][] {
  let at = 0;
  let shown: string[] = [];
  return ends.map((end) => {
    const rest = text.slice(at, end);
    const all = parse(rest);
    const count = settledIn(all, rest);
    shown = [...shown, ...all.slice(0, count).map(({ raw }) => raw)];
    if (all[count]) at += offsetOf(rest, all[count].line);
    return shown;
  });
}

const TEXTS = {
  "a list with gaps": "To run it:\n\n1. Install `it`.\n\n2. Start it.\n\n10. Open it.\n\nThat's all.",
  "a number that begins a sentence": "- a\n- b\n\n20 of them are left.\n\nDone.",
  "a table without outer pipes": "a | b\n--- | ---\n1 | 2\n3 | 4\n\nAfter.",
  "words under a table": "| a |\n|---|\n| 1 |\nunder it",
  "a line that starts like a heading": "See\n#12 is it, and\n### 3 isn't",
  "such a line under a list": "- a\n#12 is it\n- b\n\n> c\n#13 too",
  "a line that starts like a rule": "Text\n***both* and** more\n\n***\n\nEnd.",
  "a line that starts like code": "Text\n```not code``` and more\n\n```js\na\n\nb\n```\nEnd.",
  "bullets of another kind": "- a\n\n**Bold** isn't one\n\n-- nor this",
};

for (const [what, text] of Object.entries(TEXTS)) {
  test(`however it arrives, nothing that shows changes: ${what}`, () => {
    const whole = parse(text).map(({ raw }) => raw.trimEnd());
    const every = Array.from({ length: text.length }, (_, i) => i + 1);
    const ways = [every, ...every.map((cut) => [cut, text.length]), ...[2, 3, 5, 7].map((size) => every.filter((end) => end % size === 0 || end === text.length))];
    for (const ends of ways) {
      for (const shown of arriving(text, ends)) assert.deepEqual(shown.map((raw) => raw.trimEnd()), whole.slice(0, shown.length), JSON.stringify(ends.slice(0, 3)));
    }
  });
}
