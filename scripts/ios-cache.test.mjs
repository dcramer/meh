import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';
import { until } from './until.mjs';

const script = resolve(import.meta.dirname, 'ios-cache.sh');

function sandbox(t) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-ios-cache-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const lock = join(folder, 'cache.lock');
  const stamp = join(folder, 'cache.stamp');
  const cache = join(folder, 'cache');
  mkdirSync(cache);
  writeFileSync(join(cache, 'object'), 'v1');
  return { folder, lock, stamp, cache };
}

function trackChild(t, child) {
  const done = new Promise((resolveExit) => child.on('exit', (code) => resolveExit(code)));
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill('SIGTERM');
      await done;
    }
  });
  return done;
}

function holdShared(t, lock, readyFile, releaseFile, extraArgs = []) {
  const child = spawn(script, [
    'shared',
    lock,
    ...extraArgs,
    '--',
    process.execPath,
    '-e',
    `const fs = require('fs'); fs.writeFileSync(process.argv[1], 'ready'); setInterval(() => { if (fs.existsSync(process.argv[2])) process.exit(0); }, 10);`,
    readyFile,
    releaseFile,
  ]);
  const done = trackChild(t, child);
  const waitReady = until(() => existsSync(readyFile), {
    goesOn: () => child.exitCode === null && child.signalCode === null,
    last: () => `reader exit=${child.exitCode}`,
  });
  return { child, waitReady, done };
}

test('prune skips deleting the cache while a build holds the shared lock, and deletes once idle', async (t) => {
  const { folder, lock, stamp, cache } = sandbox(t);
  const ready = join(folder, 'ready');
  const release = join(folder, 'release');
  const reader = holdShared(t, lock, ready, release);
  await reader.waitReady;

  const busy = execFileSync(script, ['prune', lock, stamp, cache], { encoding: 'utf8' });
  assert.equal(busy, '');
  assert.ok(existsSync(join(cache, 'object')), 'cache must stay while a build uses it');

  writeFileSync(release, 'go');
  assert.equal(await reader.done, 0);

  const idle = execFileSync(script, ['prune', lock, stamp, cache], { encoding: 'utf8' });
  assert.match(idle, /deleted the shared compilation cache/);
  assert.ok(!existsSync(cache));
  assert.notEqual(execFileSync(script, ['stamp', stamp], { encoding: 'utf8' }).trim(), 'none');
});

test('replace waits for active builds before deleting, and a second replace with the same stamp keeps the new cache', async (t) => {
  const { folder, lock, stamp, cache } = sandbox(t);
  const seen = execFileSync(script, ['stamp', stamp], { encoding: 'utf8' }).trim();
  const ready = join(folder, 'ready');
  const release = join(folder, 'release');
  const reader = holdShared(t, lock, ready, release);
  await reader.waitReady;

  let replaced = false;
  const replacing = spawn(script, ['replace', lock, stamp, cache, seen]);
  let replaceOut = '';
  replacing.stdout.setEncoding('utf8').on('data', (chunk) => (replaceOut += chunk));
  const replaceDone = trackChild(t, replacing).then((code) => {
    replaced = true;
    return code;
  });

  await until(() => replaceOut.includes('waiting for active builds'), {
    goesOn: () => !replaced,
    last: () => replaceOut,
  });
  assert.equal(replaced, false, 'replace must wait for active shared lock');
  assert.ok(existsSync(join(cache, 'object')));

  writeFileSync(release, 'go');
  assert.equal(await reader.done, 0);
  assert.equal(await replaceDone, 0);
  assert.match(replaceOut, /deletes it and builds again/);
  assert.ok(!existsSync(cache));

  mkdirSync(cache);
  writeFileSync(join(cache, 'fresh'), 'v2');
  const second = execFileSync(script, ['replace', lock, stamp, cache, seen], { encoding: 'utf8' });
  assert.match(second, /replaced by another build/);
  assert.ok(existsSync(join(cache, 'fresh')), 'second replace must not delete the fresh cache');
});

test('shared --record captures the stamp under LOCK_SH so a replacement before start still allows recovery', async (t) => {
  const { folder, lock, stamp, cache } = sandbox(t);
  const initial = execFileSync(script, ['stamp', stamp], { encoding: 'utf8' }).trim();
  execFileSync(script, ['replace', lock, stamp, cache, initial]);
  mkdirSync(cache);
  writeFileSync(join(cache, 'v2'), 'broken-v2');

  const recorded = join(folder, 'seen');
  const ready = join(folder, 'ready');
  const release = join(folder, 'release');
  const reader = holdShared(t, lock, ready, release, ['--record', stamp, recorded]);
  await reader.waitReady;
  writeFileSync(release, 'go');
  assert.equal(await reader.done, 0);

  const seen = readFileSync(recorded, 'utf8').trim();
  assert.notEqual(seen, initial);
  const recovered = execFileSync(script, ['replace', lock, stamp, cache, seen], { encoding: 'utf8' });
  assert.match(recovered, /deletes it and builds again/);
  assert.ok(!existsSync(cache));
});

test('shared allows concurrent builds and preserves non-zero exit codes', async (t) => {
  const { folder, lock } = sandbox(t);
  const r1 = holdShared(t, lock, join(folder, 'r1'), join(folder, 'go'));
  const r2 = holdShared(t, lock, join(folder, 'r2'), join(folder, 'go'));
  await Promise.all([r1.waitReady, r2.waitReady]);
  writeFileSync(join(folder, 'go'), 'go');
  assert.deepEqual(await Promise.all([r1.done, r2.done]), [0, 0]);

  const failed = spawnSync(script, ['shared', lock, '--', 'sh', '-c', 'exit 7']);
  assert.equal(failed.status, 7);
});
