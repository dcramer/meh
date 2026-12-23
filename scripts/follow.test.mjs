import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, test } from 'node:test';

const author = { GIT_AUTHOR_NAME: 'a', GIT_AUTHOR_EMAIL: 'a@example.com', GIT_COMMITTER_NAME: 'a', GIT_COMMITTER_EMAIL: 'a@example.com' };
let folder;
let repo;
const env = () => ({ PATH: process.env.PATH, HOME: folder, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null', ...author });
const git = (...asked) => execFileSync('git', asked, { cwd: repo, env: env(), encoding: 'utf8' }).trim();
const program = (path, does) => writeFile(path, `#!/bin/sh\n${does}\n`, { mode: 0o755 });
const follows = async (runs) => {
  await program(join(folder, 'runs'), runs);
  const { status, stdout, stderr } = spawnSync('sh', [join(repo, 'scripts/follow.sh')], { env: env(), encoding: 'utf8' });
  assert.equal(status, 0, stderr);
  return [stdout.trim(), stderr.trim()];
};

before(async () => {
  folder = await mkdtemp(join(tmpdir(), 'meh-follow-'));
  repo = join(folder, 'repo');
  for (const at of ['repo/scripts', '.local/bin']) await mkdir(join(folder, at), { recursive: true });
  for (const name of ['follow', 'mehd-here', 'version']) await copyFile(resolve(import.meta.dirname, `${name}.sh`), join(repo, `scripts/${name}.sh`));
  await program(join(repo, 'scripts/give.sh'), `[ "$*" = --runs ] && exec '${folder}/runs'`);
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.1.0"\n');
  git('init', '-q', '-b', 'main');
  git('add', '-A');
  for (const nth of ['one', 'two', 'three']) git('commit', '-q', '--allow-empty', '-m', nth);
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
});
after(() => rm(folder, { recursive: true }));

test('only a main that is newer than what a gateway on Dev runs goes to its devices', async () => {
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', ''], 'nothing is installed here');
  await mkdir(join(folder, '.meh'));
  await writeFile(join(folder, '.meh/meh.json'), '{}');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', "couldn't find a mehd here to ask what your gateway runs, so your devices keep the mehd they have"]);
  await program(join(folder, '.local/bin/mehd'), '');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['3', '']);
  assert.deepEqual(await follows('echo linux-x64 dev 3'), ['', '']);
  assert.deepEqual(await follows('echo linux-x64 dev 4'), ['', '']);
  for (const channel of ['stable', 'nightly']) assert.deepEqual(await follows(`echo linux-x64 ${channel} 2`), ['', '']);
  assert.deepEqual(await follows('echo no >&2; exit 4'), ['', "couldn't ask your gateway what it runs, so your devices keep the mehd they have"]);
});

test('a branch or a change goes nowhere, and says so', async () => {
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.1.0"\n\n');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', 'you changed something here, so your devices keep the mehd they have']);
  git('commit', '-qam', 'four');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', "this isn't what's on main, so your devices keep the mehd they have"]);
});
