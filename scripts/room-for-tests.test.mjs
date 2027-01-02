import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

const SCRIPT = join(import.meta.dirname, 'room-for-tests.sh');
const ALL = `${realpathSync(process.platform === 'linux' ? '/dev/shm' : '/tmp')}/mt-${process.getuid()}`;

function roomOf(pid, minutesOld = 0) {
  const room = join(ALL, String(pid));
  mkdirSync(room, { recursive: true, mode: 0o700 });
  writeFileSync(join(room, 'left'), '');
  age(room, minutesOld);
  return room;
}

function age(room, minutesOld) {
  const then = new Date(Date.now() - minutesOld * 60_000);
  utimesSync(room, then, then);
}

test('a run gets an empty room, and only the rooms of runs that ended over an hour ago go', (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-room-'));
  const goesOn = spawn('sleep', ['60'], { stdio: 'ignore' });
  t.after(() => {
    goesOn.kill();
    for (const path of [folder, join(ALL, String(goesOn.pid)), join(ALL, String(process.pid))]) rmSync(path, { recursive: true, force: true });
  });
  const ended = roomOf(spawnSync('true').pid);
  mkdirSync(join(ended, 'locked/note'), { recursive: true });
  chmodSync(join(ended, 'locked'), 0);
  age(ended, 90);
  const justEnded = roomOf(spawnSync('true').pid, 5);
  const inUse = roomOf(goesOn.pid, 90);
  const own = roomOf(process.pid);
  if (process.platform === 'darwin') {
    const socket = join(own, 'meh-12345678/sandboxes/0000000001PKM3ZCWQMZVYGKFM/host/run/r-acdf314a.sock');
    assert.ok(Buffer.byteLength(socket) < 104);
  }
  const said = join(folder, 'env');
  t.after(() => rmSync(justEnded, { recursive: true, force: true }));

  execFileSync(SCRIPT, { env: { ...process.env, NEXTEST_ENV: said, MEH_TRACES_TO: undefined } });

  const user = process.platform === 'linux' ? 'USER=runner\nLOGNAME=runner\n' : '';
  assert.equal(readFileSync(said, 'utf8'), `TMPDIR=${own}\nGIT_CONFIG_GLOBAL=${own}/gitconfig\nGIT_CONFIG_NOSYSTEM=1\nSHELL=/bin/sh\n${user}MEH_TRACES_TO=\n`, 'on Linux a test runs as GitHub\'s user, whose name reports hide');
  const tidiesUp = (key) => execFileSync('git', ['config', '--file', join(own, 'gitconfig'), '--type=bool', key], { encoding: 'utf8' }).trim();
  assert.deepEqual(['gc.auto', 'maintenance.auto'].map(tidiesUp), ['false', 'false']);
  assert.ok(existsSync(own) && !existsSync(join(own, 'left')));
  assert.ok(existsSync(join(inUse, 'left')));
  assert.ok(existsSync(join(justEnded, 'left')));
  assert.ok(!existsSync(ended));
});
