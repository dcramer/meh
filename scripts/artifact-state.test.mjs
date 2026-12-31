import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { test } from 'node:test';

const folder = resolve(import.meta.dirname, '../crates/meh-proto/src/ui/artifact');
const read = (file) => readFileSync(resolve(folder, file), 'utf8');
const { before, cases } = JSON.parse(read('state_ops_cases.json'));
const { applyLocalOps, changeToOps } = new Function(`${read('state_ops.js')}\nreturn { applyLocalOps, changeToOps };`)();

test('an artifact page applies state operations as the device does', () => {
  for (const { name, ops, after } of cases) {
    const state = structuredClone(before);
    if (after) assert.deepEqual(applyLocalOps(state, ops), after, name);
    else assert.throws(() => applyLocalOps(state, ops), Error, name);
    assert.deepEqual(state, before, `${name}: what it was given stays as it was`);
  }
  assert.throws(() => applyLocalOps(before, { op: 'delete', path: ['count'] }));
  assert.equal({}.prototype, undefined);
});

test('an artifact page refuses what is too much for the device', () => {
  const set = (value) => [{ op: 'set', path: ['x'], value }];
  const nested = (levels) => (levels === 0 ? 1 : [nested(levels - 1)]);
  assert.ok(applyLocalOps({}, set(nested(30))));
  assert.throws(() => applyLocalOps({}, set(nested(31))), /32 levels/);
  assert.ok(applyLocalOps({}, set('é'.repeat(524_284))));
  assert.throws(() => applyLocalOps({}, set('é'.repeat(524_285))), /1 MiB/);
  const many = (count) => Array.from({ length: count }, (_, at) => ({ op: 'set', path: [`${at}`], value: at }));
  assert.ok(applyLocalOps({}, many(64)));
  assert.throws(() => applyLocalOps({}, many(65)), /64 operations/);
});

test('a changed draft becomes the operations that give the same state', () => {
  const change = (draft) => {
    draft.count += 1;
    draft.list.push('b');
    delete draft.nested.gone;
    draft.nested.added = { deep: [1] };
  };
  const ops = changeToOps(before, change);
  const draft = structuredClone(before);
  change(draft);
  assert.deepEqual(applyLocalOps(before, ops), draft);
  assert.deepEqual(changeToOps(before, () => {}), []);
  assert.ok(ops.every((op) => op.path[0] !== 'nested' || op.path.length === 2));
});
