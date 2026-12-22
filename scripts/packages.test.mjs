import assert from 'node:assert/strict';
import { execFile, execFileSync, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';

const root = resolve(import.meta.dirname, '..');
const FOLDERS = ['web/conversation', 'web/site'];
const NPM = `#!/bin/sh
echo "$2" >> "$INSTALLS"
[ -z "\${NPM_FAILS:-}" ] || exit 1
rm -rf "$2/node_modules"
sleep 0.2
cp -R "$2/\${NPM_INSTALLS:-installed-here}" "$2/node_modules"
`;

function worktree(context) {
  const folder = fs.mkdtempSync(join(tmpdir(), 'meh-packages-'));
  context.after(() => fs.rmSync(folder, { recursive: true }));
  const write = (file, text, options) => {
    fs.mkdirSync(join(folder, file, '..'), { recursive: true });
    fs.writeFileSync(join(folder, file), text, options);
  };
  for (const file of ['scripts/packages.sh', 'scripts/packages-to-install.mjs']) fs.cpSync(join(root, file), join(folder, file));
  write('bin/npm', NPM, { mode: 0o755 });
  write('installs', '');

  const lock = (web, version) => {
    const needed = { 'node_modules/needed': { version, integrity: `sha512-${version}` } };
    const own = { 'node_modules/for-this-system': { version, optional: true, os: [process.platform], cpu: [process.arch] } };
    const elsewhere = { 'node_modules/for-another-system': { version, optional: true, os: ['none'] } };
    write(`${web}/package-lock.json`, JSON.stringify({ packages: { '': { name: web }, ...needed, ...own, ...elsewhere } }));
    const install = (to, packages) => {
      write(`${web}/${to}/.package-lock.json`, JSON.stringify({ packages }));
      for (const name of Object.keys(packages)) write(`${web}/${name.replace('node_modules', to)}/package.json`, JSON.stringify({ version }));
    };
    install('installed-here', { ...needed, ...own });
    install('without-own', needed);
  };
  FOLDERS.forEach((web) => lock(web, '1.0.0'));

  const env = { ...process.env, PATH: `${join(folder, 'bin')}:${process.env.PATH}`, INSTALLS: join(folder, 'installs') };
  const script = join(folder, 'scripts/packages.sh');
  return {
    write,
    read: (file) => fs.readFileSync(join(folder, file), 'utf8'),
    lock,
    run: (more) => spawnSync(script, { env: { ...env, ...more }, encoding: 'utf8' }),
    runAlongside: () => promisify(execFile)(script, { env }),
    installs: () => fs.readFileSync(env.INSTALLS, 'utf8').split('\n').filter(Boolean),
  };
}

test('a new npm package waits three days, wherever there\'s a lockfile', () => {
  const listed = execFileSync('git', ['ls-files', '*package-lock.json'], { cwd: root, encoding: 'utf8' });
  const folders = listed.split('\n').filter(Boolean).map((file) => join(file, '..'));
  assert.ok(folders.length > 0);
  for (const folder of folders) {
    const settings = join(root, folder, '.npmrc');
    assert.ok(fs.existsSync(settings), `${folder} has no .npmrc`);
    assert.match(fs.readFileSync(settings, 'utf8'), /^min-release-age=3$/m, folder);
  }
});

test('packages are installed when they\'re missing or from another lockfile, and only then', (context) => {
  const { lock, run, installs } = worktree(context);
  assert.equal(run().status, 0);
  assert.deepEqual(installs(), FOLDERS);

  const again = run();
  assert.equal(again.status, 0);
  assert.equal(again.stdout, '');
  assert.deepEqual(installs(), FOLDERS);

  lock('web/site', '1.0.1');
  assert.equal(run().status, 0);
  assert.equal(run().status, 0);
  assert.deepEqual(installs(), [...FOLDERS, 'web/site']);
});

test('packages are installed when npm wrote down new ones without installing them', (context) => {
  const { write, read, lock, run, installs } = worktree(context);
  assert.equal(run().status, 0);
  lock('web/site', '1.0.1');
  write('web/site/node_modules/.package-lock.json', read('web/site/installed-here/.package-lock.json'));
  assert.equal(run().status, 0);
  assert.deepEqual(installs(), [...FOLDERS, 'web/site']);
});

test('a failed install says which folder, and is tried again', (context) => {
  const { run, installs } = worktree(context);
  const failed = run({ NPM_FAILS: 'yes' });
  assert.equal(failed.status, 1);
  assert.match(failed.stderr, /^npm ci failed in web\/conversation$/m);

  assert.equal(run().status, 0);
  assert.deepEqual(installs(), ['web/conversation', ...FOLDERS]);
});

test('an install without this system\'s own package fails, and is tried again', (context) => {
  const { run, installs } = worktree(context);
  const partial = run({ NPM_INSTALLS: 'without-own' });
  assert.equal(partial.status, 1);
  assert.match(partial.stderr, /^npm ci in web\/conversation left out packages/m);

  assert.equal(run().status, 0);
  assert.deepEqual(installs(), ['web/conversation', ...FOLDERS]);
});

test('a lockfile that can\'t be read isn\'t taken for one that\'s installed', (context) => {
  const { write, run } = worktree(context);
  assert.equal(run().status, 0);
  write('web/site/package-lock.json', '<<<<<<< HEAD');
  assert.notEqual(run().status, 0);
});

test('two at once install once', async (context) => {
  const { runAlongside, installs } = worktree(context);
  await Promise.all([runAlongside(), runAlongside()]);
  assert.deepEqual(installs(), FOLDERS);
});
