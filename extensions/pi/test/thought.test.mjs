import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ThoughtLine } from '../thought.mjs';

test('prefers completed markdown headings over earlier sentences and skips fences', () => {
  const thought = new ThoughtLine();
  assert.equal(thought.push('Checking the '), null);
  assert.equal(thought.push('reducer. Still looking'), 'Checking the reducer.');
  assert.equal(thought.push(' at more details.\n```md\n**Not a heading**\n```\n'), null);
  assert.equal(thought.push('**Inspecting `session.mjs`**\nNext paragraph'), 'Inspecting session.mjs');
  assert.equal(thought.push('\n**Updating [the tests](file:///a.mjs)**\n'), 'Updating the tests');
  thought.clear();
  assert.equal(thought.push('**Inspecting `session.mjs`**\n'), 'Inspecting session.mjs');
  thought.clear();
  const long = 'inspecting the live status replay path across the worker and gateway without any sentence punctuation in the first hundred thirty characters';
  assert.equal(thought.push(long), long);
});
