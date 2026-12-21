import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

const script = (name) => join(import.meta.dirname, name);
const RUN = `"$GROUP" && . "$NEXTEST_ENV" && export MEH_TESTS_GROUP && "$ONE_TEST" 20 sh -c "$TEST"`;
const hasGroups = spawnSync('systemd-run', ['--user', '--scope', '--quiet', 'true']).status === 0;

function runs(t, code) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-one-test-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const env = { ...process.env, GROUP: script('group-for-tests.sh'), ONE_TEST: script('one-test.sh'), NEXTEST_ENV: join(folder, 'env'), LEFT: join(folder, 'left'), TEST: code };
  const { status, stderr } = spawnSync('sh', ['-c', `${RUN}; exit $?`], { env, encoding: 'utf8', timeout: 60_000 });
  return { status, stderr, left: () => Number(readFileSync(env.LEFT, 'utf8')) };
}

function isRunning(pid) {
  const { status, stdout } = spawnSync('ps', ['-o', 'stat=', '-p', String(pid)], { encoding: 'utf8' });
  const isKilledButNotCollected = stdout.startsWith('Z');
  return status === 0 && !isKilledButNotCollected;
}

test('a test ends as it did by itself', { skip: !hasGroups }, (t) => {
  assert.equal(runs(t, 'exit 0').status, 0);
  assert.equal(runs(t, 'exit 7').status, 7);
});

test('a test that starts itself again and again fails, also if it says it passed', { skip: !hasGroups }, (t) => {
  const { status, stderr } = runs(t, 'for i in $(seq 40); do (sleep 60 > /dev/null 2>&1 &) 2> /dev/null; done; exit 0');

  assert.equal(status, 1);
  assert.match(stderr, /more than 20 processes/);
});

test('what a test leaves running ends with it', { skip: !hasGroups }, (t) => {
  const { status, left } = runs(t, 'setsid sleep 60 > /dev/null 2>&1 & echo $! > "$LEFT"; exit 0');

  assert.equal(status, 0);
  assert.ok(!isRunning(left()));
});

test('without groups a test just runs', () => {
  const env = { ...process.env };
  delete env.MEH_TESTS_GROUP;
  assert.equal(spawnSync(script('one-test.sh'), ['20', 'sh', '-c', 'exit 7'], { env }).status, 7);
});
