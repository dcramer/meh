import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFile, mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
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
      mehd: 'scripts/mehd.sh',
      installer: 'scripts/install-built.sh',
      app: 'target/debug/meh-app',
    })) await program(path, `echo "${name}: $(command -v cargo)"`);
    for (const path of [SHELLS, MBXS, 'shell/node', 'shell/pkg-config']) await program(path);
    await program('shell/mbx', mbx ? mbx(join(folder, MBXS)) : 'exit 127');
    const said = execFileSync('sh', [join(folder, 'dev'), ...asked], {
      env: { PATH: `${join(folder, 'shell')}:/usr/bin:/bin`, MEH_VERSION: '0.1.0-dev.1', ...env },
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

test("a meh it installs or opens gets the shell's PATH, since a service keeps it", async () => {
  assert.deepEqual(await cargoSeenBy(['install', 'mehd'], { mbx: isSetUp }), { mehd: MBXS, installer: SHELLS });
  const system = process.platform === 'darwin' ? 'mac' : 'linux';
  const opened = await cargoSeenBy(['run', system], { mbx: isSetUp });
  assert.deepEqual(opened, { mehd: MBXS, app: SHELLS });
});
