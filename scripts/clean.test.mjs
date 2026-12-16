import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import test from 'node:test';
import { outdated, whileNothingBuilds } from './clean.mjs';

const HOUR = 60 * 60 * 1000;
const now = Date.now();

function folder(context) {
  const made = fs.mkdtempSync(join(tmpdir(), 'meh-clean-'));
  context.after(() => fs.rmSync(made, { recursive: true }));
  return made;
}

function put(file, hoursAgo) {
  fs.mkdirSync(dirname(file), { recursive: true });
  fs.writeFileSync(file, 'x');
  const at = new Date(now - hoursAgo * HOUR);
  fs.utimesSync(file, at, at);
}

test('the newest build of each kind stays, and so does anything recent', (context) => {
  const debug = folder(context);
  const unit = (crate, id, made, hoursAgo) => put(join(debug, 'build', crate, id, 'out', made.replace('*', id)), hoursAgo);
  unit('mehd', 'aa', 'libmehd-*.rlib', 9);
  unit('mehd', 'bb', 'libmehd-*.rlib', 5);
  unit('mehd', 'cc', 'libmehd-*.rlib', 3);
  unit('mehd', 'dd', 'gateway-*', 30);
  unit('meh-link', 'ee', 'libmeh_link-*.rlib', 1);
  unit('meh-link', 'ff', 'libmeh_link-*.rlib', 0);
  unit('tokio', 'gg', 'libtokio-*.rlib', 90);
  unit('tokio', 'hh', 'libtokio-*.rlib', 80);
  put(join(debug, 'incremental/mehd-1a/s/work'), 8);
  put(join(debug, 'incremental/mehd-2b/s/work'), 7);
  put(join(debug, 'incremental/gateway-3c/s/work'), 70);

  const gone = outdated(debug, ['mehd', 'meh-link'], now).map((build) => basename(build.folder));
  assert.deepEqual(gone.sort(), ['aa', 'bb', 'mehd-1a']);
});

test('nothing is deleted while cargo holds one of its locks', { skip: process.platform !== 'linux' }, async (context) => {
  const debug = folder(context);
  for (const name of ['.cargo-lock', '.cargo-build-lock']) fs.writeFileSync(join(debug, name), '');
  assert.equal(whileNothingBuilds(debug, ['true']), 0);

  const build = spawn('flock', [join(debug, '.cargo-build-lock'), 'sh', '-c', 'echo building; read done'], { stdio: ['pipe', 'pipe', 'inherit'] });
  await once(build.stdout, 'data');
  assert.equal(whileNothingBuilds(debug, ['touch', join(debug, 'reached')]), 75);
  assert.equal(fs.existsSync(join(debug, 'reached')), false);
  build.stdin.end('\n');
  await once(build, 'exit');
  assert.equal(whileNothingBuilds(debug, ['true']), 0);
});
