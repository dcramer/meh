import { execFileSync, spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const APP = 'meh-app';

const BUILT_INTO_NOTHING = [
  /^(\.agents|\.claude|\.githooks|\.github|brand|docs|rules|web\/site)\//,
  /^scripts\/(?!checks|keep-log|staged|warm)/,
  /^[^/]+\.md$/,
  /^(\.gitignore|LICENSE|deny\.toml|sgconfig\.yml)$/,
];
const ALSO_READ_BY = [
  { files: /^agents\//, crates: ['mehd'] },
  { files: /^web\/conversation\//, crates: [APP], browser: true },
  { files: /^crates\/meh-app\/assets\/licenses\.json$/, crates: ['meh-client'] },
];

export function cratesHere() {
  const said = execFileSync('cargo', ['metadata', '--no-deps', '--locked', '--format-version', '1'], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 });
  const ours = (all) => all.filter(({ path }) => path);
  return new Map(
    JSON.parse(said).packages.map(({ name, dependencies }) => [
      name,
      {
        builtFrom: ours(dependencies).filter(({ kind }) => kind !== 'dev').map((needed) => needed.name),
        testedWith: ours(dependencies).filter(({ kind }) => kind === 'dev').map((needed) => needed.name),
      },
    ]),
  );
}

function inside(name, crates, found = new Set()) {
  if (found.has(name)) return found;
  found.add(name);
  for (const needed of crates.get(name).builtFrom) inside(needed, crates, found);
  return found;
}

export function affected(changes, crates) {
  const everything = { crates: new Set(crates.keys()), browser: true };
  if (!changes) return everything;
  const changed = new Set();
  let browser = false;
  for (const file of changes) {
    const readers = ALSO_READ_BY.filter(({ files }) => files.test(file));
    for (const reader of readers) {
      reader.crates.forEach((name) => changed.add(name));
      browser ||= reader.browser ?? false;
    }
    const [, own] = file.match(/^crates\/([^/]+)\//) ?? [];
    if (crates.has(own)) changed.add(own);
    else if (!readers.length && !BUILT_INTO_NOTHING.some((files) => files.test(file))) return everything;
  }
  const uses = (name) => [name, ...crates.get(name).testedWith].some((part) => [...inside(part, crates)].some((one) => changed.has(one)));
  return { crates: new Set([...crates.keys()].filter(uses)), browser };
}

const running = new Set();
let stopping = false;

function stopAll() {
  stopping = true;
  for (const child of running) {
    try {
      process.kill(-child.pid);
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  }
}

class Failed extends Error {}

async function run(name, command, { cwd = root, keep = false } = {}) {
  if (stopping) throw new Failed(name);
  const began = Date.now();
  const child = spawn(command[0], command.slice(1), { cwd, detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
  running.add(child);
  let kept = '';
  let all = '';
  child.stdout.on('data', (data) => (keep ? (kept += data) : (all += data)));
  child.stderr.on('data', (data) => (all += data));
  const ended = await new Promise((done) => {
    child.on('error', (error) => done(error.message));
    child.on('close', (code, signal) => done(code === 0 ? '' : (signal ?? `exit code ${code}`)));
  });
  running.delete(child);
  if (stopping) throw new Failed(name);
  if (ended) {
    stopAll();
    console.log(`\n${all}\nfailed: ${name}, ${ended}\n> ${command.join(' ')}`);
    throw new Failed(name);
  }
  console.log(`  ok  ${name}  ${((Date.now() - began) / 1000).toFixed(1)} s`);
  return kept;
}

const together = async (jobs) => {
  const ends = await Promise.allSettled(jobs);
  const wrong = ends.find(({ status, reason }) => status === 'rejected' && !(reason instanceof Failed)) ?? ends.find(({ status }) => status === 'rejected');
  if (wrong) throw wrong.reason;
  return ends.map(({ value }) => value);
};

const quickChecks = () => [
  run('format', ['cargo', 'fmt', '--all', '--check']),
  run('no comments', ['web/conversation/node_modules/.bin/ast-grep', 'scan', '--no-ignore', 'hidden']),
  run('conversation types', ['npm', '--prefix', 'web/conversation', 'run', 'check']),
  run('conversation', ['npm', '--prefix', 'web/conversation', 'test']),
  run('site', ['npm', '--prefix', 'web/site', 'test']),
  run('scripts', ['node', '--test', ...['licenses/licenses', 'install', 'send', 'clean', 'checks', 'warm', 'hook', 'traces', 'look/look'].map((name) => `scripts/${name}.test.mjs`), 'agents/claude.test.mjs']),
  run('licenses', ['node', 'scripts/licenses/licenses.mjs', '--check']),
];

const has = (program) => {
  try {
    execFileSync('sh', ['-c', 'command -v "$1"', 'sh', program], { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
};

async function buildTests(crates) {
  if (!crates.size) return [];
  await run('clippy', ['cargo', 'clippy', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings']);
  if (crates.has(APP)) {
    if (has('x86_64-w64-mingw32-gcc')) {
      await run('clippy for Windows', ['cargo', 'clippy', '--locked', '-p', APP, '--target', 'x86_64-pc-windows-gnu', '--all-targets', '--', '-D', 'warnings']);
    } else console.log('skipped clippy for Windows, which needs x86_64-w64-mingw32-gcc');
  }
  const programs = [];
  for (const [name, which] of [
    ['tests built', ['--workspace', '--exclude', APP]],
    ['app tests built', ['-p', APP]],
  ]) {
    const isWanted = name.startsWith('app') ? crates.has(APP) : [...crates].some((one) => one !== APP);
    if (!isWanted) continue;
    const built = await run(name, ['cargo', 'test', '--locked', '--all-targets', '--no-run', '--message-format', 'json-render-diagnostics', ...which], { keep: true });
    for (const line of built.split('\n').filter(Boolean)) {
      const { reason, executable, profile, manifest_path, target } = JSON.parse(line);
      if (reason === 'compiler-artifact' && executable && profile.test) programs.push({ executable, folder: dirname(manifest_path), target: target.name });
    }
  }
  return programs.filter(({ folder }) => crates.has(folder.split('/').at(-1)));
}

async function check(changes) {
  const { crates, browser } = affected(changes, cratesHere());
  const programs = (await together([buildTests(crates), ...quickChecks()]))[0];
  const tests = programs.map(({ executable, folder, target }) => {
    const crate = folder.split('/').at(-1);
    return run(`tests of ${crate}${target.replaceAll('_', '-') === crate ? '' : ` (${target})`}`, [executable], { cwd: folder });
  });
  if (browser && has(process.env.CHROME || 'google-chrome')) tests.push(run('conversation in a browser', ['npm', '--prefix', 'web/conversation', 'run', 'test:browser']));
  else if (browser) console.log('skipped the browser tests, which need Chrome. CHROME can say where it is');
  await together(tests);
  const left = [...cratesHere().keys()].filter((name) => !crates.has(name));
  if (!browser) left.push('conversation in a browser');
  if (left.length) console.log(`not tested, since nothing in them changed: ${left.join(', ')}`);
}

if (process.argv[1] === import.meta.filename) {
  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
    process.on(signal, () => {
      stopAll();
      process.exitCode = 1;
    });
  }
  const [option, file] = process.argv.slice(2);
  const changes = option === '--changes' ? readFileSync(file, 'utf8').split('\n').filter(Boolean) : undefined;
  await check(changes).catch((error) => {
    if (!(error instanceof Failed)) throw error;
    process.exitCode = 1;
  });
}
