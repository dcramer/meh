import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

const script = (name) => join(import.meta.dirname, name);
const RUN = `"$GROUP" && . "$NEXTEST_ENV" && export MEH_TESTS_GROUP && "$ONE_TEST" 20 "$ENDS_WITHIN" sh -c "$TEST"`;
const hasGroups = spawnSync('systemd-run', ['--user', '--scope', '--quiet', 'true']).status === 0;

function runs(t, code, endsWithin = 2) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-one-test-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const env = { ...process.env, GROUP: script('group-for-tests.sh'), ONE_TEST: script('one-test.sh'), NEXTEST_ENV: join(folder, 'env'), LEFT: join(folder, 'left'), TEST: code, ENDS_WITHIN: String(endsWithin) };
  const { status, stderr } = spawnSync('sh', ['-c', `${RUN}; exit $?`], { env, encoding: 'utf8', timeout: 40_000 });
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
  const forks = `${JSON.stringify(process.execPath)} -e 'const { spawn } = require("node:child_process"); for (let i = 0; i < 40; i += 1) { const child = spawn("sleep", ["60"], { stdio: "ignore" }); child.on("error", () => {}); child.unref(); }' && exit 0`;
  const { status, stderr } = runs(t, forks);

  assert.equal(status, 1);
  assert.match(stderr, /more than 20 processes/);
});

test('a test that leaves something running fails, says what, and that ends with it', { skip: !hasGroups }, (t) => {
  const { status, stderr, left } = runs(t, 'setsid sleep 60 > /dev/null 2>&1 & echo $! > "$LEFT"; exit 0');

  assert.equal(status, 1);
  assert.match(stderr, /left these running/);
  assert.match(stderr, /sleep 60/);
  assert.ok(!isRunning(left()));
});

test('what is still ending when a test is over is not left running', { skip: !hasGroups }, (t) => {
  const { status, stderr } = runs(t, 'setsid sleep 0.3 > /dev/null 2>&1 & exit 0');

  assert.equal(status, 0);
  assert.doesNotMatch(stderr, /left these running/);
});

test('a test that is ended for taking too long is ended at once, with all it left', { skip: !hasGroups }, (t) => {
  const ends = 'setsid sleep 60 > /dev/null 2>&1 & echo $! > "$LEFT"; kill -TERM $PPID; exit 0';
  const { status, stderr, left } = runs(t, ends, 50);

  assert.equal(status, 1);
  assert.match(stderr, /sleep 60/);
  assert.ok(!isRunning(left()));
});

test('without groups a test just runs', () => {
  const env = { ...process.env };
  delete env.MEH_TESTS_GROUP;
  assert.equal(spawnSync(script('one-test.sh'), ['20', '2', 'sh', '-c', 'exit 7'], { env }).status, 7);
});

test('a test an agent runs sees nothing of where that agent keeps its settings', () => {
  const env = { ...process.env, CLAUDE_CONFIG_DIR: '/agent/claude', CODEX_HOME: '/agent/codex', ZDOTDIR: '/agent/zsh', BASH_ENV: '/agent/bash' };
  delete env.MEH_TESTS_GROUP;
  const says = 'echo "${CLAUDE_CONFIG_DIR-}${CODEX_HOME-}${ZDOTDIR-}${BASH_ENV-}"';
  const { stdout } = spawnSync(script('one-test.sh'), ['20', '2', 'sh', '-c', says], { env, encoding: 'utf8' });
  assert.equal(stdout, '\n');
});

test('a test works in its own folders, not in the repository of the git hook or rebase that runs it', () => {
  const env = { ...process.env, GIT_COMMON_DIR: '/a/.git', GIT_DIR: '/a/.git', GIT_INDEX_FILE: '/a/index', GIT_PREFIX: 'b/', GIT_WORK_TREE: '/a' };
  delete env.MEH_TESTS_GROUP;
  const says = 'echo "${GIT_COMMON_DIR-}${GIT_DIR-}${GIT_INDEX_FILE-}${GIT_PREFIX-}${GIT_WORK_TREE-}"';
  const { stdout } = spawnSync(script('one-test.sh'), ['20', '2', 'sh', '-c', says], { env, encoding: 'utf8' });
  assert.equal(stdout, '\n');
});
