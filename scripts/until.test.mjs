import assert from 'node:assert/strict';
import { test } from 'node:test';
import { until } from './until.mjs';

test('it looks until what it waits for is there', async () => {
  let looks = 0;
  assert.equal(await until(() => (looks += 1), { is: (seen) => seen === 3 }), 3);
});

test('it gives up on what never comes, also when a look never answers, and says what it last saw', async () => {
  const isStuck = 30;
  await assert.rejects(until(() => 0, { isStuck }), /never came\. Last: 0/);
  await assert.rejects(until(() => new Promise(() => {}), { isStuck, last: () => 'nothing' }), /never came\. Last: "nothing"/);
  await assert.rejects(until(() => 0, { isStuck, last: () => JSON.parse('') }), SyntaxError);
  await assert.rejects(until(() => null, { goesOn: () => false }), /ended before it came/);
});
