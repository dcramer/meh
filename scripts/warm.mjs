import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import { join, relative, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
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

export function warm(sources, to, ours) {
  if (fs.existsSync(join(to, 'build'))) return 0;
  let taken = 0;
  for (const from of sources) {
    for (const name of folders(join(from, 'build')).filter((name) => !ours.includes(name))) {
      for (const unit of folders(join(from, 'build', name))) {
        const [there, here] = [from, to].map((debug) => join(debug, 'build', name, unit));
        if (fs.existsSync(here) || !fs.existsSync(join(there, 'fingerprint'))) continue;
        try {
          take(there, here);
          taken += 1;
        } catch (error) {
          fs.rmSync(here, { recursive: true, force: true });
          if (error.code === 'EXDEV') break;
          if (error.code !== 'ENOENT') throw error;
        }
      }
    }
  }
  return taken;
}

if (process.argv[1] === import.meta.filename) {
  const listed = execFileSync('git', ['worktree', 'list', '--porcelain'], { cwd: root, encoding: 'utf8' });
  const worktrees = [...listed.matchAll(/^worktree (.*)$/gm)].map(([, folder]) => folder);
  const ours = folders(join(root, 'crates'));
  const builds = [...new Set([root, ...worktrees])].flatMap((repo) => ['target/debug', 'target/staged/build/debug'].map((debug) => join(repo, debug)));
  for (const to of builds.filter((debug) => debug.startsWith(join(root, 'target/')))) {
    const taken = warm(builds.filter((debug) => debug !== to), to, ours);
    if (taken) console.log(`linked ${taken} packages that were already compiled into ${relative(root, to)}`);
  }
}
