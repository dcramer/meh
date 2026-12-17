import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { compiler, warm } from './warm.mjs';

const LONG_AGO = new Date('2026-01-02T03:04:05Z');

function place(context) {
  const made = fs.mkdtempSync(join(tmpdir(), 'meh-warm-'));
  context.after(() => fs.rmSync(made, { recursive: true }));
  const put = (file, content = file) => {
    fs.mkdirSync(dirname(join(made, file)), { recursive: true });
    fs.writeFileSync(join(made, file), content);
    fs.utimesSync(join(made, file), LONG_AGO, LONG_AGO);
  };
  const library = (folder, name, hash, needs = {}) => {
    put(`${folder}/${name}/aa/fingerprint/lib-${name}`);
    put(`${folder}/${name}/aa/out/lib${name}-aa.rmeta`, JSON.stringify({ name, hash, needs: Object.entries(needs) }));
  };
  return { put, library, at: (path) => join(made, path) };
}

const read = async (file) => JSON.parse(fs.readFileSync(file, 'utf8'));
const isShared = (one, other) => fs.statSync(one).ino === fs.statSync(other).ino;

test('compiled packages are linked, and what cargo writes to again is copied', async (context) => {
  const { put, library, at } = place(context);
  library('main/debug/build', 'tokio', 'one');
  put('main/debug/build/ring/bb/run/output');
  put('main/debug/build/ring/bb/out/ring.a');
  put('main/debug/build/ring/bb/fingerprint/run');

  assert.equal(await warm([at('main')], at('new'), ['mehd'], read), 2);
  const tokio = 'debug/build/tokio/aa/out/libtokio-aa.rmeta';
  assert.ok(isShared(at(`main/${tokio}`), at(`new/${tokio}`)));
  for (const file of ['tokio/aa/fingerprint/lib-tokio', 'ring/bb/run/output', 'ring/bb/out/ring.a']) {
    assert.ok(!isShared(at(`main/debug/build/${file}`), at(`new/debug/build/${file}`)), file);
    assert.equal(fs.statSync(at(`new/debug/build/${file}`)).mtimeMs, LONG_AGO.getTime(), file);
  }
});

test('packages for other systems are linked too', async (context) => {
  const { library, at } = place(context);
  library('main/debug/build', 'serde_derive', 'one');
  library('main/x86_64-pc-windows-gnu/debug/build', 'serde', 'one', { serde_derive: 'one' });
  assert.equal(await warm([at('main')], at('new'), [], read), 2);
  assert.ok(fs.existsSync(at('new/x86_64-pc-windows-gnu/debug/build/serde/aa/out')));
});

test('a package is only linked with the copies it was compiled with', async (context) => {
  const { library, at } = place(context);
  library('full/debug/build', 'serde', 'one');
  library('full/debug/build', 'tokio', 'one');
  library('full/debug/build', 'url', 'one', { serde: 'one' });
  library('full/debug/build', 'rand', 'one');
  library('other/debug/build', 'serde', 'two');
  library('other/debug/build', 'sentry', 'one', { serde: 'two' });
  library('other/debug/build', 'bytes', 'one', { tokio: 'one' });

  assert.equal(await warm([at('other'), at('full')], at('new'), [], read), 5);
  assert.deepEqual(fs.readdirSync(at('new/debug/build')).sort(), ['bytes', 'rand', 'serde', 'tokio', 'url']);
  assert.equal((await read(at('new/debug/build/serde/aa/out/libserde-aa.rmeta'))).hash, 'one');
});

test('what a folder mixed up before is left out, and so is what needs it', async (context) => {
  const { library, at } = place(context);
  library('mixed/debug/build', 'serde', 'one');
  library('mixed/debug/build', 'reqwest', 'one', { serde: 'two' });
  library('mixed/debug/build', 'sentry', 'one', { serde: 'one', reqwest: 'one' });
  library('mixed/debug/build', 'wry', 'one', { gone: 'one' });
  assert.equal(await warm([at('mixed')], at('new'), [], read), 1);
  assert.deepEqual(fs.readdirSync(at('new/debug/build')), ['serde']);
});

test("meh's own crates, what's half done and folders it doesn't know are left alone", async (context) => {
  const { put, library, at } = place(context);
  library('main/debug/build', 'mehd', 'one');
  put('main/debug/build/tokio-1234/output');
  put('main/debug/build/serde/cc/out/half-done.rlib');
  put('main/debug/build/url/dd/fingerprint/invoked.timestamp');
  put('main/debug/build/url/dd/out/liburl-dd.rmeta');
  assert.equal(await warm([at('main'), at('nowhere')], at('new'), ['mehd'], async () => undefined), 0);
  assert.ok(!fs.existsSync(at('new')));
});

test('a folder that has builds of its own is left alone', async (context) => {
  const { library, at } = place(context);
  library('main/debug/build', 'tokio', 'one');
  library('own/debug/build', 'serde', 'one');
  assert.equal(await warm([at('main')], at('own'), [], read), 0);
  assert.ok(!fs.existsSync(at('own/debug/build/tokio')));
});

test('the compiler says which copy of a package another was compiled with', async (context) => {
  const { put, at } = place(context);
  const compile = (folder, name, code, ...options) => {
    put(`${folder}/${name}.rs`, code);
    execFileSync('rustc', ['--edition', '2024', '--crate-type', 'lib', '--emit', 'metadata', '--crate-name', name, '-C', 'extra-filename=-aa', '--out-dir', at(folder), ...options, at(`${folder}/${name}.rs`)]);
  };
  compile('main', 'inner', 'pub fn one() {}');
  compile('main', 'outer', 'pub use inner::one;', '--extern', `inner=${at('main/libinner-aa.rmeta')}`);
  compile('other', 'inner', 'pub fn one() {} pub fn two() {}');

  const ask = compiler();
  const [inner, outer, another] = await Promise.all(['main/libinner-aa.rmeta', 'main/libouter-aa.rmeta', 'other/libinner-aa.rmeta'].map((file) => ask(at(file))));
  assert.deepEqual(outer.needs, [[inner.name, inner.hash]]);
  assert.equal(another.name, inner.name);
  assert.notEqual(another.hash, inner.hash);
  put('main/liblater-aa.rmeta', 'not finished');
  assert.equal(await ask(at('main/liblater-aa.rmeta')), undefined);
});
