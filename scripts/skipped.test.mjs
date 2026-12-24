import assert from 'node:assert/strict';
import { test } from 'node:test';
import { whatWasSkipped } from './skipped.mjs';

test('what was skipped is counted for each thing that is missing', () => {
  assert.deepEqual(whatWasSkipped(''), []);
  assert.deepEqual(whatWasSkipped('a Chrome\ttools::one\nsandboxes\tsandbox::two\na Chrome\ttools::three\n'), [
    'skipped 2 tests, which need a Chrome',
    'skipped 1 test, which needs sandboxes',
  ]);
});
