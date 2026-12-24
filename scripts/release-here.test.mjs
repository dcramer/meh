import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createPublicKey, verify } from 'node:crypto';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { cp, mkdir, mkdtemp, open, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { text } from 'node:stream/consumers';
import { after, before, test } from 'node:test';
import { PARTS, sumsIn, write } from './verify/record.mjs';

const SCRIPTS = ['release-here', 'release', 'set', 'in-ubuntu', 'built-in', 'keys', 'version', 'install', 'mac-identity', 'bootstrap'];
const DOWNLOADS = ['mehd-linux-x64', 'mehd-linux-arm64', 'mehd-darwin-x64', 'mehd-darwin-arm64', 'meh-mac-arm64.dmg', 'meh-mac-x64.dmg', 'meh-windows-x64.exe', 'meh-linux-x64.tar.gz', 'meh-linux-arm64.tar.gz'];
let folder, repo, built, key, keys;

const git = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' }).trim();
const makeKey = (name) => {
  const at = join(folder, name);
  execFileSync('openssl', ['ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', at]);
  return [readFileSync(at, 'utf8'), execFileSync(resolve(import.meta.dirname, 'release.sh'), ['--public', at], { encoding: 'utf8' })];
};
const program = (name, does) => writeFile(join(folder, 'bin', name), `#!/bin/sh\necho "${name} $*" >> '${folder}/calls'\n${does}\n`, { mode: 0o755 });
const releaseWith = async (secret, asked, more = {}, typed = '') => {
  await writeFile(join(folder, 'calls'), '');
  await writeFile(join(folder, 'typed'), typed);
  const types = await open(join(folder, 'typed'));
  const running = spawn(join(repo, 'scripts/release-here.sh'), asked, {
    detached: true,
    stdio: [types.fd, 'pipe', 'pipe'],
    env: {
      PATH: `${folder}/bin:${process.env.PATH}`,
      HOME: folder,
      GIT_CONFIG_NOSYSTEM: '1',
      MEH_SENTRY_DSN: 'none',
      MEH_GITHUB_APP: 'none',
      MEH_SENTRY_APP: 'none',
      MEH_RELEASE_KEYS: keys,
      MEH_RELEASE_KEY: secret,
      ...more,
    },
  });
  const [stdout, stderr, [status]] = await Promise.all([text(running.stdout), text(running.stderr), once(running, 'close')]);
  await types.close();
  return { status, stdout, stderr, calls: await readFile(join(folder, 'calls'), 'utf8') };
};
const release = (...asked) => releaseWith(key, asked);
const refusesWith = async (secret, asked, why) => {
  const { status, stderr, calls } = await releaseWith(secret, asked);
  assert.equal(status, 1);
  assert.match(stderr, why);
  assert.doesNotMatch(calls, /release create|docker run/);
};
const refuses = (asked, why) => refusesWith(key, asked, why);

before(async () => {
  folder = await mkdtemp(join(tmpdir(), 'meh-release-here-'));
  repo = join(folder, 'repo');
  built = join(folder, 'built');
  for (const each of ['bin', 'repo/scripts', 'built']) await mkdir(join(folder, each), { recursive: true });
  for (const name of SCRIPTS) await cp(resolve(import.meta.dirname, `${name}.sh`), join(repo, `scripts/${name}.sh`));
  for (const name of ['record.mjs', 'may-offer.mjs', 'site.mjs', 'previous.sh', 'pictures.mjs', 'frame.mjs']) await cp(resolve(import.meta.dirname, 'verify', name), join(repo, 'scripts/verify', name));
  await cp(resolve(import.meta.dirname, 'look/png.mjs'), join(repo, 'scripts/look/png.mjs'));
  await cp(resolve(import.meta.dirname, '../web/site/package.json'), join(repo, 'web/site/package.json'));
  await cp(resolve(import.meta.dirname, 'release-image'), join(repo, 'scripts/release-image'), { recursive: true });
  for (const name of ['.node-version', 'agents/node.sums', 'rust-toolchain.toml']) await cp(resolve(import.meta.dirname, '..', name), join(repo, name));
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\n');
  await writeFile(join(repo, 'scripts/nightly-keys.txt'), 'one\ntwo\n');
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.1.0"\n');
  await writeFile(join(repo, '.gitignore'), '/target\n');
  await program('uname', 'case "$1" in -s) echo Linux ;; *) echo x86_64 ;; esac');
  await program('docker', '[ "$1" != build ] || cat > /dev/null');
  await program('gh', `for each; do case "$each" in */install) [ -e "$(dirname "$each")/key.pem" ] || echo 'the key is gone' >> '${folder}/calls' ;; esac; done; [ "$2" != view ]`);
  const [first, spare] = [makeKey('first.pem'), makeKey('spare.pem')];
  key = first[0];
  keys = `${first[1]} ${spare[1]}`;
  await writeFile(join(repo, 'scripts/verify/verify.sh'), `#!/bin/sh\necho "verify $*" >> '${folder}/calls'\n`, { mode: 0o755 });
  git('init', '-q', '-b', 'main');
  git('config', 'user.name', 'T');
  git('config', 'user.email', 't@example.com');
  git('add', '-A');
  git('commit', '-qm', 'one');
  execFileSync('git', ['init', '-q', '--bare', join(folder, 'origin')]);
  git('remote', 'add', 'origin', join(folder, 'origin'));
  for (const name of DOWNLOADS) await writeFile(join(built, name), name);
});
after(() => rm(folder, { recursive: true }));

test('apps are only built around the mehds that a Mac signed at the same commit', async () => {
  await refuses(['mac', built], /needs a Mac/);
  await refuses(['apps', built], /no finished build/);
  await writeFile(join(built, 'build'), '0.1.0-dev.1+0000000 another\n');
  await refuses(['apps', built], /is of 0\.1\.0-dev\.1\+0000000 another, but this is 0\.1\.0-dev\.1\+/);
  await writeFile(join(built, 'build'), `0.1.0-dev.1+${git('rev-parse', '--short=7', 'HEAD')} ${git('rev-parse', 'HEAD')}\n`);
  await refuses(['apps', built], /has the Linux app for x64 already/);
  await rm(join(built, 'meh-linux-x64.tar.gz'));
  const { status, stderr, calls } = await release('apps', built);
  assert.equal(status, 0, stderr);
  assert.equal((await stat(join(built, 'mehd-linux-x64'))).mode & 0o777, 0o755, 'a copy can lose what makes it a program');
  assert.match(calls, /docker run .*meh-release:22\.04 scripts\/package\.sh \/out\/mehd-linux-x64 \/out\n/);
  assert.match(calls, /docker run .*meh-release:24\.04 scripts\/package\.sh --windows \/out\/mehd-linux-x64 \/out\n/);
  await writeFile(join(built, 'meh-linux-x64.tar.gz'), 'meh-linux-x64.tar.gz');
});

test('every part of a release has the settings that GitHub has', async () => {
  await mkdir(join(repo, 'release-notes'));
  await writeFile(join(repo, 'release-notes/0.1.0.md'), 'The first one.\n');
  git('add', '-A');
  git('commit', '-qm', 'notes');
  git('tag', 'v0.1.0');
  const gh = await readFile(join(folder, 'bin/gh'), 'utf8');
  await program('gh', 'case "$*" in *MEH_GITHUB_APP*) echo another ;; *) echo none ;; esac');
  await refuses(['apps', built], /MEH_GITHUB_APP is something else here than on GitHub/);
  await program('gh', 'exit 1');
  await refuses(['apps', built], /didn't say what MEH_SENTRY_DSN is/);
  await writeFile(join(folder, 'bin/gh'), gh);
  git('tag', '-d', 'v0.1.0');
  git('reset', '-q', '--hard', 'HEAD~1');
});

test('only a pushed tag with everything people download becomes a draft', async () => {
  await refuses(['draft', built], /a release is the commit with the tag v0\.1\.0/);
  git('tag', 'v0.1.0');
  await refuses(['draft', built], /release-notes\/0\.1\.0\.md has to say what's new/);
  git('tag', '-d', 'v0.1.0');
  await mkdir(join(repo, 'release-notes'));
  await writeFile(join(repo, 'release-notes/0.1.0.md'), 'The first one.\n');
  git('add', '-A');
  git('commit', '-qm', 'notes');
  git('tag', 'v0.1.0');
  await writeFile(join(built, 'build'), '0.1.0 another\n');
  await refuses(['draft', built], /is of 0\.1\.0 another, but this is 0\.1\.0 /);
  await writeFile(join(built, 'build'), `0.1.0 ${git('rev-parse', 'HEAD')}\n`);
  await refuses(['draft', built], /git push origin v0\.1\.0/);
  git('push', '-q', 'origin', 'v0.1.0');
  for (const name of ['meh-windows-x64.exe', 'meh-linux-arm64.tar.gz']) {
    await rm(join(built, name));
    await refuses(['draft', built], new RegExp(`no .*${name}`));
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
  await refuses(['draft', built], /holds everybody at another version/);
  git('reset', '-q', '--hard', 'HEAD~1');
  await tagAgain();
  await refusesWith(makeKey('another.pem')[0], ['draft', built], /belongs to none of these/);
  await refusesWith('', ['draft', built], /MEH_RELEASE_KEY isn't set/);
  const { status, stderr, calls } = await release('draft', built);
  assert.equal(status, 0, stderr);
  const [, files] = calls.match(/gh release create v0\.1\.0 --verify-tag --draft (.*)/);
  for (const name of [...DOWNLOADS, 'release.txt', 'release.txt.sig', 'install']) assert.ok(files.includes(`/${name}`), name);
  assert.doesNotMatch(files, /\/(build|notice)( |$)/);
  assert.match(await readFile(join(built, 'notice'), 'utf8'), /^version 0\.1\.0$/m, 'trying an update before publishing needs it');
  assert.match(await readFile(join(built, 'notice'), 'utf8'), /^build \d+$/m);
  for (const name of ['release.txt', 'release.txt.sig', 'install']) await readFile(join(built, name));
  assert.match(files, /--notes-file release-notes\/0\.1\.0\.md /);
  assert.match(calls, /the key is gone/);
  await program('gh', 'exit 0');
  await refuses(['draft', built], /already has a release or a draft of 0\.1\.0/);
});

test('only what was verified and published goes on the site, and without the key', async () => {
  const on = join(repo, 'web/site/public/releases/notice');
  const signed = await readFile(join(built, 'notice'), 'utf8');
  const cargo = join(repo, 'Cargo.toml');
  const text = join(repo, 'scripts/notice.txt');
  const buttons = join(repo, 'web/site/src/download.js');
  await mkdir(join(repo, 'web/site/src'), { recursive: true });
  const offers = (...builds) => writeFile(buttons, `export const BUILDS = ${JSON.stringify(Object.fromEntries(builds.map((build) => [build, []])))};\n`);
  const onMain = () => {
    git('add', '-A');
    git('commit', '-qm', 'more');
    git('push', '-qf', 'origin', 'HEAD:main');
  };
  await offers('mac-arm64', 'windows-x64', 'linux-x64', 'linux-arm64');
  git('push', '-q', 'origin', 'HEAD:main');
  await writeFile(text, 'version latest\nagent codex 0.200.3\n');
  await refuses(['offer', built], /commit or put away/);
  git('add', '-A');
  git('commit', '-qm', 'an agent');
  await refuses(['offer', built], /isn't main as GitHub has it/);
  git('push', '-qf', 'origin', 'HEAD:main');
  await refuses(['offer', built], /says something else by now/);
  await writeFile(text, 'version latest\n');
  onMain();

  const sums = { ...sumsIn(built), 'release.txt': 'list', 'release.txt.sig': 'signature', install: 'command' };
  const { notice: _, ...published } = sums;
  const onGitHub = (files, { latest = 'v0.1.0', before = 'v0.0.9' } = {}) => program('gh', `case "$*" in
    *assets*) printf '${Object.entries(files).map(([name, sum]) => `sha256:${sum} ${name}\\n`).join('')}' ;;
    *'release list'*) printf 'v0.1.0\\n${before}\\n' ;;
    *tagName*) echo ${latest} ;;
    *) echo false false ;;
  esac`);
  const verified = (part, { checks, ...more } = {}) => {
    const passed = Object.fromEntries(part.needed.map((scenario) => [scenario, [{ name: 'it works', outcome: 'passed' }]]));
    write(`${built}.verified`, { version: '0.1.0', previous: '0.0.9', sums, ...more, checks: { ...passed, ...checks } }, part);
  };
  const { linux, mac } = PARTS;
  const isRefused = async (why) => {
    await refuses(['ready', built], why);
    await refuses(['offer', built], why);
  };

  await onGitHub(published, { latest: 'v0.0.9' });
  await refuses(['offer', built], /latest release is v0\.0\.9/);
  await onGitHub(published);
  await isRefused(/nobody verified it/);
  await mkdir(`${built}.verified`);
  verified(linux);
  await isRefused(/nobody verified its Mac apps/);
  verified(mac, { sums: { ...sums, 'meh-mac-arm64.dmg': 'another' } });
  await isRefused(/the Mac verified another meh-mac-arm64\.dmg than/);
  verified(mac, { checks: { 'mac-x64': [{ name: 'it opens', outcome: 'failed' }] } });
  await isRefused(/mac-x64: it opens \(failed\)/);
  verified(mac, { previous: null });
  await isRefused(/the Mac updated from nothing, and the release before this one is 0\.0\.9/);
  verified(mac, { checks: { 'mac-update': [{ name: 'updates', outcome: 'not applicable' }] } });
  await isRefused(/mac-update: updates \(not applicable\)/);
  verified(mac, { version: '0.0.9' });
  await isRefused(/the Mac verified 0\.0\.9, not 0\.1\.0/);
  verified(mac);
  verified(linux, { checks: { app: [{ name: 'it opens', outcome: 'blocked' }] } });
  await isRefused(/app: it opens \(blocked\)/);
  verified(linux, { checks: { update: undefined } });
  await isRefused(/update never ran/);
  verified(linux, { checks: { 'windows-update': [{ name: 'updates', outcome: 'not applicable' }] } });
  await isRefused(/windows-update: updates \(not applicable\)/);
  verified(linux);
  for (const name of ['install', 'release.txt.sig', 'meh-windows-x64.exe']) {
    await onGitHub({ ...published, [name]: 'another' });
    await isRefused(new RegExp(`Linux verified another ${name.replaceAll('.', '\\.')} than`));
  }
  const { install: __, ...without } = published;
  await onGitHub(without);
  await isRefused(/verified another install than/);
  await onGitHub({ ...published, 'meh.exe': 'extra' });
  await isRefused(/verified another meh\.exe than/);
  await onGitHub(published);

  git('push', '-qf', 'origin', `${git('commit-tree', '-m', 'moved', 'HEAD^{tree}')}:refs/tags/v0.1.0`);
  await isRefused(/the tag v0\.1\.0 on GitHub is another commit/);
  git('push', '-qf', 'origin', 'v0.1.0');

  const { status: isReady, stderr: unready } = await release('ready', built);
  assert.equal(isReady, 0, unready);
  await assert.rejects(readFile(on), { code: 'ENOENT' });
  await refuses(['offer', built], /no button for meh-mac-x64\.dmg/);
  await offers('mac-arm64', 'mac-x64', 'windows-x64', 'linux-x64', 'linux-arm64');
  onMain();
  await refuses(['offer', built], /says 0\.1\.0\. It needs a version after/);
  await writeFile(cargo, '[workspace.package]\nversion = "0.1.1"\n');
  onMain();

  const mains = () => git('ls-remote', 'origin', 'refs/heads/main').split('\t')[0];
  const before = mains();
  const hook = join(folder, 'origin/hooks/pre-receive');
  await writeFile(hook, '#!/bin/sh\nexit 1\n', { mode: 0o755 });
  await refuses(['offer', built], /GitHub didn't take it.*nothing changed here/s);
  assert.deepEqual([mains(), git('rev-parse', 'HEAD'), git('status', '--porcelain')], [before, before, '']);
  assert.doesNotMatch(readFileSync(join(folder, 'calls'), 'utf8'), /workflow run/, 'phones get nothing that computers are not offered');
  await rm(hook);

  const clock = join(folder, 'clock');
  await program('date', `[ "$*" = +%s ] && cat '${clock}'`);
  await program('sleep', `echo $(($(cat '${clock}') + $1)) > '${clock}'`);
  const serves = (does) => program('curl', `while [ "$1" != -o ]; do shift; done; ${does}`);
  await writeFile(clock, '1000\n');
  await serves(`echo 'meh notice 1' > "$2"`);
  const tooLate = await release('offer', built);
  assert.equal(tooLate.status, 1);
  assert.match(tooLate.stderr, /main offers 0\.1\.0, but after 15 minutes meh\.tools still doesn't.*mise release verify .*built site/s);
  assert.equal(readFileSync(clock, 'utf8'), '1885\n', 'one more look could take longer than 15 minutes');
  assert.doesNotMatch(tooLate.calls, /^verify/m);
  assert.match(tooLate.calls, /^gh workflow run testflight\.yml --ref main -f ref=v0\.1\.0 -f to=beta$/m, 'phones get a release too, also if the site is late');
  const commit = mains();
  assert.equal(git('rev-parse', 'HEAD'), commit);
  assert.equal(git('status', '--porcelain'), '');
  assert.equal(git('log', '-1', '--format=%P %s'), `${before} chore(release): Offer 0.1.0`);
  assert.equal(git('show', '--name-only', '--format='), 'web/site/public/releases/notice');
  assert.equal(await readFile(on, 'utf8'), signed);

  await serves(`echo 'meh notice 9999999999' > "$2"`);
  await refuses(['offer', built], /meh\.tools has a newer notice than this one by now/);
  await serves(`[ "$(cat '${clock}')" -ge 2000 ] && cp '${join(built, 'notice')}' "$2"`);
  const again = await release('offer', built);
  assert.equal(again.status, 0, again.stderr);
  assert.match(again.calls, /^verify .*built site \d+$/m);
  assert.equal(mains(), commit, 'what main has already is not pushed again');

  const gh = readFileSync(join(folder, 'bin/gh'), 'utf8');
  await writeFile(join(folder, 'bin/gh'), gh.replace('case "$*" in', 'case "$*" in\n    *testflight*) exit 1 ;;'));
  const noPhones = await release('offer', built);
  await writeFile(join(folder, 'bin/gh'), gh);
  assert.equal(noPhones.status, 1);
  assert.match(noPhones.stderr, /Beta has no iPhone app of it yet\. Run this again/);
  assert.match(noPhones.calls, /^verify .*built site \d+$/m, 'the site is checked all the same');

  git('reset', '-q', '--hard', before);
  const stopped = await release('offer', built);
  assert.equal(stopped.status, 0, `it was stopped after the push, before this checkout had it: ${stopped.stderr}`);
  git('push', '-qf', 'origin', `${before}:refs/heads/main`);
  await program('git', `/usr/bin/env PATH='${process.env.PATH}' git "$@" || exit; [ "$1" != push ]`);
  const unheard = await release('offer', built);
  await rm(join(folder, 'bin/git'));
  assert.equal(git('rev-parse', 'HEAD~1'), before);
  assert.equal(unheard.status, 0, `GitHub took it, and its answer was lost: ${unheard.stderr}`);
  assert.equal(git('rev-parse', 'HEAD'), mains());

  await writeFile(on, signed.replace(/^meh notice \d+/, 'meh notice 9999999999'));
  git('commit', '-qam', 'a newer one');
  git('push', '-q', 'origin', 'HEAD:main');
  await refuses(['offer', built], /has a newer notice/);
  await rm(on);
  for (const name of ['date', 'sleep', 'curl']) await rm(join(folder, 'bin', name));
});

test('the notice offers only what is published, signed with a key every meh trusts', async () => {
  const signed = join(repo, 'web/site/public/releases/notice');
  await program('gh', `case "$*" in *'download v0.2.0 '*) printf 'mehd 0.2.0\\nbuild 7\\n' > "$7/release.txt" ;; *download*) exit 1 ;; *tagName*) echo v0.2.0 ;; *'view v0.2.0 '*) echo false false ;; *'view v0.2.0-dev.9 '*) echo false true ;; *) echo true false ;; esac`);
  await writeFile(join(repo, 'scripts/notice.txt'), 'version 0.3.0\n');
  await refuses(['notice'], /couldn't get what's published of 0\.3\.0/);
  await assert.rejects(readFile(signed), { code: 'ENOENT' });
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\nrun this\n');
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.2.1"\n');
  await refuses(['says'], /wouldn't understand: run this/);
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\nagent codex 0.200.3\n');
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.2.0"\n');
  await refuses(['notice'], /says 0\.2\.0\. It needs a version after/);
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.2.1"\n');
  await refusesWith(makeKey('stranger.pem')[0], ['notice'], /belongs to none of these/);
  await refusesWith('', ['notice'], /MEH_RELEASE_KEY isn't set/);
  const { status: canSign, stdout: approved } = await releaseWith('', ['says']);
  assert.equal(canSign, 0);
  assert.equal(approved, 'version 0.2.0\nagent codex 0.200.3\nbuild 7\n');
  await assert.rejects(readFile(signed), { code: 'ENOENT' });
  const changed = await releaseWith(key, ['notice'], { MEH_APPROVED: 'version 0.1.9\nbuild 6' });
  assert.match(changed.stderr, /something else than what was approved/);
  await assert.rejects(readFile(signed), { code: 'ENOENT' });
  const { status, stdout, stderr } = await releaseWith(key, ['notice'], { MEH_APPROVED: approved.trim() });
  assert.equal(status, 0, stderr);
  assert.match(stdout, /offers 0\.2\.0/);
  const [, says, signature] = (await readFile(signed, 'utf8')).match(/^(meh notice \d+\nversion 0\.2\.0\nagent codex 0\.200\.3\nbuild 7\n)signed (.+)\n$/);
  assert.ok(verify('sha256', Buffer.from(says), createPublicKey(key), Buffer.from(signature, 'base64')));

  await rm(signed);
  const locked = join(folder, 'locked.pem');
  execFileSync('openssl', ['ec', '-in', join(folder, 'first.pem'), '-aes256', '-passout', 'pass:only you know', '-out', locked], { stdio: 'ignore' });
  await refusesWith('', ['notice', locked], /couldn't read the key/);
  await assert.rejects(readFile(signed), { code: 'ENOENT' });
  const here = await releaseWith('', ['notice', locked], {}, 'only you know\n');
  assert.equal(here.status, 0, here.stderr);
  assert.match(await readFile(signed, 'utf8'), /^meh notice \d+\nversion 0\.2\.0\n/);
});
