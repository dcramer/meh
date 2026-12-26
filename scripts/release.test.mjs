import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import timers from 'node:timers/promises';
import { PARTS, sumOf, sumsIn, write } from './verify/record.mjs';
import { site } from './verify/site.mjs';

const github = `#!/usr/bin/env node
const fs = require('node:fs');
const [verb, ...args] = process.argv.slice(2);
const field = (name) => args.find((arg) => arg.startsWith(name + '=')).slice(name.length + 1);
const path = args.find((arg) => arg.startsWith('repos/')).split('/releases')[1];
const save = (draft) => fs.writeFileSync('draft', JSON.stringify(draft));
const draft = JSON.parse(fs.readFileSync('draft'));
let result;
if (verb !== 'api') process.exit(1);
if (path === '/latest') result = { tag_name: process.env.LATEST || 'v0.4.0' };
else if (path.startsWith('?')) result = [[draft]];
else if (args.includes('DELETE')) {
  if (path === '/' + draft.id) save({});
  else if (path.startsWith('/assets/')) save({ ...draft, assets: draft.assets.filter(({ id }) => path !== '/assets/' + id) });
  else process.exit(1);
} else if (!path) {
  if (draft.id || field('draft') !== 'true') process.exit(1);
  result = { id: Number(process.env.ID), draft: true, tag_name: field('tag_name'), target_commitish: field('target_commitish'), assets: [], body: fs.readFileSync(field('body').slice(1), 'utf8') };
  save(result);
} else if (path === '/' + draft.id) result = draft;
else process.exit(1);
if (result) console.log(JSON.stringify(result));
`;

const uploads = `import { readFileSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
globalThis.fetch = async (url, { body }) => {
  const draft = JSON.parse(readFileSync('draft'));
  if (!url.startsWith('https://uploads.github.com/repos/test/meh/releases/' + draft.id + '/assets?')) throw Error(url);
  const name = new URL(url).searchParams.get('name');
  if (draft.assets.some((asset) => asset.name === name)) throw Error('uploaded twice');
  const digest = 'sha256:' + createHash('sha256').update(Buffer.from(await body.arrayBuffer())).digest('hex');
  draft.assets.push({ name, digest });
  writeFileSync('draft', JSON.stringify(draft));
  if (process.env.STOP === name) throw Error('lost response');
  return { ok: true };
};
`;

test('the button fills only its own draft, through interruptions, with the notice last', (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'meh-button-'));
  t.after(() => rmSync(repo, { recursive: true }));
  const at = (name) => join(repo, name);
  const git = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' }).trim();
  const draft = () => JSON.parse(readFileSync(at('draft')));
  const save = (item) => writeFileSync(at('draft'), JSON.stringify(item));
  const notes = 'What changed\n$(exit 1)\n';
  const files = at('signed');
  for (const name of ['from-main.sh', 'version.sh']) cpSync(join(import.meta.dirname, name), at(`scripts/${name}`));
  writeFileSync(at('scripts/notice.txt'), 'version latest\n');
  git('init', '-q', '-b', 'main');
  git('add', 'scripts');
  git('commit', '-qm', 'release');
  const last = git('rev-parse', 'HEAD');
  git('tag', 'v0.4.0');
  git('commit', '--allow-empty', '-qm', 'new');
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const commit = git('rev-parse', 'HEAD');
  writeFileSync(at('gh'), github, { mode: 0o755 });
  writeFileSync(at('upload.mjs'), uploads);
  writeFileSync(at('notes'), notes);
  const ask = (step, env = {}, why) => {
    writeFileSync(at('output'), '');
    const { status, stderr } = spawnSync(process.execPath, ['--import', at('upload.mjs'), join(import.meta.dirname, 'release.mjs'), step, step === 'draft' ? at('notes') : files], {
      cwd: repo, encoding: 'utf8',
      env: { PATH: `${repo}:${process.env.PATH}`, GITHUB_REPOSITORY: 'test/meh', GITHUB_OUTPUT: at('output'), GITHUB_STEP_SUMMARY: at('output'), ...env },
    });
    if (why) {
      assert.notEqual(status, 0);
      assert.match(stderr, why);
    } else assert.equal(status, 0, stderr);
    return readFileSync(at('output'), 'utf8');
  };
  save({ id: 1, draft: true, tag_name: 'v0.4.1', assets: [] });
  assert.equal(ask('look'), `commit=${commit}\nversion=0.5.0\nsince=v0.4.0\n`);
  writeFileSync(at('scripts/notice.txt'), 'version 0.4.0\n');
  ask('look', {}, /holds everybody/);
  writeFileSync(at('scripts/notice.txt'), 'version latest\n');
  ask('look', { COMMIT: last }, /after v0.4.0/);
  ask('look', { VERSION: '0.3.9' }, /after v0.4.0/);
  ask('look', { VERSION: '0.5.0\nid=7' }, /Use a version/);
  ask('look', { LATEST: 'v0.4.1' }, /no tag/);
  git('tag', 'v0.4.1');
  ask('look', { LATEST: 'v0.4.1' }, /no newer commit/);
  git('tag', '-d', 'v0.4.1');
  git('tag', 'v0.5.0', last);
  ask('look', { VERSION: '0.5.0' }, /taken/);
  git('tag', '-d', 'v0.5.0');
  const chosen = { VERSION: '0.4.1', COMMIT: commit, SINCE: 'v0.4.0' };
  assert.match(ask('look', chosen), /version=0.4.1/);
  ask('draft', { ...chosen, ID: '2' });
  assert.equal(draft().body, notes);
  assert.deepEqual(draft().assets, []);
  mkdirSync(files);
  const build = (id) => writeFileSync(join(files, 'build'), `0.4.1 ${commit}\n${id} v0.4.0\n`);
  build(2);
  for (const file of ['install', 'notice', 'release.txt']) writeFileSync(join(files, file), file);
  mkdirSync(`${files}.verified`);
  for (const part of Object.values(PARTS)) write(`${files}.verified`, { sums: sumsIn(files), commit, previous: '0.4.0' }, part);
  ask('draft', { ...chosen, ID: '3' });
  ask('ready', {}, /Command failed/);
  assert.deepEqual(draft().assets, []);
  build(3);
  ask('ready', { LATEST: 'v0.4.2' }, /latest release changed/);
  save({ ...draft(), assets: [{ state: 'starter', name: 'install', id: 7 }] });
  ask('ready', { STOP: 'install' }, /lost response/);
  ask('look', {}, /draft has files/);
  ask('draft', chosen, /draft has files/);
  const partial = draft();
  save({ ...partial, assets: [{ name: 'install', digest: 'wrong' }] });
  ask('ready', {}, /different install/);
  save(partial);
  ask('ready', { STOP: 'release.txt' }, /lost response/);
  assert.deepEqual(draft().assets.map(({ name }) => name), ['install', 'release.txt']);
  ask('ready', { STOP: 'notice' }, /lost response/);
  assert.match(ask('ready'), /Windows, and Linux on ARM/);
  assert.deepEqual(draft().assets.map(({ name }) => name), ['install', 'release.txt', 'notice']);
  save({ ...draft(), draft: false });
  ask('ready', {}, /original draft/);
});

test('an update uses the signed bytes for the previous version from release-notice history', (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'meh-history-'));
  t.after(() => rmSync(repo, { recursive: true }));
  const git = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', ...args], { cwd: repo });
  git('init', '-q', '-b', 'release-notice');
  const previous = 'meh notice 1\nversion 0.4.0\nbuild 2476\nsigned first\n';
  for (const body of [previous, 'meh notice 2\nversion 0.5.0\nbuild 2500\nsigned second\n']) {
    writeFileSync(join(repo, 'notice'), body);
    git('add', 'notice');
    git('commit', '-qm', 'notice');
  }
  git('update-ref', 'refs/remotes/origin/release-notice', 'HEAD');
  const find = (version) => spawnSync(join(import.meta.dirname, 'verify/previous.sh'), [version, 'found'], { cwd: repo, encoding: 'utf8' });
  assert.equal(find('0.4.0').status, 0);
  assert.equal(readFileSync(join(repo, 'found'), 'utf8'), previous);
  assert.match(find('0.3.0').stderr, /never offered/);
});

test('a second cache can still have the old notice during the site check', async (t) => {
  const notice = new URL('./notice.txt', import.meta.url);
  const sums = { notice: sumOf(notice) };
  const answers = ['old notice', readFileSync(notice)];
  const deadline = new AbortController().signal;
  t.mock.method(AbortSignal, 'timeout', () => deadline);
  const wait = t.mock.method(timers, 'setTimeout', async (_, __, { signal }) => assert.equal(signal, deadline));
  t.mock.method(globalThis, 'fetch', async (url, { signal }) => {
    assert.equal(signal, deadline);
    if (url.endsWith('/install')) return new Response('wrong installer');
    assert.ok(answers.length);
    return new Response(answers.shift());
  });
  const check = (_, run) => run();
  await assert.rejects(site({ check, release: { version: '0.5.0' }, notice, sums, until: Date.now() / 1000 + 60 }), /install isn't the install command/);
  assert.equal(wait.mock.callCount(), 1);
});
