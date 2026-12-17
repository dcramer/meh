import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import test from 'node:test';
import { affected, cratesHere } from './checks.mjs';

const root = resolve(import.meta.dirname, '..');
const crates = cratesHere();
const all = [...crates.keys()].sort();
const tested = (...changes) => {
  const { crates: names, browser } = affected(changes, crates);
  return [...names].sort().concat(browser ? 'browser' : []);
};

test('a crate is tested with everything that uses it', () => {
  assert.deepEqual(tested('crates/meh-app/src/shell.rs'), ['meh-app']);
  assert.deepEqual(tested('crates/meh-client/src/setup.rs'), ['meh-app', 'meh-client']);
  assert.deepEqual(tested('crates/mehd/src/desk.rs'), ['meh-client', 'mehd']);
  assert.deepEqual(tested('crates/meh-version/src/lib.rs'), all.filter((name) => name !== 'meh-proto'));
  assert.deepEqual(tested('crates/meh-proto/src/id.rs'), all.filter((name) => !['meh-telemetry', 'meh-version'].includes(name)));
});

test('a crate has its folder\'s name, the shared lints, and is never published', () => {
  for (const folder of readdirSync(join(root, 'crates'))) {
    const manifest = readFileSync(join(root, 'crates', folder, 'Cargo.toml'), 'utf8');
    const [, about] = manifest.match(/^\[package\]\n([^[]*)/m);
    assert.equal(about.match(/^name = "(.*)"$/m)[1], folder);
    assert.match(about, /^publish = false$/m, folder);
    assert.match(manifest, /^\[lints\]\nworkspace = true$/m, folder);
  }
});

test('words build nothing', () => {
  assert.deepEqual(tested('README.md', 'docs/design.md', 'web/site/src/content/docs/docs/api.mdx', 'scripts/look/look.mjs'), []);
});

test('the page is tested in a browser and in the app', () => {
  assert.deepEqual(tested('web/conversation/src/turns.ts'), ['meh-app', 'browser']);
});

test('everything is tested when it could be anything, or nobody says what changed', () => {
  for (const file of ['Cargo.toml', 'Cargo.lock', '.cargo/config.toml', 'rust-toolchain.toml', 'dev', 'scripts/checks.mjs', 'crates/gone/src/lib.rs', 'something/new']) {
    assert.deepEqual(tested('README.md', file), [...all, 'browser'], file);
  }
  assert.deepEqual([...affected(undefined, crates).crates].sort(), all);
});

test('a crate is tested when a file it reads from elsewhere changes', () => {
  let found = 0;
  for (const crate of all) {
    const folder = join(root, 'crates', crate);
    for (const name of readdirSync(folder, { recursive: true }).filter((file) => file.endsWith('.rs'))) {
      const file = join(folder, name);
      for (const [, path] of readFileSync(file, 'utf8').matchAll(/"((?:\.\.\/)+[^"\n]+)"/g)) {
        for (const read of [resolve(dirname(file), path), resolve(folder, path)]) {
          const from = relative(root, read);
          if (from.startsWith('..') || !existsSync(read) || !relative(folder, read).startsWith('..')) continue;
          found += 1;
          const isFolder = !/\.[a-z]+$/.test(from);
          assert.ok(tested(isFolder ? `${from}/any` : from).includes(crate), `${relative(root, file)} reads ${from}, so scripts/checks.mjs has to know`);
        }
      }
    }
  }
  assert.ok(found >= 6, `only found ${found}`);
});
