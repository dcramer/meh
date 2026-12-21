import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

const DEV = resolve(import.meta.dirname, '../dev');
const SHELLS = 'shell/cargo';
const MBXS = 'an mbx/bin/cargo';

async function cargoSeenBy(asked, { mbx, env } = {}) {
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
    })) await program(path, `echo "${name}: $(command -v cargo)"`);
    for (const path of [SHELLS, MBXS]) await program(path);
    await program('shell/mbx', mbx ? mbx(join(folder, MBXS)) : 'exit 127');
    const said = execFileSync('sh', [join(folder, 'dev'), ...asked], {
      env: { PATH: `${join(folder, 'shell')}:/usr/bin:/bin`, ...env },
      encoding: 'utf8',
    });
    return Object.fromEntries(said.trim().split('\n').map((line) => line.replace(`${folder}/`, '').split(': ')));
  } finally {
    await rm(folder, { recursive: true });
  }
}

const isSetUp = (cargo) => `[ "$*" = 'setup --status' ] && echo 'mbx setup is installed and current: ${cargo}'`;
const editorIsNot = (cargo) => `${isSetUp(cargo)}\necho 'rust-analyzer checks do not run through mbx'\nexit 1`;
const asksMise = (cargo) => `[ -z "\${MISE_SHELL-}\${MISE_CONFIG_FILE-}" ] || exit 1\n${isSetUp(cargo)}`;
const isNotSetUp = (cargo) => `echo 'mbx setup is not installed: ${cargo} is missing'\nexit 1`;

test("what builds uses mbx's cargo, whatever the shell has", async () => {
  assert.deepEqual(await cargoSeenBy(['send'], { mbx: isSetUp }), { send: MBXS });
  assert.deepEqual(await cargoSeenBy(['send'], { mbx: editorIsNot }), { send: MBXS });
  const env = { MISE_SHELL: 'zsh', MISE_CONFIG_FILE: '/mise.toml' };
  assert.deepEqual(await cargoSeenBy(['send'], { mbx: asksMise, env }), { send: MBXS });
});

test("without mbx, or before its setup, it's the shell's", async () => {
  assert.deepEqual(await cargoSeenBy(['send']), { send: SHELLS });
  assert.deepEqual(await cargoSeenBy(['send'], { mbx: isNotSetUp }), { send: SHELLS });
});

test("setup sees the shell's own", async () => {
  assert.deepEqual(await cargoSeenBy(['setup'], { mbx: isSetUp }), { setup: SHELLS });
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

test("setup asks for a newer sentry when what's here is too old to trace with", async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-sentry-'));
  const saidWith = async (version) => {
    await writeFile(join(folder, 'sentry'), `#!/bin/sh\necho ${version}\n`, { mode: 0o755 });
    const env = { ...process.env, PATH: `${folder}:${process.env.PATH}` };
    const { stdout } = spawnSync('sh', [resolve(import.meta.dirname, 'bootstrap.sh'), '--check'], { env, encoding: 'utf8' });
    return stdout.split('\n').find((line) => line.includes('sentry')).trim();
  };
  try {
    assert.match(await saidWith('0.47.0'), /^missing  sentry \d/);
    assert.match(await saidWith('99.10.0'), /^ok       sentry 99\.10\.0/);
  } finally {
    await rm(folder, { recursive: true });
  }
});

test("a build takes the DSN and both apps from this clone or else GitHub, unless the terminal has its own", async () => {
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
    await copyFile(resolve(import.meta.dirname, 'built-in.sh'), join(folder, 'scripts/built-in.sh'));
    for (const [name, does] of Object.entries({
      cargo: 'echo "${MEH_SENTRY_DSN:-no DSN}, ${MEH_GITHUB_APP:-no app}, ${MEH_SENTRY_APP:-no Sentry}"',
      gh: '[ -n "${SIGNED_IN:-}" ] && echo "its $3"',
      mbx: 'exit 127',
      'pkg-config': 'exit 0',
      uname: 'echo Linux',
    })) await writeFile(join(folder, 'programs', name), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    const kept = { 'meh.sentryDsn': 'https://kept@example.com/1', 'meh.githubApp': "kept it's $HOME", 'meh.sentryApp': 'kept' };
    assert.equal(builtWith({}), 'no DSN, no app, no Sentry');
    assert.match(said, /^building without MEH_SENTRY_DSN MEH_GITHUB_APP MEH_SENTRY_APP,/);
    assert.equal(builtWith(kept), "https://kept@example.com/1, kept it's $HOME, kept");
    assert.equal(said, '');
    assert.equal(builtWith(kept, { MEH_SENTRY_DSN: '' }), "no DSN, kept it's $HOME, kept");
    assert.equal(builtWith(kept, { MEH_GITHUB_APP: 'own app' }), 'https://kept@example.com/1, own app, kept');
    assert.equal(builtWith(kept, { MEH_SENTRY_APP: 'own' }), "https://kept@example.com/1, kept it's $HOME, own");
    execFileSync('git', ['init', '-q', folder]);
    const fromGitHub = 'its MEH_SENTRY_DSN, its MEH_GITHUB_APP, its MEH_SENTRY_APP';
    assert.equal(builtWith({}, { SIGNED_IN: 'yes' }), fromGitHub);
    assert.equal(builtWith({}), fromGitHub);
    assert.equal(said, '');
  } finally {
    await rm(folder, { recursive: true });
  }
});

test("the app that opens gets the real folder of what it carries, since Windows can't follow mbx's link to it", async () => {
  const folder = await realpath(await mkdtemp(join(tmpdir(), 'meh dev-')));
  try {
    for (const at of ['programs', 'scripts', 'cache']) await mkdir(join(folder, at));
    await symlink(join(folder, 'cache'), join(folder, 'target'));
    await copyFile(DEV, join(folder, 'dev'));
    await copyFile(resolve(import.meta.dirname, 'built-in.sh'), join(folder, 'scripts/built-in.sh'));
    for (const [path, does] of Object.entries({
      'scripts/version.sh': 'echo 0.1.0-dev.1',
      'scripts/mehd.sh': 'mkdir -p target/carried',
      'scripts/windows.sh': 'echo "$MEH_CARRIES, $MEH_CARRIES_VERSION"',
      'programs/mbx': 'exit 127',
      'programs/node': 'exit 0',
      'programs/uname': 'echo Linux',
    })) await writeFile(join(folder, path), `#!/bin/sh\n${does}\n`, { mode: 0o755 });
    const env = { PATH: `${join(folder, 'programs')}:/usr/bin:/bin`, GIT_CONFIG_GLOBAL: '/dev/null' };
    const said = execFileSync('sh', [join(folder, 'dev'), 'run', 'windows'], { env, encoding: 'utf8' });
    assert.equal(said.trim(), `${join(folder, 'cache/carried')}, 0.1.0-dev.1`);
  } finally {
    await rm(folder, { recursive: true });
  }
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
    await program('bin/node', '[ "$1" != scripts/checks.mjs ] || env | grep ^GIT_ || true');
    const byGit = { GIT_DIR: '/a/.git', GIT_WORK_TREE: '/a', GIT_INDEX_FILE: '/a/index', GIT_COMMON_DIR: '/a/.git', GIT_PREFIX: 'b/' };
    const env = { PATH: `${join(folder, 'bin')}:/usr/bin:/bin`, ...byGit };
    assert.equal(execFileSync('sh', [join(folder, 'dev'), 'test'], { env, encoding: 'utf8' }), '');
  } finally {
    await rm(folder, { recursive: true });
  }
});
