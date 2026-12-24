import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { takeTurn } from './turn.mjs';

const nobody = (who) => assert.fail(`it waited for ${who}`);

async function twoWant(turn, ends) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-turn-'));
  const all = [];
  const takes = (who, waitsFor) => {
    all.push(takeTurn(join(folder, 'kept', turn), who, waitsFor));
    return all.at(-1);
  };
  try {
    const first = takes('/work/first', nobody);
    await first.comes;
    let second;
    const before = await new Promise((waits) => (second = takes('/work/second', waits)));
    assert.equal(before, '/work/first');
    const came = second.comes.then(() => 'second');
    ends(first);
    await once(first.holder, 'close');
    assert.equal(await came, 'second');
    second.over();
    await once(second.holder, 'close');
    const third = takes('/work/third', nobody);
    await third.comes;
  } finally {
    for (const { holder } of all) holder.kill('SIGKILL');
    rmSync(folder, { recursive: true });
  }
}

test('tests wait until the ones before are over, and say whose those are', () => twoWant('over', (first) => first.over()));

test('a turn is over with whoever had it, also if that was killed', () => twoWant('killed', (first) => first.holder.kill('SIGKILL')));

test('who is stopped while it waits has no turn', async () => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-turn-'));
  const first = takeTurn(join(folder, 'turn'), 'first', nobody);
  try {
    await first.comes;
    let second;
    await new Promise((waits) => (second = takeTurn(join(folder, 'turn'), 'second', waits)));
    process.kill(-second.holder.pid);
    await assert.rejects(second.comes, /ended before it came/);
  } finally {
    first.holder.kill('SIGKILL');
    rmSync(folder, { recursive: true });
  }
});

test('tests whose run was killed are stopped, and over before the next ones start', async () => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-turn-'));
  const file = join(folder, 'turn');
  const tests = "process.on('SIGTERM', () => setTimeout(() => process.exit(), 300)); setInterval(() => {}, 1000); console.log(process.pid);";
  const runs = `
    import { spawn } from 'node:child_process';
    import { takeTurn } from ${JSON.stringify(new URL('turn.mjs', import.meta.url).href)};
    const turn = takeTurn(${JSON.stringify(file)}, 'killed', () => {});
    await turn.comes;
    const tests = spawn(process.execPath, ['-e', ${JSON.stringify(tests)}], { detached: true, stdio: ['ignore', 'inherit', 'inherit'] });
    turn.began(tests.pid);
  `;
  const run = spawn(process.execPath, ['--input-type=module', '-e', runs], { stdio: ['ignore', 'pipe', 'inherit'] });
  let group;
  let next;
  try {
    const [said] = await once(run.stdout.setEncoding('utf8'), 'data');
    group = Number(said);
    await new Promise((waits) => (next = takeTurn(file, 'next', waits)));
    run.kill('SIGKILL');
    await next.comes;
    assert.throws(() => process.kill(-group, 0), { code: 'ESRCH' });
    group = undefined;
  } finally {
    run.kill('SIGKILL');
    next?.holder.kill('SIGKILL');
    if (group) process.kill(-group, 'SIGKILL');
    rmSync(folder, { recursive: true });
  }
});
