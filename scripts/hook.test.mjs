import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const packages = resolve(root, 'web/conversation/node_modules');
const npm = fs.mkdtempSync(join(tmpdir(), 'meh-hook-npm-'));
fs.writeFileSync(join(npm, 'npm'), `#!/bin/sh\nln -s '${packages}' "$2/node_modules"\n`, { mode: 0o755 });
test.after(() => fs.rmSync(npm, { recursive: true }));
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')));
env.PATH = `${npm}:${env.PATH}`;

function repository(context) {
  const folder = fs.mkdtempSync(join(tmpdir(), 'meh-hook-'));
  context.after(() => fs.rmSync(folder, { recursive: true }));
  const git = (...args) => execFileSync('git', args, { cwd: folder, env, encoding: 'utf8' });
  const write = (file, text) => {
    fs.mkdirSync(join(folder, file, '..'), { recursive: true });
    fs.writeFileSync(join(folder, file), text);
  };
  for (const file of ['.githooks', 'rules', 'sgconfig.yml', 'rust-toolchain.toml', 'scripts/packages.sh', 'scripts/packages-to-install.mjs', 'web/conversation/package-lock.json']) {
    fs.cpSync(join(root, file), join(folder, file), { recursive: true });
  }
  write('Cargo.toml', '[package]\nname = "tried"\nedition = "2024"\n');
  write('.gitignore', 'node_modules\n');
  write('src/lib.rs', 'pub fn one() {}\n');
  write('src/other.rs', 'pub fn two() {}\n');
  fs.symlinkSync(packages, join(folder, 'web/conversation/node_modules'));
  git('init', '--quiet');
  for (const [name, value] of [['user.name', 'Test'], ['user.email', 'test@example.com'], ['commit.gpgSign', 'false'], ['core.hooksPath', '.githooks']]) {
    git('config', name, value);
  }
  git('add', '.');
  const commit = (...args) => spawnSync('git', ['commit', '--quiet', '-m', 'Try it', ...args], { cwd: folder, env, encoding: 'utf8' });
  assert.equal(commit().status, 0);
  return { folder, git, write, commit };
}

test('a comment or bad format stops a commit, and says which', (context) => {
  const { git, write, commit } = repository(context);
  write('src/lib.rs', '// why\npub fn one() {}\n');
  git('add', '.');
  const commented = commit();
  assert.equal(commented.status, 1);
  assert.match(commented.stderr, /What to fix: comments$/m);

  write('src/lib.rs', 'pub fn one(){}\n');
  git('add', '.');
  const untidy = commit();
  assert.equal(untidy.status, 1);
  assert.match(untidy.stderr, /What to fix: format$/m);
});

test('only what is being committed counts', (context) => {
  const { git, write, commit } = repository(context);
  write('src/lib.rs', 'pub fn three() {}\n');
  write('src/other.rs', '// not mine\npub fn two(){}\n');
  git('add', '.');
  assert.equal(commit('--', 'src/lib.rs').status, 0);

  write('src/other.rs', 'pub fn two() {}\n');
  assert.equal(commit().status, 1);
});

test('a worktree without packages gets them, and is checked', (context) => {
  const { folder, git } = repository(context);
  git('worktree', 'add', '--quiet', 'tree');
  const tree = join(folder, 'tree');
  fs.writeFileSync(join(tree, 'src/lib.rs'), '// why\npub fn one() {}\n');
  const commit = spawnSync('git', ['commit', '--quiet', '-am', 'Try it'], { cwd: tree, env, encoding: 'utf8' });
  assert.equal(commit.status, 1);
  assert.match(commit.stderr, /What to fix: comments$/m);
  assert.ok(fs.existsSync(join(tree, 'web/conversation/node_modules')));
});
