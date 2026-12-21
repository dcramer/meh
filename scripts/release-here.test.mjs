import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createPublicKey, verify } from 'node:crypto';
import { once } from 'node:events';
import { cp, mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { text } from 'node:stream/consumers';
import { after, before, test } from 'node:test';
import { NEEDED, sumsIn, write } from './verify/record.mjs';

const SCRIPTS = ['release-here', 'release', 'in-ubuntu', 'built-in', 'version', 'install', 'mac-identity', 'bootstrap'];
const DOWNLOADS = ['mehd-linux-x64', 'mehd-linux-arm64', 'mehd-darwin-x64', 'mehd-darwin-arm64', 'meh-mac-arm64.dmg', 'meh-mac-x64.dmg', 'meh-windows-x64.exe', 'meh-linux-x64.tar.gz', 'meh-linux-arm64.tar.gz'];
let folder, repo, built, key, keys;

const git = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' }).trim();
const makeKey = (name) => {
  const at = join(folder, name);
  execFileSync('openssl', ['ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', at]);
  return [at, execFileSync(resolve(import.meta.dirname, 'release.sh'), ['--public', at], { encoding: 'utf8' })];
};
const program = (name, does) => writeFile(join(folder, 'bin', name), `#!/bin/sh\necho "${name} $*" >> '${folder}/calls'\n${does}\n`, { mode: 0o755 });
const release = (...asked) => releaseTyping('', ...asked);
const releaseTyping = async (typed, ...asked) => {
  await writeFile(join(folder, 'calls'), '');
  const running = spawn(join(repo, 'scripts/release-here.sh'), asked, {
    detached: true,
    env: {
      PATH: `${folder}/bin:${process.env.PATH}`,
      HOME: folder,
      GIT_CONFIG_NOSYSTEM: '1',
      MEH_SENTRY_DSN: 'none',
      MEH_GITHUB_APP: 'none',
      MEH_SENTRY_APP: 'none',
      MEH_RELEASE_KEYS: keys,
    },
  });
  running.stdin.on('error', () => {}).end(typed);
  const [stdout, stderr, [status]] = await Promise.all([text(running.stdout), text(running.stderr), once(running, 'close')]);
  return { status, stdout, stderr, calls: await readFile(join(folder, 'calls'), 'utf8') };
};
const refuses = async (asked, why) => {
  const { status, stderr, calls } = await release(...asked);
  assert.equal(status, 1);
  assert.match(stderr, why);
  assert.doesNotMatch(calls, /release create|docker run/);
};

before(async () => {
  folder = await mkdtemp(join(tmpdir(), 'meh-release-here-'));
  repo = join(folder, 'repo');
  built = join(folder, 'built');
  for (const each of ['bin', 'repo/scripts', 'built']) await mkdir(join(folder, each), { recursive: true });
  for (const name of SCRIPTS) await cp(resolve(import.meta.dirname, `${name}.sh`), join(repo, `scripts/${name}.sh`));
  await cp(resolve(import.meta.dirname, 'verify/record.mjs'), join(repo, 'scripts/verify/record.mjs'));
  await cp(resolve(import.meta.dirname, 'release-image'), join(repo, 'scripts/release-image'), { recursive: true });
  for (const name of ['.node-version', 'agents/node.sums', 'rust-toolchain.toml']) await cp(resolve(import.meta.dirname, '..', name), join(repo, name));
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\n');
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.1.0"\n');
  await writeFile(join(repo, '.gitignore'), '/target\n');
  await program('uname', 'case "$1" in -s) echo Linux ;; *) echo x86_64 ;; esac');
  await program('docker', '[ "$1" != build ] || cat > /dev/null');
  await program('gh', `for each; do case "$each" in */install) [ -e "$(dirname "$each")/key.pem" ] || echo 'the key is gone' >> '${folder}/calls' ;; esac; done; [ "$2" != view ]`);
  const [first, spare] = [makeKey('first.pem'), makeKey('spare.pem')];
  key = first[0];
  keys = `${first[1]} ${spare[1]}`;
  git('init', '-q', '-b', 'main');
  git('add', '-A');
  git('commit', '-qm', 'one');
  execFileSync('git', ['init', '-q', '--bare', join(folder, 'origin')]);
  git('remote', 'add', 'origin', join(folder, 'origin'));
  for (const name of DOWNLOADS) await writeFile(join(built, name), name);
});
after(() => rm(folder, { recursive: true }));

test('apps are only built around the mehds that a Mac signed at the same commit', async () => {
  await refuses(['mac', built], /needs a Mac/);
  await refuses(['apps', built], /no finished Mac build/);
  await writeFile(join(built, 'build'), '0.1.0-dev.1+0000000 another\n');
  await refuses(['apps', built], /is of 0\.1\.0-dev\.1\+0000000 another, but this is 0\.1\.0-dev\.1\+/);
  await writeFile(join(built, 'build'), `0.1.0-dev.1+${git('rev-parse', '--short=7', 'HEAD')} ${git('rev-parse', 'HEAD')}\n`);
  const { status, stderr, calls } = await release('apps', built);
  assert.equal(status, 0, stderr);
  assert.equal((await stat(join(built, 'mehd-linux-x64'))).mode & 0o777, 0o755, 'a copy can lose what makes it a program');
  assert.match(calls, /docker run .*meh-release:22\.04 scripts\/package\.sh \/out\/mehd-linux-x64 \/out\n/);
  assert.match(calls, /docker run .*meh-release:24\.04 scripts\/package\.sh --windows \/out\/mehd-linux-x64 \/out\n/);
});

test('only a pushed tag with everything people download becomes a draft', async () => {
  await refuses(['draft', built, key], /a release is the commit with the tag v0\.1\.0/);
  git('tag', 'v0.1.0');
  await refuses(['draft', built, key], /release-notes\/0\.1\.0\.md has to say what's new/);
  git('tag', '-d', 'v0.1.0');
  await mkdir(join(repo, 'release-notes'));
  await writeFile(join(repo, 'release-notes/0.1.0.md'), 'The first one.\n');
  git('add', '-A');
  git('commit', '-qm', 'notes');
  git('tag', 'v0.1.0');
  await refuses(['draft', built, key], /but this is 0\.1\.0 /);
  await writeFile(join(built, 'build'), `0.1.0 ${git('rev-parse', 'HEAD')}\n`);
  await refuses(['draft', built, key], /git push origin v0\.1\.0/);
  git('push', '-q', 'origin', 'v0.1.0');
  for (const name of ['meh-windows-x64.exe', 'meh-linux-arm64.tar.gz']) {
    await rm(join(built, name));
    await refuses(['draft', built, key], new RegExp(`no .*${name}`));
    await writeFile(join(built, name), name);
  }
  const tagAgain = async () => {
    git('tag', '-f', 'v0.1.0');
    git('push', '-qf', 'origin', 'v0.1.0');
    await writeFile(join(built, 'build'), `0.1.0 ${git('rev-parse', 'HEAD')}\n`);
  };
  await writeFile(join(repo, 'scripts/notice.txt'), 'version 0.0.9\n');
  git('commit', '-qam', 'hold');
  await tagAgain();
  await refuses(['draft', built, key], /holds everybody at another version/);
  git('reset', '-q', '--hard', 'HEAD~1');
  await tagAgain();
  await refuses(['draft', built, makeKey('another.pem')[0]], /belongs to none of these/);
  const { status, stderr, calls } = await release('draft', built, key);
  assert.equal(status, 0, stderr);
  const [, files] = calls.match(/gh release create v0\.1\.0 --verify-tag --draft (.*)/);
  for (const name of [...DOWNLOADS, 'release.txt', 'release.txt.sig', 'install']) assert.ok(files.includes(`/${name}`), name);
  assert.doesNotMatch(files, /\/(build|notice)( |$)/);
  assert.match(await readFile(join(built, 'notice'), 'utf8'), /^version 0\.1\.0$/m, 'trying an update before publishing needs it');
  assert.match(files, /--notes-file release-notes\/0\.1\.0\.md /);
  assert.match(calls, /the key is gone/);
  await program('gh', 'exit 0');
  await refuses(['draft', built, key], /already has a release or a draft of 0\.1\.0/);
});

test('only what was verified and published goes on the site, and without the key', async () => {
  const on = join(repo, 'web/site/public/releases/notice');
  const signed = await readFile(join(built, 'notice'), 'utf8');
  const cargo = join(repo, 'Cargo.toml');
  const text = join(repo, 'scripts/notice.txt');
  await writeFile(text, 'version latest\nagent codex 0.200.3\n');
  await refuses(['offer', built], /says something else by now/);
  await writeFile(text, 'version latest\n');
  const published = join(folder, 'published');
  await mkdir(published);
  await writeFile(join(published, 'release.txt'), 'mehd 0.1.0\n');
  await cp(join(built, 'notice'), join(published, 'notice'));
  const says = (latest) => program('gh', `case "$*" in *download*) cp '${published}/release.txt' "$7/" ;; *tagName*) echo ${latest} ;; *) echo false ;; esac`);
  await says('v0.0.9');
  await refuses(['offer', built], /latest release is v0\.0\.9/);
  await says('v0.1.0');
  await refuses(['offer', built], /nobody verified it/);
  const checks = Object.fromEntries(NEEDED.map((scenario) => [scenario, [{ name: 'it works', outcome: 'passed' }]]));
  const verified = (more, sums = sumsIn(published)) => write(`${built}.verified`, { sums, checks: { ...checks, ...more } });
  await mkdir(`${built}.verified`);
  verified({}, { ...sumsIn(published), 'release.txt': 'another' });
  await refuses(['offer', built], /isn't what was verified/);
  verified({ app: [{ name: 'it opens', outcome: 'blocked' }] });
  await refuses(['offer', built], /app: it opens \(blocked\)/);
  verified({ update: undefined });
  await refuses(['offer', built], /update never ran/);
  verified({});
  git('push', '-q', 'origin', `${git('commit-tree', '-p', 'HEAD', '-m', 'theirs', 'HEAD^{tree}')}:refs/heads/main`);
  await refuses(['offer', built], /isn't on top of main/);
  git('push', '-qf', 'origin', 'HEAD:main');
  await refuses(['offer', built], /says 0\.1\.0\. It needs a version after/);
  await writeFile(cargo, '[workspace.package]\nversion = "0.1.1"\n');
  const { status, stderr } = await release('offer', built);
  assert.equal(status, 0, stderr);
  assert.equal(await readFile(on, 'utf8'), signed);
  await refuses(['offer', built], /has a newer notice/);
  await rm(on);
});

test('the notice offers only what is published, and asks for the passphrase of its key once', async () => {
  const locked = join(folder, 'locked.pem');
  execFileSync('openssl', ['ec', '-in', key, '-aes256', '-passout', 'pass:only you know', '-out', locked], { stdio: 'ignore' });
  const signed = join(repo, 'web/site/public/releases/notice');
  await program('gh', `case "$*" in *tagName*) echo v0.2.0 ;; *'view v0.2.0 '*) echo false ;; *) echo true ;; esac`);
  await refuses(['notice', makeKey('stranger.pem')[0]], /belongs to none of these/);
  await refuses(['notice', locked], /couldn't read the key/);
  await writeFile(join(repo, 'scripts/notice.txt'), 'version 0.3.0\n');
  await refuses(['notice', key], /0\.3\.0 isn't published/);
  await assert.rejects(readFile(signed), { code: 'ENOENT' });
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\nagent codex 0.200.3\n');
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.2.0"\n');
  await refuses(['notice', key], /says 0\.2\.0\. It needs a version after/);
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.2.1"\n');
  const { status, stdout, stderr } = await releaseTyping('only you know\n', 'notice', locked);
  assert.equal(status, 0, stderr);
  assert.match(stdout, /offers 0\.2\.0/);
  const [, says, signature] = (await readFile(signed, 'utf8')).match(/^(meh notice \d+\nversion 0\.2\.0\nagent codex 0\.200\.3\n)signed (.+)\n$/);
  assert.ok(verify('sha256', Buffer.from(says), createPublicKey(await readFile(key)), Buffer.from(signature, 'base64')));
});
