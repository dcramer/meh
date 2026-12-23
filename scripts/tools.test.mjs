import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { test } from 'node:test';

const read = (path) => readFileSync(resolve(import.meta.dirname, '..', path), 'utf8');
const lockedAt = (tool) => read('mise.lock').match(new RegExp(`^\\[\\[tools\\.${tool}\\]\\]\\nversion = "(.*)"`, 'm'))?.[1];

test('mise.lock has the versions that the version files say', () => {
  assert.equal(lockedAt('node'), read('.node-version').trim());
  assert.equal(lockedAt('rust'), read('rust-toolchain.toml').match(/^channel = "(.*)"/m)[1]);
});

test("there's a checksum of the oldest mise that works, for each computer", () => {
  const [, version] = read('mise.toml').match(/^min_version = "(.*)"/m);
  const files = read('scripts/mise.sums').trim().split('\n').map((line) => line.split('  ')[1]);
  const wanted = ['linux-arm64', 'linux-x64', 'macos-arm64', 'macos-x64'].map((system) => `mise-v${version}-${system}.tar.gz`);
  assert.deepEqual(files, wanted);
});
