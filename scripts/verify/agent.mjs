import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '../..');
const LOOK = join(root, 'scripts/look');
const FROM_A_FILE = /^(?:import|export|\}).*?from '(\.[^']+)';$|^import '(\.[^']+)';$/gm;

export const tar = (...args) => execFileSync('tar', ['-cf', '-', ...args], { maxBuffer: 1 << 29 });

function needs(file, found = new Set()) {
  if (found.has(file)) return found;
  found.add(file);
  for (const [, from, only] of readFileSync(file, 'utf8').matchAll(FROM_A_FILE)) needs(resolve(dirname(file), from ?? only), found);
  return found;
}

export function pretendAgent() {
  const outside = [...needs(join(LOOK, 'claude.mjs'))].filter((file) => !file.startsWith(`${LOOK}/`));
  const types = outside.map((file) => join(dirname(file), 'package.json')).filter(existsSync);
  const files = [...outside, ...types].map((file) => relative(root, file));
  return {
    sets: readFileSync(join(import.meta.dirname, 'pretend-agent.sh')),
    brings: tar('-C', root, 'scripts/look', 'crates/meh-extensions/examples', ...new Set(files)),
  };
}
