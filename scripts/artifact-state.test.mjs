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
  assert.throws(() => applyLocalOps(before, [{ op: 'set', path: ['__proto__', 'x'], value: 1 }]));
  assert.throws(() => applyLocalOps(before, { op: 'delete', path: ['count'] }));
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
