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
const afterwards = (ended, { jobs = 'success look\nfailure build / check\nskipped publish', issue = '', newer = '0', noJobs = '', works = true } = {}) => {
  writeFileSync(join(folder, 'did'), '');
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
  assert.match(afterwards('completed failure 3', { issue: '12' }), /^issue comment 12 --body /);
  assert.equal(afterwards('completed failure 3', { issue: 'down', works: false }), '', 'or there would be two');
  assert.equal(afterwards('completed success 1', { issue: '12', jobs: 'success look\nskipped publish\nskipped testflight' }), '', 'main had nothing new');
  assert.match(afterwards('completed success 2', { issue: '12', jobs: OUT }), /^issue close 12 --comment It works again: /);
  assert.equal(afterwards('completed success 1', { jobs: OUT }), '');
});
