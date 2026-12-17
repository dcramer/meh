import { execFile, execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import { availableParallelism } from 'node:os';
import { join, relative, resolve } from 'node:path';
import { promisify } from 'node:util';

const root = resolve(import.meta.dirname, '..');
const run = promisify(execFile);
const folders = (folder) => (fs.existsSync(folder) ? fs.readdirSync(folder, { withFileTypes: true }).filter((one) => one.isDirectory()).map(({ name }) => name) : []);

function link(from, to) {
  fs.mkdirSync(to, { recursive: true });
  for (const one of fs.readdirSync(from, { withFileTypes: true })) {
    if (one.isDirectory()) link(join(from, one.name), join(to, one.name));
    else fs.linkSync(join(from, one.name), join(to, one.name));
  }
}

function take(from, to) {
  const isBuiltByScript = fs.existsSync(join(from, 'run'));
  for (const part of folders(from)) {
    if (part === 'out' && !isBuiltByScript) link(join(from, part), join(to, part));
    else fs.cpSync(join(from, part), join(to, part), { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
  }
}

export function compiler() {
  const sysroot = execFileSync('rustc', ['--print', 'sysroot'], { cwd: root, encoding: 'utf8' }).trim();
  const targets = join(sysroot, 'lib/rustlib');
  const parts = folders(targets).flatMap((target) => (fs.existsSync(join(targets, target, 'lib')) ? fs.readdirSync(join(targets, target, 'lib')) : []));
  const comesWithRust = new Set(parts.map((file) => file.replace(/^lib|\.[a-z]+$/g, '')));
  const known = new Map();
  const ask = async (file) => {
    const { stdout } = await run(join(sysroot, 'bin/rustc'), ['-Z', 'ls=root', file], { env: { ...process.env, RUSTC_BOOTSTRAP: '1' }, maxBuffer: 1 << 26 });
    const [, name, hash] = stdout.match(/^name (\S+)\nhash (\S+)/m);
    const needs = [...stdout.matchAll(/^\d+ (\S+) hash (\S+)/gm)].map(([, needed, copy]) => [needed, copy]);
    return { name, hash, needs: needs.filter(([needed]) => !comesWithRust.has(needed)) };
  };
  return (file) => {
    const { ino } = fs.statSync(file);
    if (!known.has(ino)) known.set(ino, ask(file).catch(() => undefined));
    return known.get(ino);
  };
}

function unitsIn(target, ours) {
  const profiles = ['debug', ...folders(target).map((name) => join(name, 'debug'))];
  return profiles.flatMap((profile) => {
    const names = folders(join(target, profile, 'build')).filter((name) => !ours.includes(name));
    return names.flatMap((name) => folders(join(target, profile, 'build', name)).map((unit) => join(profile, 'build', name, unit)));
  });
}

async function librariesOf(units, target, read) {
  const found = [];
  const left = [...units];
  const reader = async () => {
    for (let unit = left.pop(); unit; unit = left.pop()) {
      const out = join(target, unit, 'out');
      const file = fs.existsSync(out) && fs.readdirSync(out).find((name) => /^lib.*\.(rmeta|so|dylib)$/.test(name));
      if (file) found.push({ unit, library: await read(join(out, file)) });
    }
  };
  await Promise.all(Array.from({ length: availableParallelism() }, reader));
  return found;
}

function withoutTheirCopies(libraries, linked) {
  const refused = new Set(libraries.filter(({ library }) => !library).map(({ unit }) => unit));
  const offered = new Map(libraries.filter(({ library }) => library).map((one) => [one.library.name, one]));
  const copy = (name) => linked.get(name) ?? offered.get(name)?.library.hash;
  for (let before = -1; before !== refused.size; ) {
    before = refused.size;
    for (const [name, { unit, library }] of offered) {
      if (library.needs.every(([needed, hash]) => copy(needed) === hash)) continue;
      refused.add(unit);
      offered.delete(name);
    }
  }
  return { refused, offered };
}

export async function warm(sources, to, ours, read) {
  if (unitsIn(to, []).length) return 0;
  const linked = new Map();
  let taken = 0;
  const fullestFirst = sources.map((from) => ({ from, units: unitsIn(from, ours) })).sort((a, b) => b.units.length - a.units.length);
  for (const { from, units } of fullestFirst) {
    const missing = units.filter((unit) => !fs.existsSync(join(to, unit)) && fs.existsSync(join(from, unit, 'fingerprint')));
    const { refused, offered } = withoutTheirCopies(await librariesOf(missing, from, read), linked);
    for (const [name, { library }] of offered) linked.set(name, library.hash);
    for (const unit of missing.filter((unit) => !refused.has(unit))) {
      try {
        take(join(from, unit), join(to, unit));
        taken += 1;
      } catch (error) {
        fs.rmSync(join(to, unit), { recursive: true, force: true });
        if (error.code === 'EXDEV') break;
        if (error.code !== 'ENOENT') throw error;
      }
    }
  }
  return taken;
}

if (process.argv[1] === import.meta.filename) {
  const listed = execFileSync('git', ['worktree', 'list', '--porcelain'], { cwd: root, encoding: 'utf8' });
  const worktrees = [...listed.matchAll(/^worktree (.*)$/gm)].map(([, folder]) => folder);
  const ours = folders(join(root, 'crates'));
  const builds = [...new Set([root, ...worktrees])].flatMap((repo) => ['target', 'target/staged/build'].map((target) => join(repo, target)));
  const read = compiler();
  for (const to of builds.slice(0, 2)) {
    const taken = await warm(builds.filter((target) => target !== to), to, ours, read);
    if (taken) console.log(`linked ${taken} packages that were already compiled into ${relative(root, to)}`);
  }
}
