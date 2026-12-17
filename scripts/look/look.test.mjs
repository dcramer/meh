import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { test } from 'node:test';
import { carrying } from './look.mjs';

test('stopping one copy finds only what that copy started', { skip: process.platform !== 'linux' }, async () => {
  const marks = ['one', 'one-more'].map((name) => `MEH_LOOK=/nowhere/${process.pid}/${name}`);
  const running = marks.map((mark) => spawn('sleep', ['30'], { env: { PATH: process.env.PATH, MEH_LOOK: mark.slice('MEH_LOOK='.length) } }));
  try {
    await Promise.all(running.map((child) => once(child, 'spawn')));
    assert.deepEqual(marks.map(carrying), running.map(({ pid }) => [pid]));
  } finally {
    running.forEach((child) => child.kill());
  }
  await Promise.all(running.map((child) => child.exitCode ?? child.signalCode ?? once(child, 'exit')));
  assert.deepEqual(marks.flatMap(carrying), []);
});
