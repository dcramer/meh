import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, readFile, readdir, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

const DEV = resolve(import.meta.dirname, '../dev');
const SHELLS = 'shell/cargo';
const TOOLS = 'the tools/bin/cargo';

async function cargoSeenBy(asked, env = {}) {
  const folder = await realpath(await mkdtemp(join(tmpdir(), 'meh dev-')));
  try {
    const program = async (path, does = '') => {
      await mkdir(dirname(join(folder, path)), { recursive: true });
      await writeFile(join(folder, path), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    };
    await copyFile(DEV, join(folder, 'dev'));
    for (const [name, path] of Object.entries({
      setup: 'scripts/bootstrap.sh',
      send: 'scripts/send.sh',
      release: 'scripts/release-here.sh',
    })) await program(path, `echo "${name}: $(command -v cargo)"`);
    for (const path of [SHELLS, TOOLS]) await program(path);
    await program('shell/mise', `shift 2\nPATH="${dirname(join(folder, TOOLS))}:$PATH" exec "$@"`);
    const said = execFileSync('sh', [join(folder, 'dev'), ...asked], {
      env: { PATH: `${join(folder, 'shell')}:/usr/bin:/bin`, ...env },
      encoding: 'utf8',
    });
    return Object.fromEntries(said.trim().split('\n').map((line) => line.replace(`${folder}/`, '').split(': ')));
  } finally {
    await rm(folder, { recursive: true });
  }
}

test("what builds uses the tools mise has, and setup the shell's own", async () => {
  assert.deepEqual(await cargoSeenBy(['send']), { send: TOOLS });
  assert.deepEqual(await cargoSeenBy(['send'], { MEH_TOOLS: 'yes' }), { send: SHELLS });
  assert.deepEqual(await cargoSeenBy(['setup']), { setup: SHELLS });
});

test("what ./dev starts for good has the shell's own settings, not mise's", async () => {
  const folder = await realpath(await mkdtemp(join(tmpdir(), 'meh-shell-')));
  try {
    await Promise.all(['shell', 'scripts'].map((at) => mkdir(join(folder, at))));
    await copyFile(DEV, join(folder, 'dev'));
    await copyFile(resolve(import.meta.dirname, 'as-your-shell.sh'), join(folder, 'scripts/as-your-shell.sh'));
    const ITS = { CARGO_HOME: '/its', JAVA_HOME: '/mise/installs/java', RUSTUP_HOME: '/its', RUSTUP_TOOLCHAIN: 'its', __MISE_DIFF: 'its' };
    const sets = Object.entries(ITS).map(([name, value]) => `${name}=${value}`).join(' ');
    const programs = {
      'shell/mise': `shift 2\nPATH="/tools:$PATH" ${sets} exec "$@"`,
      'scripts/send.sh': 'exec scripts/as-your-shell.sh env',
    };
    for (const [path, does] of Object.entries(programs)) await writeFile(join(folder, path), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    const PATH = `${join(folder, 'shell')}:/usr/bin:/bin`;
    const isOurs = (line) => /^(PATH|CARGO_HOME|JAVA_HOME|RUSTUP_|__MISE|MEH_)/.test(line);
    const seen = (env) => execFileSync('sh', [join(folder, 'dev'), 'send'], { env: { PATH, ...env }, encoding: 'utf8' }).split('\n').filter(isOurs).sort();
    assert.deepEqual(seen({}), [`PATH=${PATH}`]);
    const mine = { CARGO_HOME: '/my own', JAVA_HOME: '/mine', RUSTUP_HOME: '/mine', RUSTUP_TOOLCHAIN: 'stable' };
    assert.deepEqual(seen(mine), [...Object.entries(mine).map(([name, value]) => `${name}=${value}`), `PATH=${PATH}`].sort());
    const active = { ...ITS, CARGO_HOME: '', RUSTUP_HOME: '', PATH: `/tools:${PATH}`, __MISE_ORIG_PATH: PATH, __MISE_SESSION: 'its' };
    assert.deepEqual(seen(active), [`PATH=${PATH}`]);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test('what signs with the release key never runs through mise, and the rest of a release does', async () => {
  for (const step of ['draft', 'notice', 'says']) assert.deepEqual(await cargoSeenBy(['release', step]), { release: SHELLS });
  for (const step of ['mac', 'apps', 'verify', 'ready', 'offer']) assert.deepEqual(await cargoSeenBy(['release', step]), { release: TOOLS });
});

test('what only builds needs nothing else, also after it installed something', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-only-builds-'));
  try {
    for (const [name, does] of Object.entries({
      uname: 'echo Linux',
      'apt-get': 'exit 0',
      sudo: `[ "$2" != install ] || touch '${folder}/installed'`,
      'dpkg-query': `[ -e '${folder}/installed' ] && printf 'install ok installed'`,
      rustup: 'exit 0',
      rustc: 'echo rustc 1.0.0',
    })) await writeFile(join(folder, name), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    const { status, stdout } = spawnSync('sh', [resolve(import.meta.dirname, 'bootstrap.sh'), '--build'], {
      env: { PATH: `${folder}:/usr/bin:/bin` },
      encoding: 'utf8',
    });
    assert.equal(status, 0, stdout);
    assert.match(stdout, /missing  packages: [^]*ok       packages[^]*Ready\./);
    assert.doesNotMatch(stdout, /cargo-deny|Node/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test("a build takes the DSN and both apps from this clone or else GitHub, and the release keys from the code, unless the terminal has its own", async () => {
  const folder = await realpath(await mkdtemp(join(tmpdir(), 'meh dev-')));
  const builtWith = (kept, own = {}) => {
    const settings = Object.entries(kept).flatMap(([name, value], at) => [[`GIT_CONFIG_KEY_${at}`, name], [`GIT_CONFIG_VALUE_${at}`, value]]);
    const env = {
      PATH: `${join(folder, 'programs')}:/usr/bin:/bin`,
      GIT_CONFIG_GLOBAL: '/dev/null',
      GIT_CONFIG_COUNT: String(Object.keys(kept).length),
      ...Object.fromEntries(settings),
      ...own,
    };
    const { stdout, stderr } = spawnSync('sh', [join(folder, 'dev'), 'build', 'linux'], { env, encoding: 'utf8' });
    said = stderr;
    return stdout.split('\n')[0];
  };
  let said = '';
  try {
    for (const at of ['programs', 'scripts']) await mkdir(join(folder, at));
    await copyFile(DEV, join(folder, 'dev'));
    for (const name of ['built-in.sh', 'keys.sh']) await copyFile(resolve(import.meta.dirname, name), join(folder, 'scripts', name));
    for (const [name, does] of Object.entries({
      cargo: 'echo "${MEH_SENTRY_DSN:-no DSN}, ${MEH_GITHUB_APP:-no app}, ${MEH_SENTRY_APP:-no Sentry}, ${MEH_RELEASE_KEYS:-no keys}, ${MEH_NIGHTLY_KEYS:-no nightlies}, for $MEH_BUILT_FOR"',
      gh: '[ -n "${SIGNED_IN:-}" ] && echo "its $3"',
      mise: 'shift 2\nexec "$@"',
      'pkg-config': 'exit 0',
      uname: 'echo Linux',
    })) await writeFile(join(folder, 'programs', name), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    await writeFile(join(folder, 'scripts/release-keys.txt'), 'one\ntwo\n');
    await writeFile(join(folder, 'scripts/nightly-keys.txt'), 'three\n');
    const dev = 'one two , three , for dev';
    const kept = { 'meh.sentryDsn': 'https://kept@example.com/1', 'meh.githubApp': "kept it's $HOME", 'meh.sentryApp': 'kept' };
    assert.equal(builtWith({}), `no DSN, no app, no Sentry, ${dev}`);
    assert.match(said, /^building without MEH_SENTRY_DSN MEH_GITHUB_APP MEH_SENTRY_APP,/);
    assert.equal(builtWith(kept), `https://kept@example.com/1, kept it's $HOME, kept, ${dev}`);
    assert.equal(said, '');
    assert.equal(builtWith(kept, { MEH_SENTRY_DSN: '' }), `no DSN, kept it's $HOME, kept, ${dev}`);
    assert.equal(builtWith(kept, { MEH_GITHUB_APP: 'own app' }), `https://kept@example.com/1, own app, kept, ${dev}`);
    assert.equal(builtWith(kept, { MEH_SENTRY_APP: 'own' }), `https://kept@example.com/1, kept it's $HOME, own, ${dev}`);
    assert.match(builtWith(kept, { MEH_RELEASE_KEYS: 'given', MEH_NIGHTLY_KEYS: '', MEH_BUILT_FOR: 'production' }), /, given, no nightlies, for production$/);
    execFileSync('git', ['init', '-q', folder]);
    const fromGitHub = `its MEH_SENTRY_DSN, its MEH_GITHUB_APP, its MEH_SENTRY_APP, ${dev}`;
    assert.equal(builtWith({}, { SIGNED_IN: 'yes' }), fromGitHub);
    assert.equal(builtWith({}), fromGitHub);
    assert.equal(said, '');
  } finally {
    await rm(folder, { recursive: true });
  }
});

const didWith = async (asked, { gateway = 'linux-x64', ...more } = {}) => {
  const folder = await realpath(await mkdtemp(join(tmpdir(), 'meh dev-')));
  try {
    for (const at of ['programs', 'scripts']) await mkdir(join(folder, at));
    await copyFile(DEV, join(folder, 'dev'));
    for (const name of ['as-your-shell', 'built-in', 'keys', 'kind']) await copyFile(resolve(import.meta.dirname, `${name}.sh`), join(folder, `scripts/${name}.sh`));
    for (const of of ['release', 'nightly']) await writeFile(join(folder, `scripts/${of}-keys.txt`), 'one\n');
    const says = (name) => `echo "${name} $*" >> "$DID"`;
    for (const [path, does] of Object.entries({
      'scripts/version.sh': '[ $# = 0 ] && echo 0.1.1-dev.7 || echo 7',
      'scripts/mehd.sh': `${says('mehd')}
[ "$1" != --release ] || shift
to=$1
shift
for kind in \${*:-linux-x64 linux-arm64 darwin-x64 darwin-arm64}; do
  printf '#!/bin/sh\\necho a step\\n' > "$to/mehd-$kind"
  chmod 755 "$to/mehd-$kind"
done`,
      'scripts/steps.sh': `${says('steps')}\nread -r step\n[ "$step" = 'a step' ]`,
      'scripts/set.sh': says('set'),
      'scripts/give.sh': `${says('give')}\n[ "$1" != --runs ] || echo ${gateway} dev 7`,
      'scripts/follow.sh': '',
      'scripts/package.sh': says('package'),
      'scripts/install-built.sh': says('install'),
      'scripts/windows.sh': `${says('windows')}\necho "\${MEH_CARRIES-carries nothing}"`,
      'scripts/speech.sh': 'exit 0',
      'programs/cargo': `${says('cargo')}\nmkdir -p target/debug\nprintf '#!/bin/sh\\necho opened\\n' > target/debug/meh-app\nchmod 755 target/debug/meh-app`,
      'programs/gh': 'exit 1',
      'programs/mise': 'shift 2\nexec "$@"',
      'programs/node': 'exit 0',
      'programs/pkg-config': 'exit 0',
      'programs/uname': 'case "$1" in -s) echo Linux ;; *) echo x86_64 ;; esac',
      ...more,
    })) await writeFile(join(folder, path), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    const did = join(folder, 'did');
    await writeFile(did, '');
    const env = { PATH: `${join(folder, 'programs')}:/usr/bin:/bin`, GIT_CONFIG_GLOBAL: '/dev/null', DID: did };
    const { status, stdout, stderr } = spawnSync('sh', [join(folder, 'dev'), ...asked], { env, encoding: 'utf8' });
    const left = await readdir(join(folder, 'target/packages')).catch(() => []);
    const lines = (await readFile(did, 'utf8')).replaceAll(`${folder}/`, '').replace(/target\/packages\/\.made-\w+/g, 'MADE').trim().split('\n').map((line) => line.trim());
    return { status, said: stdout + stderr, did: lines, left };
  } finally {
    await rm(folder, { recursive: true });
  }
};
const KINDS = ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64'];
const EVERY = KINDS.map((kind) => `MADE/mehd-${kind}`).join(' ');

test('opening the app builds only that, and gives nobody a mehd', async () => {
  const linux = await didWith(['run', 'linux']);
  assert.equal(linux.status, 0, linux.said);
  assert.deepEqual(linux.did, ['cargo build --locked -p meh-app', 'cargo build --locked -p meh-speech']);
  assert.match(linux.said, /^opened$/m);
  const windows = await didWith(['run', 'windows']);
  assert.deepEqual(windows.did, ['windows --']);
  assert.match(windows.said, /^carries nothing$/m);
});

test('one that devices follow goes to all of them, and the app opens also if it can\'t', async () => {
  const follows = { 'scripts/follow.sh': 'echo 8' };
  const app = ['cargo build --locked -p meh-app', 'cargo build --locked -p meh-speech'];
  const all = await didWith(['run', 'linux'], follows);
  assert.equal(all.status, 0, all.said);
  assert.deepEqual(all.did, ['mehd MADE', 'steps', `set MADE ${EVERY}`, 'give MADE', ...app]);
  assert.match(all.said, /^your devices get build 8 of mehd too$/m);
  assert.deepEqual(all.left, []);
  const refused = await didWith(['run', 'linux'], { ...follows, 'scripts/give.sh': 'exit 4' });
  assert.equal(refused.status, 0, refused.said);
  assert.match(refused.said, /^so not every device has the new mehd$/m);
  assert.match(refused.said, /^opened$/m);
});

test('a change to the gateway is tried with a mehd of its kind only', async () => {
  const app = ['cargo build --locked -p meh-app', 'cargo build --locked -p meh-speech'];
  const same = await didWith(['run', 'linux', '--mehd']);
  assert.equal(same.status, 0, same.said);
  assert.deepEqual(same.did, ['mehd MADE linux-x64', 'steps', 'give --runs MADE', 'set MADE MADE/mehd-linux-x64', 'give MADE', ...app]);
  assert.deepEqual(same.left, []);
  const mac = await didWith(['run', 'linux', '--mehd'], { gateway: 'darwin-arm64' });
  assert.deepEqual(mac.did, ['mehd MADE linux-x64', 'steps', 'give --runs MADE', 'mehd MADE darwin-arm64', 'set MADE MADE/mehd-darwin-arm64', 'give MADE', ...app]);
  const refused = await didWith(['run', 'linux', '--mehd'], { 'scripts/give.sh': 'exit 4' });
  assert.equal(refused.status, 4);
  assert.deepEqual(refused.did, ['mehd MADE linux-x64', 'steps']);
  assert.deepEqual(refused.left, []);
});

test('an install has a mehd for every kind of device, in a folder of its own', async () => {
  const mehd = await didWith(['install', 'mehd']);
  assert.equal(mehd.status, 0, mehd.said);
  assert.deepEqual(mehd.did, ['mehd --release MADE', 'steps', `set MADE ${EVERY}`, 'install MADE']);
  const both = await didWith(['install', 'linux']);
  assert.deepEqual(both.did.slice(3), ['package MADE/mehd-linux-x64 MADE', 'install MADE/meh-linux-x64.tar.gz', 'install MADE']);
  assert.deepEqual([...mehd.left, ...both.left], []);
});

test("a database step that main doesn't have goes to no device", async () => {
  const { status, did } = await didWith(['install', 'mehd'], { 'scripts/steps.sh': 'echo "so no later meh could open it" >&2; exit 1' });
  assert.equal(status, 1);
  assert.deepEqual(did, ['mehd --release MADE']);
});

test('tests started by a git hook work in their own folders, not in its repository', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-hook-'));
  try {
    const program = async (path, does) => {
      await mkdir(dirname(join(folder, path)), { recursive: true });
      await writeFile(join(folder, path), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    };
    await copyFile(DEV, join(folder, 'dev'));
    for (const path of ['scripts/packages.sh', 'bin/pkg-config', 'bin/cargo-nextest']) await program(path, '');
    await program('bin/mise', 'shift 2\nexec "$@"');
    await program('bin/node', '[ "$1" != scripts/checks.mjs ] || env | grep ^GIT_ || true');
    const byGit = { GIT_DIR: '/a/.git', GIT_WORK_TREE: '/a', GIT_INDEX_FILE: '/a/index', GIT_COMMON_DIR: '/a/.git', GIT_PREFIX: 'b/' };
    const env = { PATH: `${join(folder, 'bin')}:/usr/bin:/bin`, ...byGit };
    assert.equal(execFileSync('sh', [join(folder, 'dev'), 'test'], { env, encoding: 'utf8' }), '');
  } finally {
    await rm(folder, { recursive: true });
  }
});
