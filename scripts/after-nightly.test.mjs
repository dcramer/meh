import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

const folder = mkdtempSync(join(tmpdir(), 'meh-after-nightly-'));
after(() => rmSync(folder, { recursive: true }));
writeFileSync(
  join(folder, 'gh'),
  `#!/bin/sh
case "$*" in
  'run view 7 --json status'*) echo "$ENDED https://github.com/o/r/actions/runs/7" ;;
  'run view 7 --json jobs'*) printf '%s\\n' "$JOBS" ;;
  'run view 7 --attempt '*' --log-failed') cat '${folder}/log-'"$5" ;;
  'run list'*) echo "$NEWER" ;;
  'issue list'*) [ "$ISSUE" != down ] || exit 1; echo "$ISSUE" ;;
  *)
    printf '%s\\n' "$*" >> '${folder}/did'
    case "$*" in 'run rerun 7 --failed') [ -z "$NO_JOBS" ] ;; 'run rerun 7') [ "$NO_JOBS" != 'and no rerun' ] ;; esac
    ;;
esac
`,
  { mode: 0o755 },
);

const OUT = 'success publish\nsuccess testflight / testflight';
const afterwards = (ended, { jobs = 'success look\nfailure build / check\nskipped publish', issue = '', newer = '0', noJobs = '', works = true, logs = [] } = {}) => {
  writeFileSync(join(folder, 'did'), '');
  for (const attempt of [1, 2, 3]) rmSync(join(folder, `log-${attempt}`), { force: true });
  logs.forEach((lines, nth) => writeFileSync(join(folder, `log-${nth + 1}`), lines.map((line) => `${line}\n`).join('')));
  const { status, stderr } = spawnSync(resolve(import.meta.dirname, 'after-nightly.sh'), ['7'], {
    encoding: 'utf8',
    env: { PATH: `${folder}:${process.env.PATH}`, ENDED: ended, JOBS: jobs, ISSUE: issue, NEWER: newer, NO_JOBS: noJobs },
  });
  assert.equal(status === 0, works, stderr);
  return readFileSync(join(folder, 'did'), 'utf8');
};

test('a nightly that ended early goes on by itself, however it ended', () => {
  for (const ended of ['failure 1', 'cancelled 1', 'timed_out 2']) assert.equal(afterwards(`completed ${ended}`), 'run rerun 7 --failed\n');
  assert.equal(afterwards('completed cancelled 1', { jobs: '', noJobs: 'yes' }), 'run rerun 7 --failed\nrun rerun 7\n', 'it was stopped before it had any');
  assert.equal(afterwards('in_progress  2'), '', 'somebody was faster');
  for (const attempt of [1, 3]) assert.equal(afterwards(`completed failure ${attempt}`, { newer: '8' }), '', 'a newer one is out');
});

test('one that never gets through is one issue, until a nightly got everywhere', () => {
  const first = afterwards('completed failure 3', { newer: '6' });
  assert.match(first, /^issue create --title Nightlies don't get through --label dev --body The nightly of \d{4}-\d\d-\d\d didn't get through/);
  assert.match(first, /actions\/runs\/7\n\n- build \/ check: failure\n\n/);
  assert.match(afterwards('completed cancelled 1', { noJobs: 'and no rerun' }), /^issue create /m, 'GitHub wouldn\'t repeat it');
  const none = afterwards('completed cancelled 1', { jobs: '', noJobs: 'and no rerun' });
  assert.match(none, /^issue create /m);
  assert.doesNotMatch(none, /^ *- /m, 'it was stopped before it had any');
  assert.match(afterwards('completed failure 3', { issue: '12' }), /^issue comment 12 --body /);
  assert.equal(afterwards('completed failure 3', { issue: 'down', works: false }), '', 'or there would be two');
  assert.equal(afterwards('completed success 1', { issue: '12', jobs: 'success look\nskipped publish\nskipped testflight' }), '', 'main had nothing new');
  assert.match(afterwards('completed success 2', { issue: '12', jobs: OUT }), /^issue close 12 --comment It works again: /);
  assert.equal(afterwards('completed success 1', { jobs: OUT }), '');
});

const said = (job, ...lines) => lines.map((line) => `${job}\tUNKNOWN STEP\t2026-12-24T09:42:10.1974819Z ${line}`);
const nextest = (job, names, { esc = '^[', from = 1, took = '0.026' } = {}) => {
  const result = (name, nth) => `${esc}[31;1m        FAIL${esc}[0m [   ${took}s] (${String(from + nth).padStart(4)}/5645) ${esc}[35;1mmehd${esc}[0m ${esc}[36mgateway::tests${esc}[0m::${esc}[34;1m${name}${esc}[0m`;
  return said(
    job,
    '        SLOW [> 60.000s] (─────────) mehd is_only_slow',
    ...names.map(result),
    `${esc}[31;1m     Summary${esc}[0m [ 502.176s] 5645 tests run: ${5645 - names.length} passed, ${names.length} failed, 82 skipped`,
    ...names.flatMap((name, nth) => [result(name, nth), '  stdout ───', '            FAIL [   0.001s] (1/1) printed by_a_test', '    ✖ printed by a test (1.5ms)']),
    '##[error]Process completed with exit code 100.',
  );
};
const CHECK = 'build / check';

test('one whose tests fail twice in the same way stops, and names them', () => {
  const logs = [nextest(CHECK, ['b', 'a']), nextest(CHECK, ['a', 'b'], { esc: '\x1b', from: 3270, took: '1.900' })];
  assert.equal(afterwards('completed failure 1', { logs }), 'run rerun 7 --failed\n', 'it may have been chance');
  const stopped = afterwards('completed failure 2', { logs });
  assert.match(stopped, /^issue create .* doesn't try again by itself, because the same tests failed twice in a row: /);
  assert.match(stopped, /\n\n- build \/ check: failure\n  - `mehd gateway::tests::a`\n  - `mehd gateway::tests::b`\n\nWhat it got/);
  assert.match(afterwards('completed failure 2', { logs, issue: '12' }), /^issue comment 12 /);
});

test("one that fails in another way, or in a way that can't be read, goes on", () => {
  const again = (...logs) => assert.equal(afterwards('completed failure 2', { logs }), 'run rerun 7 --failed\n');
  again(nextest(CHECK, ['a', 'b']), nextest(CHECK, ['a']));
  again(nextest(CHECK, ['a']), said('testflight / iphone', '##[error]Process completed with exit code 1.'));
  again(said(CHECK, 'curl: (22) 503'), said(CHECK, 'curl: (22) 503'));
  again(...[1, 2].map(() => said(CHECK, '  SETUP FAIL [   0.003s] room: false', '     Summary [   0.003s] 0 tests run', '  SETUP FAIL [   0.003s] room: false')));
  again(nextest(CHECK, ['a']));
  again();
});

test("tests of the page count too, without how long they took", () => {
  const node = (took) => said(CHECK, `✖ it adds (really) (${took}ms)`, '✔ it works (1.2ms)', '✖ failing tests:', `  ✖ asks \`@somebody\` (${took}ms)`);
  assert.match(afterwards('completed failure 2', { logs: [node('30.5'), node('4')] }), /\n  - `asks @somebody`\n  - `it adds \(really\)`\n\n/);
});

test('the names go under their job, and never make it too long', () => {
  const many = Array.from({ length: 3000 }, (_, nth) => `${'x'.repeat(60)}_${String(nth).padStart(4, '0')}`);
  const jobs = 'success look\nfailure build / check\ncancelled build / app';
  const says = afterwards('completed failure 3', { jobs, logs: [[], [], nextest(CHECK, many)] });
  assert.match(says, /_0019`\n  - and 2980 more\n- build \/ app: cancelled\n\n/);
  assert.doesNotMatch(says, /_0020|twice in a row/);
});
