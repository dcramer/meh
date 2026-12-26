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
const api = () => `case "$*" in
  *'contents/scripts/notice.txt?ref=main'*) cat scripts/notice.txt; exit ;;
  *'contents/notice?ref=release-notice'*) cat '${folder}/current'; exit ;;
  *'PUT repos/{owner}/{repo}/contents/notice'*)
    for each; do case "$each" in content=*) content=\${each#content=} ;; sha=*) sha=\${each#sha=} ;; esac; done
    [ "$sha" = "$(git hash-object '${folder}/current')" ] && [ -z "\${CONFLICT:-}" ] || { echo 'HTTP 409' >&2; exit 1; }
    echo "$content" | base64 -d > '${folder}/current'
    exit ;;
esac`;
const program = (name, does) => writeFile(join(folder, 'bin', name), `#!/bin/sh\necho "${name} $*" >> '${folder}/calls'\n${name === 'gh' ? api() : ''}\n${does}\n`, { mode: 0o755 });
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
const refusesWith = async (secret, asked, why, env) => {
  const { status, stderr, calls } = await releaseWith(secret, asked, env);
  assert.equal(status, 1, stderr);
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
  const notes = join(folder, 'notes.md');
  await writeFile(notes, 'The first one.\n');
  await refuses(['draft', built, notes], /a release is the commit with the tag v0\.1\.0/);
  git('commit', '-q', '--allow-empty', '-m', 'release');
  git('tag', 'v0.1.0');
  await writeFile(join(built, 'build'), '0.1.0 another\n');
  await refuses(['draft', built, notes], /is of 0\.1\.0 another, but this is 0\.1\.0 /);
  await writeFile(join(built, 'build'), `0.1.0 ${git('rev-parse', 'HEAD')}\n`);
  await refuses(['draft', built, 'missing'], /has to say what's new/);
  await refuses(['draft', built, notes], /git push origin v0\.1\.0/);
  git('push', '-q', 'origin', 'v0.1.0');
  for (const name of ['meh-windows-x64.exe', 'meh-linux-arm64.tar.gz']) {
    await rm(join(built, name));
    await refuses(['draft', built, notes], new RegExp(`no .*${name}`));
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
  await refuses(['draft', built, notes], /holds everybody at another version/);
  git('reset', '-q', '--hard', 'HEAD~1');
  await tagAgain();
  await refusesWith(makeKey('another.pem')[0], ['draft', built, notes], /belongs to none of these/);
  await refusesWith('', ['draft', built, notes], /MEH_RELEASE_KEY isn't set/);
  const { status, stderr, calls } = await release('draft', built, notes);
  assert.equal(status, 0, stderr);
  const [, files] = calls.match(/gh release create v0\.1\.0 --verify-tag --draft (.*)/);
  for (const name of [...DOWNLOADS, 'release.txt', 'release.txt.sig', 'install']) assert.ok(files.includes(`/${name}`), name);
  assert.doesNotMatch(files, /\/(build|notice)( |$)/);
  assert.match(await readFile(join(built, 'notice'), 'utf8'), /^version 0\.1\.0$/m, 'trying an update before publishing needs it');
  assert.match(await readFile(join(built, 'notice'), 'utf8'), /^build \d+$/m);
  for (const name of ['release.txt', 'release.txt.sig', 'install']) await readFile(join(built, name));
  assert.ok(files.includes(`--notes-file ${notes} `));
  assert.match(calls, /the key is gone/);
  await program('gh', 'exit 0');
  await refuses(['draft', built, notes], /already has a release or a draft of 0\.1\.0/);
});

test('only what was verified and published goes on the site, and without the key', async () => {
  const on = join(folder, 'current');
  const signed = await readFile(join(built, 'notice'), 'utf8');
  const old = 'meh notice 1\nversion 0.0.9\nbuild 1\nsigned old\n';
  await writeFile(on, old);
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
  assert.equal(await readFile(on, 'utf8'), old);
  await refuses(['offer', built], /no button for meh-mac-x64\.dmg/);
  await offers('mac-arm64', 'mac-x64', 'windows-x64', 'linux-x64', 'linux-arm64');
  onMain();
  await writeFile(text, 'version latest\nagent codex 0.200.3\n');
  await refuses(['offer', built], /says something else by now/);
  await writeFile(text, 'version latest\n');
  await writeFile(on, old.replace('build 1', 'build 2'));
  await refuses(['offer', built], /isn't newer/);
  await writeFile(on, old.replace('notice 1', 'notice 9999999999'));
  await refuses(['offer', built], /has a newer notice/);
  await writeFile(on, old);
  const conflict = await releaseWith('', ['offer', built], { CONFLICT: 'yes' });
  assert.equal(conflict.status, 1);
  assert.match(conflict.stderr, /HTTP 409/);
  assert.doesNotMatch(conflict.calls, /workflow run/);
  assert.equal(await readFile(on, 'utf8'), old);

  const clock = join(folder, 'clock');
  await program('date', `[ "$*" = +%s ] && cat '${clock}'`);
  await program('sleep', `echo $(($(cat '${clock}') + $1)) > '${clock}'`);
  const serves = (does) => program('curl', `while [ "$1" != -o ]; do shift; done; ${does}`);
  await writeFile(clock, '1000\n');
  await serves(`echo 'meh notice 1' > "$2"`);
  const tooLate = await release('offer', built);
  assert.equal(tooLate.status, 1);
  assert.match(tooLate.stderr, /release-notice offers 0\.1\.0, but after 15 minutes meh\.tools still doesn't.*Run offer again/s);
  assert.equal(readFileSync(clock, 'utf8'), '1885\n', 'one more look could take longer than 15 minutes');
  assert.doesNotMatch(tooLate.calls, /^verify/m);
  assert.match(tooLate.calls, /^gh workflow run testflight\.yml --ref main -f ref=v0\.1\.0 -f to=beta$/m, 'phones get a release too, also if the site is late');
  assert.equal(await readFile(on, 'utf8'), signed);

  await serves(`echo 'meh notice 9999999999' > "$2"`);
  await refuses(['offer', built], /meh\.tools has a newer notice than this one by now/);
  await serves(`[ "$(cat '${clock}')" -ge 2000 ] && cp '${join(built, 'notice')}' "$2"`);
  const again = await release('offer', built);
  assert.equal(again.status, 0, again.stderr);
  assert.match(again.calls, /^verify .*built site \d+ .*\/notice$/m);
  assert.doesNotMatch(again.calls, /PUT/);

  const gh = readFileSync(join(folder, 'bin/gh'), 'utf8');
  await writeFile(join(folder, 'bin/gh'), gh.replace('case "$*" in', 'case "$*" in\n    *testflight*) exit 1 ;;'));
  const noPhones = await release('offer', built);
  await writeFile(join(folder, 'bin/gh'), gh);
  assert.equal(noPhones.status, 1);
  assert.match(noPhones.stderr, /Beta has no iPhone app of it yet\. Run this again/);
  assert.match(noPhones.calls, /^verify .*built site \d+ .*\/notice$/m, 'the site is checked all the same');

  await writeFile(text, 'version latest\nagent codex 0.200.3\n');
  const fresh = signed.replace('build 2', 'agent codex 0.200.3\nbuild 2');
  await writeFile(on, fresh);
  await serves(`cp '${on}' "$2"`);
  const resumed = await release('offer', built);
  assert.equal(resumed.status, 0, resumed.stderr);
  assert.doesNotMatch(resumed.calls, /PUT/);
  await writeFile(on, old);
  for (const name of ['date', 'sleep', 'curl']) await rm(join(folder, 'bin', name));
});

test('the notice offers only what is published, signed with a key every meh trusts', async () => {
  const signed = join(folder, 'current');
  await program('gh', `case "$*" in *'download v0.2.0 '*) printf 'mehd 0.2.0\\nbuild 7\\n' > "$7/release.txt" ;; *download*) exit 1 ;; *tagName*) echo v0.2.0 ;; *'view v0.2.0 '*) echo false false ;; *'view v0.2.0-dev.9 '*) echo false true ;; *) echo true false ;; esac`);
  await writeFile(join(repo, 'scripts/notice.txt'), 'version 0.3.0\n');
  for (const step of ['says', 'notice']) await refuses([step], /If v0\.3\.0 was published empty, delete that release on GitHub and run Notice again/);
  assert.match(await readFile(signed, 'utf8'), /signed old/);
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\nrun this\n');
  await refuses(['says'], /wouldn't understand: run this/);
  await writeFile(join(repo, 'scripts/notice.txt'), 'version latest\nagent codex 0.200.3\n');
  await refusesWith(makeKey('stranger.pem')[0], ['notice'], /belongs to none of these/);
  await refusesWith('', ['notice'], /MEH_RELEASE_KEY isn't set/);
  const { status: canSign, stdout: approved } = await releaseWith('', ['says']);
  assert.equal(canSign, 0);
  assert.equal(approved, 'version 0.2.0\nagent codex 0.200.3\nbuild 7\n');
  assert.match(await readFile(signed, 'utf8'), /signed old/);
  const changed = await releaseWith(key, ['notice'], { MEH_APPROVED: 'version 0.1.9\nbuild 6' });
  assert.match(changed.stderr, /something else than what was approved/);
  assert.match(await readFile(signed, 'utf8'), /signed old/);
  const { status, stdout, stderr } = await releaseWith(key, ['notice'], { MEH_APPROVED: approved.trim() });
  assert.equal(status, 0, stderr);
  assert.match(stdout, /offers 0\.2\.0/);
  const [, says, signature] = (await readFile(signed, 'utf8')).match(/^(meh notice \d+\nversion 0\.2\.0\nagent codex 0\.200\.3\nbuild 7\n)signed (.+)\n$/);
  assert.ok(verify('sha256', Buffer.from(says), createPublicKey(key), Buffer.from(signature, 'base64')));

  await writeFile(signed, 'meh notice 1\nversion 0.0.9\nbuild 1\nsigned old\n');
  const locked = join(folder, 'locked.pem');
  execFileSync('openssl', ['ec', '-in', join(folder, 'first.pem'), '-aes256', '-passout', 'pass:only you know', '-out', locked], { stdio: 'ignore' });
  await refusesWith('', ['notice', locked], /couldn't read the key/);
  assert.match(await readFile(signed, 'utf8'), /signed old/);
  const here = await releaseWith('', ['notice', locked], {}, 'only you know\n');
  assert.equal(here.status, 0, here.stderr);
  assert.match(await readFile(signed, 'utf8'), /^meh notice \d+\nversion 0\.2\.0\n/);
});

test('Publish offers a checked release once and resumes the phone and site steps without a key', async () => {
  const on = join(folder, 'current');
  const text = join(repo, 'scripts/notice.txt');
  await writeFile(text, 'version latest\n');
  const head = git('rev-parse', 'HEAD');
  await writeFile(join(built, 'build'), `0.4.1 ${head}\n`);
  const approving = { MEH_VERSION: '0.4.1', MEH_APPROVED: 'version latest' };
  await writeFile(text, 'version latest\nnightly none\n');
  await refusesWith('', ['sign', built], /Re-run the inspect job.*approve signing again/, approving);
  await writeFile(text, 'version latest\n');
  const signed = await releaseWith(key, ['sign', built], approving);
  assert.equal(signed.status, 0, signed.stderr);
  assert.doesNotMatch(signed.calls, /release create/);
  const notice = await readFile(join(built, 'notice'), 'utf8');
  assert.match(notice, /^version 0.4.1$/m);
  await writeFile(on, 'meh notice 1\nversion 0.4.0\nbuild 1\nsigned old\n');
  await program('gh', `case "$*" in
    *tagName*) echo v0.4.1 ;;
    *assets*) [ -n "\${MANUAL:-}" ] || echo notice ;;
    *download*) mkdir "$5"; cp '${built}'/* "$5"; [ -z "\${BROKEN:-}" ] || echo broken > "$5/mehd-linux-x64" ;;
    'run list '*) [ ! -f '${folder}/iphone' ] || cat '${folder}/iphone' ;;
    'workflow run '*) [ -z "\${NO_PHONE:-}" ] || exit 1; echo 'TestFlight v0.4.1 beta https://example.com/42' > '${folder}/iphone' ;;
    *) exit 1 ;;
  esac`);
  await program('curl', `while [ "$1" != -o ]; do shift; done; cp '${on}' "$2"`);
  await writeFile(join(repo, 'scripts/verify/verify.sh'), `#!/bin/sh
echo "verify $*" >> '${folder}/calls'
if [ "$2" = inspect ]; then
  node --input-type=module -e "import {isAsListed,sumsIn} from './scripts/verify/record.mjs'; isAsListed(process.argv[1], sumsIn(process.argv[1]))" "$1"
else
  [ -z "\${NO_SITE:-}" ]
fi
`);
  const publish = (env) => releaseWith('', ['published', 'v0.4.1'], env);
  const manual = await publish({ MANUAL: 'yes' });
  assert.equal(manual.status, 0, manual.stderr);
  assert.doesNotMatch(manual.calls, /download|PUT|testflight/);
  const local = await releaseWith('', ['offer'], { MANUAL: 'yes' });
  assert.equal(local.status, 1);
  assert.match(local.stderr, /local verification records/);
  const wrong = await publish();
  assert.match(wrong.stderr, /tag isn't the signed commit/);
  git('push', '-q', 'origin', 'HEAD:refs/tags/v0.4.1');
  const broken = await publish({ BROKEN: 'yes' });
  assert.match(broken.stderr, /lists another mehd-linux-x64/);
  assert.doesNotMatch(broken.calls, /PUT|testflight/);
  const stopped = await publish({ NO_PHONE: 'yes' });
  assert.equal(stopped.status, 1);
  assert.match(stopped.stderr, /Beta has no iPhone app/);
  assert.equal(await readFile(on, 'utf8'), notice);
  const late = await publish({ NO_SITE: 'yes' });
  assert.match(late.stderr, /site isn't right/);
  assert.match(late.calls, /workflow run/);
  assert.doesNotMatch(late.calls, /PUT/);
  const finished = await releaseWith('', ['offer']);
  assert.equal(finished.status, 0, finished.stderr);
  assert.doesNotMatch(finished.calls, /PUT|workflow run/);
  assert.match(finished.stdout, /example.com\/42/);
});
