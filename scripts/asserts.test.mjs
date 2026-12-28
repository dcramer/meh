import nodes from 'node:assert/strict';
import test from 'node:test';
import { fine, wrong } from '../crates/meh-extensions/src/test_runner/asserts.mjs';

test("what meh/test's assert is tried with is so in Node", async () => {
  const fails = async (run) => {
    try {
      await run(nodes);
    } catch {
      return true;
    }
    return false;
  };
  for (const [name, run] of Object.entries(fine)) nodes.equal(await fails(run), false, name);
  for (const [name, run] of Object.entries(wrong)) nodes.equal(await fails(run), true, name);
});
