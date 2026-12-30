import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const read = (name) => readFileSync(join(root, name), 'utf8');
const locked = (tool, platform) => read('mise.lock').split(`[tools.${tool}."platforms.${platform}"]`)[1]?.match(/^checksum = "sha256:(.+)"$/m)[1];
const script = (name) => join(import.meta.dirname, `${name}.sh`);
const versionOf = (tool) => read('mise.toml').match(new RegExp(`^"?${tool}"? = (?:\\{ version = )?"([^"]+)"`, 'm'))[1];

test('what the workflows get themselves is what mise.toml lists', () => {
  const nextest = versionOf('cargo-nextest');
  const build = read('.github/workflows/build.yml');
  assert.ok(build.includes(`/cargo-nextest-${nextest}/cargo-nextest-${nextest}-x86_64-unknown-linux-gnu.tar.gz`));
  assert.ok(build.includes(locked('cargo-nextest', 'linux-x64')));
  const testflight = read('.github/workflows/testflight.yml');
  assert.ok(testflight.includes(`/download/${versionOf('xcodegen')}/xcodegen.zip`));
  assert.ok(testflight.includes(locked('xcodegen', 'macos-arm64')));
  assert.ok(read('scripts/upload-symbols.sh').includes(` sentry@${versionOf('npm:sentry')} `));
});

test('the lock has the version of every tool, so each is checked against its checksum', () => {
  const lock = read('mise.lock');
  const tools = read('mise.toml').split('[tools]\n')[1].split('\n\n')[0].split('\n').map((line) => line.match(/^("?[^" ]+"?) = (?:\{ version = )?"([^"]+)"/).slice(1));
  const wanted = [...tools, ['node', read('.node-version').trim()], ['rust', read('rust-toolchain.toml').match(/^channel = "(.+)"$/m)[1]]];
  for (const [tool, version] of wanted) {
    const has = lock.split(`[[tools.${tool}]]\nversion = "`)[1]?.split('"')[0];
    assert.ok(has?.startsWith(version), `mise.lock has ${tool} ${has}, not ${version}. Run: mise lock --platform linux-x64,linux-arm64,macos-arm64,macos-x64`);
  }
});

const tasks = [...read('mise.toml').matchAll(/^\[tasks\.(.+)\]$/gm)].map(([, name]) => name);

test('every task that something tells people to run is there', () => {
  const MISES_OWN = ['exec', 'install', 'lock', 'run', 'tasks', 'trust', 'x'];
  const told = execFileSync('git', ['grep', '-ohE', '(^|[`"\']|[Rr]un: |with )mise [a-z-]+', '--', '*.md', '*.sh', '*.mjs', '*.rs', '*.swift', ':!release-notes', ':!scripts/mise.test.mjs'], { cwd: root, encoding: 'utf8' });
  const named = new Set([...told.matchAll(/mise ([a-z-]+)$/gm)].map(([, name]) => name));
  assert.ok(named.has('test'));
  assert.deepEqual([...named].filter((name) => ![...tasks, ...MISES_OWN].includes(name)), []);
});

const skip = spawnSync('mise', ['--version']).status === 0 ? false : 'needs mise';

test("no task has the name of one of mise's own commands, which would run instead", { skip }, () => {
  const elsewhere = mkdtempSync(join(tmpdir(), 'meh-names-'));
  try {
    const taken = tasks.filter((name) => spawnSync('mise', [name, '--help'], { cwd: elsewhere, env: { ...process.env, MISE_CONFIG_DIR: elsewhere } }).status === 0);
    assert.deepEqual(taken, []);
  } finally {
    rmSync(elsewhere, { recursive: true });
  }
});

test("what a task starts for good has the shell's own settings, not mise's", { skip }, () => {
  const folder = realpathSync(mkdtempSync(join(tmpdir(), 'meh-task-')));
  try {
    writeFileSync(join(folder, 'mise.toml'), `[env]\nRUSTUP_TOOLCHAIN = "ours"\nJAVA_HOME = "/ours"\n_.path = "/ours/bin"\n[tools]\nnode = "${read('.node-version').trim()}"\n[tasks.open]\nusage = 'flag "--release"'\nrun = "${script('as-your-shell')} env"\n`);
    const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^(__MISE|MISE_(SHELL|TASK)|MISE_(CONFIG|PROJECT)_ROOT|MISE_ORIGINAL_CWD|RUSTUP_TOOLCHAIN|JAVA_HOME|usage_)/.test(name)));
    const mises = env.MISE_DATA_DIR ?? join(env.XDG_DATA_HOME ?? join(homedir(), '.local/share'), 'mise');
    const PATH = [...new Set(env.PATH.split(':'))].filter((at) => !at.startsWith(join(mises, '/'))).join(':');
    const seen = (more) => {
      const { status, stdout, stderr } = spawnSync('mise', ['run', 'open', '--release'], { cwd: folder, env: { ...env, PATH, MISE_TRUSTED_CONFIG_PATHS: folder, ...more }, encoding: 'utf8' });
      assert.equal(status, 0, stderr);
      assert.doesNotMatch(stdout, /=\/?ours|^usage_|^__MISE|^MISE_(TASK|PROJECT|CONFIG_ROOT)/m);
      return stdout.split('\n').filter((line) => /^(PATH|RUSTUP_TOOLCHAIN|JAVA_HOME|QUOTED)=/.test(line)).sort();
    };
    assert.deepEqual(seen({}), [`PATH=${PATH}`]);
    assert.deepEqual(seen({ RUSTUP_TOOLCHAIN: 'nightly', JAVA_HOME: '/mine', QUOTED: `it's "two"` }), ['JAVA_HOME=/mine', `PATH=${PATH}`, `QUOTED=it's "two"`, 'RUSTUP_TOOLCHAIN=nightly']);
  } finally {
    rmSync(folder, { recursive: true });
  }
});

test('nothing signs with the release key through mise', () => {
  const { status, stderr } = spawnSync(script('release-here'), ['draft'], { env: { ...process.env, MISE_TASK_NAME: 'release' }, encoding: 'utf8' });
  assert.notEqual(status, 0);
  assert.match(stderr, /^scripts\/release-here\.sh draft /m);
  assert.match(read('scripts/release-here.sh'), /unlock\(\) \{\n {2}\[ "\$\{MISE_TASK_NAME:-\}" != release \] \|\| fail/);
});
