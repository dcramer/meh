import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { gather } from './verify/gather.mjs';
import { ALONE, PARTS, REBOOTED, read, whatsWrong, write } from './verify/record.mjs';
import { ThisMac } from './verify/this-mac.mjs';

const passed = (name) => ({ name, outcome: 'passed' });
const left = (name) => ({ name, outcome: 'not applicable' });
const its = (scenario, checks, more) => ({
  version: '0.3.0', commit: 'abc', previous: '0.2.0', sums: { mehd: '1' }, at: 'github',
  checks: { [scenario]: checks }, seconds: {}, pictures: { [`${scenario}-1.png`]: { scenario } }, notTried: ['A restart'], ...more,
});

let folder;
before(() => { folder = mkdtempSync(join(tmpdir(), 'meh-gather-')); });
after(() => rmSync(folder, { recursive: true }));

const results = (name, records) => records.map((record) => {
  const [scenario] = Object.keys(record.checks);
  const part = join(folder, name, scenario);
  mkdirSync(part, { recursive: true });
  write(part, record, PARTS.mac);
  writeFileSync(join(part, `${scenario}-1.png`), scenario);
  return part;
});
const all = (more) => PARTS.mac.needed.map((scenario) => its(scenario, [left(ALONE), passed('It opens'), left(REBOOTED)], more?.(scenario)));

test("what four of GitHub's Macs found becomes one record", () => {
  const report = join(folder, 'whole');
  assert.deepEqual(gather(report, results('good', all())).wrong, []);
  const record = read(report, PARTS.mac);
  assert.deepEqual(Object.keys(record.checks).sort(), [...PARTS.mac.needed].sort());
  assert.equal(Object.keys(record.pictures).length, 4);
  for (const scenario of PARTS.mac.needed) assert.ok(existsSync(join(report, `${scenario}-1.png`)));
});

test('a part that failed, is missing or tried other files is never fine', () => {
  const failed = all((scenario) => (scenario === 'mac-update' ? { checks: { 'mac-update': [{ name: 'It updates', outcome: 'failed' }] } } : {}));
  assert.deepEqual(gather(join(folder, 'one'), results('failed', failed)).wrong, ['mac-update: It updates (failed)']);
  assert.deepEqual(gather(join(folder, 'two'), results('missing', all().slice(1))).wrong, ['mac never ran']);
  assert.throws(() => gather(join(folder, 'three'), results('others', all((scenario) => (scenario === 'mac-x64' ? { sums: { mehd: '2' } } : {})))), /different files/);
  assert.throws(() => gather(join(folder, 'four'), []), /none of the Macs/);
  const twice = [...results('first', all()), ...results('second', all().slice(3))];
  assert.throws(() => gather(join(folder, 'five'), twice), /two results of the same/);
  const empty = join(folder, 'empty');
  mkdirSync(empty);
  writeFileSync(join(empty, 'mac-busy.log'), 'busy');
  assert.deepEqual(gather(join(folder, 'six'), [empty, ...results('rest', all().slice(1))]).wrong, ['mac never ran']);
  assert.ok(existsSync(join(folder, 'six/mac-busy.log')));
});

test("only GitHub's Macs may leave out a restart and the internet, and nothing else", () => {
  const checks = { mac: [left(ALONE), passed('It opens'), left(REBOOTED)] };
  assert.deepEqual(whatsWrong({ at: 'github', checks: { mac: [left(ALONE), left(REBOOTED)] } }, ['mac']), ['mac tried nothing']);
  assert.deepEqual(whatsWrong({ at: 'github', checks }, ['mac']), []);
  assert.equal(whatsWrong({ checks }, ['mac']).length, 2);
  assert.equal(whatsWrong({ at: 'github', checks: { mac: [left('It opens')] } }, ['mac']).length, 1);
  assert.equal(whatsWrong({ at: 'github', checks: { mac: [{ name: REBOOTED, outcome: 'failed' }] } }, ['mac']).length, 1);
});

test("it never changes a Mac that isn't GitHub's", async (t) => {
  const setup = spawnSync('/bin/bash', [join(import.meta.dirname, 'verify/mac-setup.sh'), 'here'], { encoding: 'utf8', env: { ...process.env, GITHUB_ACTIONS: '', PATH: folder } });
  assert.notEqual(setup.status, 0);
  assert.match(setup.stderr, /only for a VM, or for one of GitHub's/);
  const was = { ...process.env };
  t.after(() => { process.env = was; });
  for (const env of [{}, { GITHUB_ACTIONS: 'true' }, { GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'self-hosted' }]) {
    delete process.env.GITHUB_ACTIONS;
    delete process.env.RUNNER_ENVIRONMENT;
    Object.assign(process.env, env);
    const mac = new ThisMac();
    mac.run = () => assert.fail('it ran something');
    await assert.rejects(mac.boot('desk'), /only for one of GitHub's/);
  }
});
