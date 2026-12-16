import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { warm } from './warm.mjs';

const LONG_AGO = new Date('2026-01-02T03:04:05Z');

function place(context) {
  const made = fs.mkdtempSync(join(tmpdir(), 'meh-warm-'));
  context.after(() => fs.rmSync(made, { recursive: true }));
  const put = (file) => {
    fs.mkdirSync(dirname(join(made, file)), { recursive: true });
    fs.writeFileSync(join(made, file), file);
    fs.utimesSync(join(made, file), LONG_AGO, LONG_AGO);
  };
  return { put, at: (path) => join(made, path) };
}

const isShared = (one, other) => fs.statSync(one).ino === fs.statSync(other).ino;

test('compiled packages are linked, and what cargo writes to again is copied', (context) => {
  const { put, at } = place(context);
  put('main/build/tokio/aa/out/libtokio.rlib');
  put('main/build/tokio/aa/fingerprint/lib-tokio');
  put('main/build/ring/bb/run/output');
  put('main/build/ring/bb/out/ring.a');
  put('main/build/ring/bb/fingerprint/run');

  assert.equal(warm([at('main')], at('new'), ['mehd']), 2);
  assert.ok(isShared(at('main/build/tokio/aa/out/libtokio.rlib'), at('new/build/tokio/aa/out/libtokio.rlib')));
  for (const file of ['tokio/aa/fingerprint/lib-tokio', 'ring/bb/run/output', 'ring/bb/out/ring.a']) {
    assert.ok(!isShared(at(`main/build/${file}`), at(`new/build/${file}`)), file);
    assert.equal(fs.statSync(at(`new/build/${file}`)).mtimeMs, LONG_AGO.getTime(), file);
  }
});

test("meh's own crates and folders it doesn't know are left alone", (context) => {
  const { put, at } = place(context);
  put('main/build/mehd/aa/out/libmehd.rlib');
  put('main/build/mehd/aa/fingerprint/lib-mehd');
  put('main/build/tokio-1234/output');
  put('main/build/serde/cc/out/half-done.rlib');
  assert.equal(warm([at('main'), at('nowhere')], at('new'), ['mehd']), 0);
  assert.ok(!fs.existsSync(at('new')));
});

test('a folder that has builds of its own is left alone', (context) => {
  const { put, at } = place(context);
  put('main/build/tokio/aa/fingerprint/lib-tokio');
  put('own/build/serde/bb/fingerprint/lib-serde');
  assert.equal(warm([at('main')], at('own'), []), 0);
  assert.ok(!fs.existsSync(at('own/build/tokio')));
});
