import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash, createPublicKey, verify } from 'node:crypto';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { appendFile, cp, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, test } from 'node:test';
import { APPS, MEHDS } from './verify/release.mjs';

const FILES = [...MEHDS, ...APPS];
let folder, repo, built, signed, hub, notes, key, keys, nightlyKeys;

const git = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' }).trim();
const nightly = (asked, env = {}) => spawnSync(join(repo, 'scripts/nightly.sh'), asked, {
  encoding: 'utf8',
  env: { PATH: `${folder}/bin:${process.env.PATH}`, HOME: folder, GIT_CONFIG_NOSYSTEM: '1', HUB: hub, MEH_RELEASE_KEYS: keys, MEH_NIGHTLY_KEYS: nightlyKeys, ...env },
});
const works = (asked, env) => {
  const { status, stdout, stderr } = nightly(asked, env);
  assert.equal(status, 0, stderr);
  return stdout;
};
const refuses = (asked, why, env) => {
  const { status, stderr } = nightly(asked, env);
  assert.equal(status, 1);
  assert.match(stderr, why);
};
const makeKey = async (name) => {
  const at = join(folder, name);
  execFileSync('openssl', ['ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', at]);
  return { pem: await readFile(at, 'utf8'), open: execFileSync(resolve(import.meta.dirname, 'release.sh'), ['--public', at], { encoding: 'utf8' }) };
};
const shown = async () => {
  const all = (await readdir(hub)).sort();
  return all.filter((tag) => !existsSync(join(hub, tag, '.draft')));
};
const tags = () => readFile(join(folder, 'tags'), 'utf8');
const calls = () => readFile(join(folder, 'calls'), 'utf8');
const isSigned = (bytes, signature, open) => verify('sha256', bytes, createPublicKey({ key: Buffer.from(open, 'base64'), format: 'der', type: 'spki' }), signature);

const GH = `#!/bin/sh
set -eu
echo "$*" >> "$(dirname "$HUB")/calls"
[ -z "\${DOWN:-}" ] || { echo 'gh: Bad gateway (HTTP 502)' >&2; exit 1; }
tag=\${3:-}
locked() { [ -d "$HUB/$tag" ] && [ ! -f "$HUB/$tag/.draft" ]; }
forget() { sed "/ refs.tags.$1\$/d" "$HUB/../tags" > "$HUB/../tags.new" && mv "$HUB/../tags.new" "$HUB/../tags"; }
case "$1 $2" in
  'release list') cd "$HUB" && for each in *; do [ "$each" = '*' ] || echo "$each $([ -f "$each/.draft" ] && echo true || echo false)"; done ;;
  'release delete')
    locked && echo "$tag" >> "$HUB/../burned"
    rm -r "$HUB/$tag"
    case "$*" in *--cleanup-tag*) forget "$tag" ;; esac
    ;;
  'release create')
    ! grep -qxF "$tag" "$HUB/../burned" 2> /dev/null || { echo "$tag was used by an immutable release" >&2; exit 1; }
    case "$*" in *--target*) echo 'HTTP 403: Resource not accessible by integration' >&2; exit 1 ;; esac
    grep -q " refs/tags/$tag\$" "$HUB/../tags" || { echo "tag $tag doesn't exist" >&2; exit 1; }
    mkdir "$HUB/$tag"
    while [ "$1" != --notes ]; do shift; done
    printf '%s' "$2" > "$HUB/../said"
    touch "$HUB/$tag/.draft"
    for each; do [ ! -f "$each" ] || cp "$each" "$HUB/$tag/"; done
    [ -z "\${SPOILS:-}" ] || echo other > "$HUB/$tag/release.txt"
    ;;
  'release edit') rm "$HUB/$tag/.draft" ;;
  'release view') cd "$HUB/$tag" && sha256sum * | sed 's/^\\([0-9a-f]*\\) [ *]/sha256:\\1 /' ;;
  'api repos/{owner}/{repo}/contents/notice?ref=nightly-notice')
    [ -f "$HUB/../notice" ] || { echo 'gh: Not Found (HTTP 404)' >&2; exit 1; }
    printf '{"content":"%s","sha":"%s"}' "$(openssl base64 -A -in "$HUB/../notice" | fold -w 60 | sed 's/$/\\\\n/' | tr -d '\\n')" "$(sha1sum < "$HUB/../notice" | cut -c 1-40)"
    ;;
  'api repos/{owner}/{repo}/contents/notice?ref=release-notice') cat "$HUB/../stable" ;;
  'api --paginate') cat "$HUB/../tags" ;;
  'api --method')
    case "$3 $4" in
      'POST repos/{owner}/{repo}/git/refs') echo "\${9#sha=} \${7#ref=}" >> "$HUB/../tags"; exit ;;
      'DELETE repos/{owner}/{repo}/git/refs/tags/'*) forget "\${4##*/}"; exit ;;
    esac
    [ -z "\${LATE:-}" ] || { echo 'gh: Bad gateway (HTTP 502)' >&2; exit 1; }
    sha=''
    for each; do case "$each" in content=*) content=\${each#content=} ;; sha=*) sha=\${each#sha=} ;; esac; done
    [ ! -f "$HUB/../notice" ] || [ "$sha" = "$(sha1sum < "$HUB/../notice" | cut -c 1-40)" ] || { echo 'gh: does not match (HTTP 409)' >&2; exit 1; }
    echo "$content" | base64 -d > "$HUB/../notice"
    ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
`;

before(async () => {
  folder = await mkdtemp(join(tmpdir(), 'meh-nightly-'));
  [repo, built, signed, hub, notes] = ['repo', 'built', 'signed', 'hub', 'notes'].map((name) => join(folder, name));
  for (const each of ['bin', 'repo/scripts', 'built', 'hub']) await mkdir(join(folder, each), { recursive: true });
  for (const name of ['nightly', 'release', 'set', 'version', 'keys', 'from-main']) await cp(resolve(import.meta.dirname, `${name}.sh`), join(repo, `scripts/${name}.sh`));
  await writeFile(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.1.2"\n');
  await writeFile(join(folder, 'bin/gh'), GH, { mode: 0o755 });
  const [release, spare, first, second] = await Promise.all(['release', 'spare', 'nightly', 'nightly-spare'].map(makeKey));
  key = first;
  keys = `${release.open} ${spare.open}`;
  nightlyKeys = `${first.open} ${second.open}`;
  git('init', '-q', '-b', 'main');
  git('add', '-A');
  git('commit', '-qm', 'one');
  for (const name of FILES) await writeFile(join(built, name), name);
  await writeFile(join(folder, 'tags'), '');
  await writeFile(join(folder, 'stable'), 'version 0.1.0');
});
after(() => rm(folder, { recursive: true }));

const commit = async () => {
  git('commit', '-q', '--allow-empty', '-m', 'more');
  await writeFile(join(built, 'build'), `${version()} ${git('rev-parse', 'HEAD')}\n`);
  await rm(signed, { recursive: true, force: true });
};
const version = () => execFileSync(join(repo, 'scripts/version.sh'), { encoding: 'utf8' }).trim();

test('a nightly is signed with its own key, published, and only then offered', async () => {
  await commit();
  const build = version();
  assert.match(build, /^0\.1\.2-dev\.2\+/);
  assert.equal(works(['look']), `is_new=true\ncommit=${git('rev-parse', 'HEAD')}\nsince=\n`);

  refuses(['sign', built, signed], /MEH_NIGHTLY_KEY isn't set/);
  refuses(['sign', built, signed], /belongs to none of these/, { MEH_NIGHTLY_KEY: (await makeKey('another')).pem });
  works(['sign', built, signed], { MEH_NIGHTLY_KEY: key.pem });
  assert.deepEqual((await readdir(signed)).sort(), [...FILES, 'build', 'notice', 'release.txt', 'release.txt.sig'].sort());
  const list = await readFile(join(signed, 'release.txt'));
  assert.ok(isSigned(list, await readFile(join(signed, 'release.txt.sig')), key.open));
  const said = list.toString().split('\n');
  assert.deepEqual(said.slice(0, 6), [`mehd ${build}`, 'build 2', `commit ${git('rev-parse', 'HEAD')}`, 'for nightly', ...keys.split(' ').map((each) => `key ${each}`)]);
  for (const name of FILES) assert.ok(said.includes(`${createHash('sha256').update(name).digest('hex')}  ${name}  ${name.length}`), name);
  const [, notice, signature] = (await readFile(join(signed, 'notice'), 'utf8')).match(/^([^]*)signed (.*)\n$/);
  assert.match(notice, /^meh nightly \d+\nversion 0\.1\.2-dev\.2\+[0-9a-f]{7}\nbuild 2\n$/);
  assert.ok(isSigned(notice, Buffer.from(signature, 'base64'), key.open));

  refuses(['publish', signed, notes], /v0\.1\.2-dev\.2 isn't this commit on GitHub/);
  const named = `${git('rev-parse', 'HEAD')} refs/tags/v0.1.2-dev.2\n`;
  for (const _ of ['first', 'again']) {
    works(['tag']);
    assert.equal(await tags(), named);
  }
  refuses(['publish', signed, notes], /GitHub has other files/, { SPOILS: 'yes' });
  assert.deepEqual(await shown(), [], 'what differs stays a draft');
  refuses(['publish', signed], /HTTP 502/, { LATE: 'yes' });
  assert.deepEqual(await shown(), ['v0.1.2-dev.2']);
  assert.match(works(['look']), /^is_new=true\n/, 'it was never offered');
  works(['publish', signed, notes]);
  assert.deepEqual(await shown(), ['v0.1.2-dev.2'], 'a published one can never be made again, so it is used');
  assert.match(await readFile(join(folder, 'said'), 'utf8'), /^A nightly\. /, 'it goes out without notes too');
  assert.deepEqual((await readdir(join(hub, 'v0.1.2-dev.2'))).sort(), [...FILES, 'release.txt', 'release.txt.sig'].sort());
  assert.deepEqual(await readFile(join(folder, 'notice')), await readFile(join(signed, 'notice')));
  const made = (await calls()).split('\n');
  for (const call of made.filter((call) => /^release (create|edit)/.test(call))) assert.match(call, /--prerelease/, 'or meh.tools would give it to everybody');
  assert.ok(made.some((call) => /^release edit .*--latest=false/.test(call)));
});

test('nothing new, no answer, or a release makes no nightly', async () => {
  assert.match(works(['look']), /^is_new=false\n/);
  const offered = await readFile(join(folder, 'notice'), 'utf8');
  works(['publish', signed, notes]);
  assert.equal(await readFile(join(folder, 'notice'), 'utf8'), offered, 'a run that goes on has to reach TestFlight');
  refuses(['look'], /GitHub didn't say which nightly is on offer: gh: Bad gateway/, { DOWN: 'yes' });
  await commit();
  refuses(['publish', signed, notes], /but this is 0\.1\.2-dev\.3/);
  assert.match(works(['look']), /^is_new=true\n.*\nsince=v0\.1\.2-dev\.2\n$/);
  git('tag', 'v0.1.2-dev.2', 'HEAD~1');
  await writeFile(join(folder, 'stable'), 'meh notice 1\nversion 0.1.1\nbuild 2\n');
  assert.match(works(['look']), /\nsince=v0\.1\.2-dev\.2\n$/, 'a release without a tag');
  git('tag', 'v0.1.1', 'HEAD~2');
  assert.match(works(['look']), /\nsince=v0\.1\.2-dev\.2\n$/, 'one from before is no news');
  git('tag', '-f', 'v0.1.1', 'HEAD~1');
  assert.match(works(['look']), /\nsince=v0\.1\.1\n$/, 'a device on Nightly has the release that was offered since');
  git('tag', '-d', 'v0.1.2-dev.2');
  assert.match(works(['look']), /\nsince=v0\.1\.1\n$/);
  git('tag', '-d', 'v0.1.1');
  git('tag', 'v0.1.2');
  assert.match(works(['look']), /^is_new=false\n/);
  refuses(['sign', built, signed], /but this is 0\.1\.2 /, { MEH_NIGHTLY_KEY: key.pem });
  git('tag', '-d', 'v0.1.2');
});

test('the last 14 are kept, in the order they were built, and releases always', async () => {
  for (const tag of ['v0.1.0', 'v0.1.1', ...Array.from({ length: 15 }, (_, at) => `v0.1.1-dev.${at + 3}`)]) await mkdir(join(hub, tag), { recursive: true });
  await appendFile(join(folder, 'tags'), ['v0.1.0', 'v0.1.1', ...Array.from({ length: 16 }, (_, at) => `v0.1.1-dev.${at + 3}`), 'v0.1.2-dev.90'].map((tag) => `abc refs/tags/${tag}\n`).join(''));
  for (let more = 0; more < 20; more += 1) git('commit', '-q', '--allow-empty', '-m', 'more');
  await commit();
  works(['tag']);
  works(['sign', built, signed], { MEH_NIGHTLY_KEY: key.pem });
  await writeFile(notes, 'Better.\n');
  works(['publish', signed, notes]);
  assert.equal(await readFile(join(folder, 'said'), 'utf8'), 'Better.');
  const kept = Array.from({ length: 13 }, (_, at) => `v0.1.1-dev.${at + 5}`);
  assert.deepEqual(await shown(), ['v0.1.0', 'v0.1.1', 'v0.1.2-dev.24', ...kept].sort());
  const named = (await tags()).trim().split('\n').map((line) => line.split('refs/tags/')[1]);
  assert.deepEqual(named.sort(), ['v0.1.0', 'v0.1.1', 'v0.1.2-dev.24', 'v0.1.2-dev.90', ...kept].sort(), 'one that was never published goes, unless it is still being built');
  git('reset', '-q', '--hard', 'HEAD~1');
  await writeFile(join(signed, 'build'), `${version()} ${git('rev-parse', 'HEAD')}\n`);
  refuses(['publish', signed, notes], /build 24 is on offer already, and nobody goes back to 23/);
});

test('GitHub builds only what is on main, and a tag only if it is the version there', () => {
  const commit = (ref) => spawnSync(join(repo, 'scripts/from-main.sh'), [ref], { encoding: 'utf8', env: { PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: '1' } });
  const land = () => git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  land();
  git('tag', 'v0.1.2');
  assert.match(commit('v0.1.2').stderr, /release-notes\/0\.1\.2\.md has to say what's new/);
  mkdirSync(join(repo, 'release-notes'));
  writeFileSync(join(repo, 'release-notes/0.1.2.md'), 'Better.\n');
  writeFileSync(join(repo, 'scripts/notice.txt'), 'version latest\n');
  git('add', '-A');
  git('commit', '-qm', 'notes');
  land();
  const head = git('rev-parse', 'HEAD');
  git('tag', '-f', 'v0.1.2');
  git('tag', 'v0.3.0');
  assert.equal(commit(head).stdout, `${head}\n`);
  for (const ref of ['v0.1.2', 'refs/tags/v0.1.2']) assert.equal(commit(ref).stdout, `${head}\n`);
  for (const ref of [`refs/tags/${head}`, 'refs/heads/main']) assert.match(commit(ref).stderr, /a release is a tag such as v0\.2\.0/);
  assert.match(commit('v0.3.0').stderr, /the tag is v0\.3\.0, but Cargo\.toml says 0\.1\.2 there/);
  const elsewhere = git('commit-tree', '-m', 'elsewhere', `${head}^{tree}`);
  git('tag', '-f', 'v0.1.2', elsewhere);
  for (const ref of [elsewhere, 'v0.1.2']) assert.match(commit(ref).stderr, /isn't on main/);
  for (const ref of ['main', head.slice(0, 10), '', '--all']) assert.equal(commit(ref).stdout, '', ref);
});
