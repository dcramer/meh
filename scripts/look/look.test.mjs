import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { promisify } from 'node:util';
import { hosts } from './connectors.mjs';
import * as github from './github.mjs';
import { sites } from './icons.mjs';
import { carrying, furtherOn, underMoreBelow, pick, removeAll } from './look.mjs';
import * as skills from './skills.mjs';

const run = promisify(execFile);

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
  assert.ok(icons.includes('linear.app') && icons.includes('notion.com'), icons.join());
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

test('it scrolls on when "More below" is over what it wants to click', () => {
  const hint = { name: 'More below', at: [260, 537, 480, 20] };
  const under = { name: 'API key', at: [260, 515, 480, 60] };
  const above = { name: 'Grok', at: [260, 472, 480, 60] };
  const all = [above, under, hint];
  assert.equal(underMoreBelow(all, 'API key').name, 'API key');
  assert.equal(underMoreBelow(all, 'Grok'), undefined);
  assert.equal(underMoreBelow(all, 'More below'), undefined);
  assert.equal(underMoreBelow([above, under], 'API key'), undefined);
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

test('the pretend GitHub serves skill repositories as partial git clones', async () => {
  const server = await github.open();
  const clone = fs.mkdtempSync(join(tmpdir(), 'meh-look-clone-'));
  try {
    const meta = await fetch(`${server.url}/repos/acme/skills`).then((r) => r.json());
    assert.equal(meta.full_name, 'acme/skills');
    assert.equal(meta.default_branch, 'main');
    assert.deepEqual(await fetch(`${server.url}/repositories/${meta.id}`).then((r) => r.json()), meta);
    const git = async (args) => (await run('git', ['-C', clone, ...args], { encoding: 'utf8' })).stdout;
    const commit = async (name, ref) => (await git(['ls-remote', `${server.url}/${name}.git`, ref])).split('\t')[0];
    const v1 = await commit('acme/skills', 'HEAD');
    const v2 = await commit('acme/skills', 'refs/heads/main');
    assert.match(v1, /^[0-9a-f]{40}$/);
    assert.match(v2, /^[0-9a-f]{40}$/);
    assert.notEqual(v1, v2);
    await git(['init', '-q', '--bare']);
    await git(['config', 'remote.origin.url', `${server.url}/acme/skills.git`]);
    await git(['config', 'remote.origin.promisor', 'true']);
    await git(['config', 'remote.origin.partialclonefilter', 'blob:none']);
    await git(['fetch', '--depth=1', '--filter=blob:none', '--no-tags', '--quiet', 'origin', `+${v1}:refs/meh/newest`]);
    const tree = await git(['ls-tree', '-r', '--full-tree', v1]);
    assert.match(tree, /skills\/ship-it\/SKILL\.md/);
    const blob = tree.split('\n').find((line) => line.endsWith('\tskills/ship-it/SKILL.md')).split(/\s+/)[2];
    await git(['-c', 'fetch.negotiationAlgorithm=noop', 'fetch', '--filter=blob:none', '--no-tags', '--quiet', 'origin', blob]);
    assert.match(await git(['cat-file', '-p', blob]), /Version 1\./);
    await git(['fetch', '--depth=1', '--filter=blob:none', '--no-tags', '--quiet', 'origin', `+${v2}:refs/meh/newest`]);
    const v2Tree = await git(['ls-tree', '-r', '--full-tree', v2]);
    const v2Blob = v2Tree.split('\n').find((line) => line.endsWith('\tskills/ship-it/SKILL.md')).split(/\s+/)[2];
    await git(['-c', 'fetch.negotiationAlgorithm=noop', 'fetch', '--filter=blob:none', '--no-tags', '--quiet', 'origin', v2Blob]);
    assert.match(await git(['cat-file', '-p', v2Blob]), /Version 2\./);
    const dotfiles = await commit('dana/dotfiles', 'HEAD');
    assert.match(dotfiles, /^[0-9a-f]{40}$/);
    const big = await commit('acme/monorepo', 'HEAD');
    assert.match(big, /^[0-9a-f]{40}$/);
  } finally {
    await server.close();
    fs.rmSync(clone, { recursive: true, force: true });
  }
});
