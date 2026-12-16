import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import { join, resolve } from 'node:path';

const HOUR = 60 * 60 * 1000;
const RECENT = 2 * HOUR;
const BUSY = 75;
const ENOUGH_FREE = 30 * 2 ** 30;

const entries = (folder) => (fs.existsSync(folder) ? fs.readdirSync(folder) : []);

function measure(folder) {
  let newest = 0;
  let size = 0;
  for (const name of fs.readdirSync(folder, { recursive: true })) {
    const about = fs.lstatSync(join(folder, name), { throwIfNoEntry: false });
    if (!about?.isFile()) continue;
    newest = Math.max(newest, about.mtimeMs);
    if (about.nlink === 1) size += about.blocks * 512;
  }
  return { folder, size, newest: newest || fs.lstatSync(folder).mtimeMs };
}

function builds(debug, crates) {
  const alike = new Map();
  const add = (kind, folder) => alike.set(kind, [...(alike.get(kind) ?? []), folder]);
  for (const name of crates) {
    const all = join(debug, 'build', name);
    for (const unit of entries(all)) {
      const made = entries(join(all, unit, 'out')).filter((file) => !/\.(o|txt)$/.test(file));
      add([name, ...made.map((file) => file.replace(`-${unit}`, '')).sort()].join(), join(all, unit));
    }
  }
  const incremental = join(debug, 'incremental');
  for (const name of entries(incremental)) add(`incremental ${name.replace(/-[^-]*$/, '')}`, join(incremental, name));
  return [...alike.values()];
}

export function outdated(debug, crates, now) {
  return builds(debug, crates).flatMap((alike) => {
    const [, ...older] = alike.map(measure).sort((a, b) => b.newest - a.newest);
    return older.filter(({ newest }) => now - newest > RECENT);
  });
}

const locks = (folder) => entries(folder).filter((name) => /^\.cargo.*lock$/.test(name)).map((name) => join(folder, name));

export function whileNothingBuilds(folder, command, others = []) {
  const held = [...locks(folder), ...others].flatMap((lock) => ['flock', '--nonblock', '--conflict-exit-code', String(BUSY), lock]);
  const [program, ...rest] = [...held, ...command];
  const { status, error } = spawnSync(program, rest, { stdio: 'inherit' });
  if (error) throw error;
  return status;
}

const gigabytes = (bytes) => `${(bytes / 2 ** 30).toFixed(1)} GB`;

function clean(target, isOnlyChecking) {
  const crates = entries(resolve(target, '../crates'));
  const old = outdated(join(target, 'debug'), crates, Date.now());
  const size = old.reduce((all, one) => all + one.size, 0);
  if (!isOnlyChecking) for (const { folder } of old) fs.rmSync(folder, { recursive: true });
  console.log(`${isOnlyChecking ? 'would delete' : 'deleted'} ${old.length} outdated builds, ${gigabytes(size)}`);
}

function removeStaged(target, isOnlyChecking) {
  const staged = join(target, 'staged');
  if (!fs.existsSync(staged)) return;
  const { size } = measure(staged);
  const { bavail, bsize } = fs.statfsSync(staged);
  if (bavail * bsize >= ENOUGH_FREE) {
    return console.log(`left target/staged, ${gigabytes(size)}, so the next ./dev test --staged is quick`);
  }
  const remove = isOnlyChecking ? ['true'] : ['rm', '-rf', staged];
  const status = whileNothingBuilds(join(staged, 'build/debug'), remove, [join(staged, 'lock')]);
  if (status === BUSY) return console.log('left target/staged, which is in use');
  if (status !== 0) process.exit(status);
  console.log(`${isOnlyChecking ? 'would delete' : 'deleted'} what ./dev test --staged built, ${gigabytes(size)}`);
}

if (process.argv[1] === import.meta.filename) {
  const target = resolve(import.meta.dirname, '../target');
  const options = process.argv.slice(2);
  const isOnlyChecking = options.includes('--check');
  if (options.includes('--held')) {
    clean(target, isOnlyChecking);
  } else {
    const again = [process.execPath, import.meta.filename, '--held', ...options];
    const status = whileNothingBuilds(join(target, 'debug'), again);
    if (status === BUSY) {
      console.error('a build is running, so nothing was deleted. Try again when it has ended');
      process.exit(1);
    }
    if (status !== 0) process.exit(status);
    removeStaged(target, isOnlyChecking);
  }
}
