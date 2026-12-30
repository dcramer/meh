import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { appendFile, copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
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

test('where the running mehd was deleted, one is put back, and all devices get the new one', async () => {
  const [here, back] = [join(repo, 'scripts/mehd-here.sh'), join(folder, 'back')];
  const why = 'the mehd that runs here was deleted from /a cache';
  const real = await readFile(here);
  await writeFile(here, `[ -e '${back}' ] || { [ -n "\${1:-}" ] || { echo '${why}' >&2; exit 3; }; cp "$1" '${back}'; }\n`);
  await program(join(repo, 'scripts/kind.sh'), 'echo linux-x64');
  await program(join(repo, 'scripts/mehd.sh'), 'echo building; touch "$1/mehd-$2"');
  await program(join(repo, 'scripts/give.sh'), `[ "$1" = --runs ] && [ -f "$2/mehd-linux-x64" ] && exec '${folder}/runs'`);
  git('add', '-A');
  git('commit', '-qm', 'four');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', "this isn't what's on main, so your devices keep the mehd they have"]);
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const gets = async (runs) => {
    const [stdout, stderr] = await follows(runs);
    const isBack = await rm(back).then(() => true, () => false);
    return [stdout, stderr.replace(`${why}, so this puts one back first\nbuilding`, 'BUILT').trim(), isBack];
  };
  assert.deepEqual(await gets('echo linux-x64 dev 2'), ['4', 'BUILT', true]);
  assert.deepEqual(await gets('echo linux-x64 dev 4'), ['4', 'BUILT', true], "this one couldn't take it yet");
  assert.deepEqual(await gets('echo linux-x64 dev 5'), ['', 'BUILT\nyour gateway runs build 5, which is newer than this checkout, so your devices keep the mehd they have', false]);
  assert.deepEqual(await gets('echo linux-x64 stable 2'), ['', "BUILT\nyour gateway isn't on Dev, so your devices keep the mehd they have", false]);
  assert.deepEqual(await gets('exit 4'), ['', "BUILT\ncouldn't ask your gateway what it runs, so your devices keep the mehd they have", false]);
  await writeFile(here, real);
  await program(join(repo, 'scripts/give.sh'), `[ "$*" = --runs ] && exec '${folder}/runs'`);
  git('add', '-A');
  git('commit', '-qm', 'five');
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
});

test('a branch or a change goes nowhere, and says so', async () => {
  await appendFile(join(repo, 'scripts/give.sh'), '\n');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', 'you changed something here, so your devices keep the mehd they have']);
  git('commit', '-qam', 'six');
  assert.deepEqual(await follows('echo linux-x64 dev 2'), ['', "this isn't what's on main, so your devices keep the mehd they have"]);
});
