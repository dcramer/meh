import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { hosts } from './connectors.mjs';
import { sites } from './icons.mjs';
import { carrying, furtherOn, pick, removeAll } from './look.mjs';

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

test("a copy goes also if an agent read a skill in it, whose folder can't be written to", () => {
  const copy = fs.mkdtempSync(join(tmpdir(), 'meh-look-test-'));
  const skill = join(copy, 'skills', 'runbook');
  fs.mkdirSync(skill, { recursive: true });
  fs.writeFileSync(join(skill, 'SKILL.md'), '');
  for (const folder of [skill, join(copy, 'skills')]) fs.chmodSync(folder, 0o555);
  removeAll(copy);
  assert.ok(!fs.existsSync(copy));
});

test('every popular address has a pretend server', () => {
  const all = hosts();
  assert.ok(all.includes('mcp.linear.app') && all.includes('api.githubcopilot.com'), all.join());
  const icons = sites();
  assert.ok(icons.includes('linear.app') && icons.includes('playwright.dev'), icons.join());
});

test('it scrolls to what is called just that, and not past what can be seen', () => {
  const spot = (name, beyond) => ({ name, beyond });
  const calc = spot('calc', []);
  assert.equal(furtherOn([spot('web'), calc], 'calc'), calc);
  assert.equal(furtherOn([spot('web')], 'calc'), undefined);
  assert.equal(furtherOn([spot('Calc'), calc], 'calc'), undefined);
  const first = spot('service-1', []);
  assert.equal(furtherOn([spot('service-19'), spot('service-17'), first], 'service-1'), first);
  assert.equal(furtherOn([spot('service-19'), spot('service-10', [])], 'service-1'), undefined);
  assert.equal(furtherOn([spot('service-11', []), spot('service-10', [])], 'service-1'), undefined);
});

test('a tab of the side panel tells two of the same name apart', () => {
  const inThread = { name: 'Copy' };
  const inPanel = { name: 'Copy', tab: 'plan.png' };
  const all = [inThread, inPanel];
  assert.deepEqual(pick(all, 'Copy'), all);
  assert.deepEqual(pick(all, 'copy in plan'), [inPanel]);
  assert.deepEqual(pick(all, 'Copy#1'), [inThread]);
  const below = { ...inPanel, beyond: [] };
  assert.equal(furtherOn([inThread, below], 'Copy in plan.png'), below);
});
