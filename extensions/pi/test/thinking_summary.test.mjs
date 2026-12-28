import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { ThoughtLine } from '../thinking_summary.mjs';

const cases = JSON.parse(readFileSync(new URL('../../../crates/meh-harness/src/thinking_summary_cases.json', import.meta.url), 'utf8'));

for (const { name, steps } of cases) {
  test(`matches Rust ThoughtLine: ${name}`, () => {
    const thought = new ThoughtLine();
    for (const [at, step] of steps.entries()) {
      if (step.clear) {
        thought.clear();
        continue;
      }
      assert.equal(thought.push(step.push), step.summary, `${name} step ${at}`);
    }
  });
}
