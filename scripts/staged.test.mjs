import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { some, watched, whatIsnt, whatsStaged } from './staged.mjs';

function repository(t) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-staged-'));
  t.after(() => rmSync(folder, { recursive: true }));
  const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1' };
  for (const name of ['GIT_COMMON_DIR', 'GIT_DIR', 'GIT_INDEX_FILE', 'GIT_PREFIX', 'GIT_WORK_TREE']) delete env[name];
  const git = (...args) => execFileSync('git', ['-c', 'user.name=a', '-c', 'user.email=a@example.com', ...args], { cwd: folder, env });
  const write = (name, text) => writeFileSync(join(folder, name), text);
  git('init', '-q');
  write('.gitignore', 'target\n');
  write('kept', 'one');
  write('old name', 'one');
  git('add', '-A');
  git('commit', '-qm', 'first');
  return { folder, git, write };
}

test("what isn't staged is named, also when the same file has something that is", (t) => {
  const { folder, git, write } = repository(t);
  assert.deepEqual([whatsStaged(folder), whatIsnt(folder)], [[], []]);

  renameSync(join(folder, 'old name'), join(folder, 'naïve "name"'));
  write('kept', 'two');
  write('target', 'built');
  assert.deepEqual(whatIsnt(folder).sort(), ['kept', 'naïve "name"', 'old name']);

  git('add', '-A');
  assert.deepEqual(whatsStaged(folder).sort(), ['kept', 'naïve "name"', 'old name']);
  assert.deepEqual(whatIsnt(folder), []);

  write('kept', 'three');
  assert.deepEqual(whatIsnt(folder), ['kept']);
});

test('an edit is noticed, also one that was undone, a new file and one that went', (t) => {
  const { folder, git, write } = repository(t);
  const edited = watched(folder);
  readFileSync(join(folder, 'kept'));
  git('status');
  write('target', 'built');
  assert.deepEqual(edited(), []);

  write('kept', 'two');
  write('kept', 'one');
  write('new', '');
  rmSync(join(folder, 'old name'));
  assert.deepEqual(edited().sort(), ['kept', 'new', 'old name']);
});

test("a change that's no longer staged is noticed", (t) => {
  const { folder, git, write } = repository(t);
  write('kept', 'two');
  git('add', 'kept');
  const edited = watched(folder);
  assert.deepEqual(edited(), []);
  git('reset', '-q', 'kept');
  assert.deepEqual(edited(), ['kept']);
});

test('only the first ten are listed', () => {
  const names = Array.from({ length: 12 }, (_, at) => String(at));
  assert.equal(some(names).split('\n').at(-1), '  and 2 more');
  assert.equal(some(['one']), '  one');
});
