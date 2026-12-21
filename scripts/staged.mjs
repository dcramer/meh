import { execFileSync } from 'node:child_process';
import { lstatSync } from 'node:fs';
import { resolve } from 'node:path';

const listed = (folder, ...args) => execFileSync('git', [...args, '-z'], { cwd: folder, encoding: 'utf8', maxBuffer: 1 << 28 }).split('\0').filter(Boolean);

export const whatsStaged = (folder) => listed(folder, 'diff', '--cached', '--name-only', '--no-renames');

export const whatIsnt = (folder) => [...new Set([...listed(folder, 'diff', '--name-only', '--no-renames'), ...listed(folder, 'ls-files', '--others', '--exclude-standard')])];

function lastWritten(folder, name) {
  const { ino, size, mode, mtimeNs } = lstatSync(resolve(folder, name), { bigint: true, throwIfNoEntry: false }) ?? {};
  return [ino, size, mode, mtimeNs].join(' ');
}

export function watched(folder) {
  const now = () => new Map(listed(folder, 'ls-files', '--cached', '--others', '--exclude-standard').map((name) => [name, lastWritten(folder, name)]));
  const before = now();
  return () => {
    const after = now();
    const edited = [...new Set([...before.keys(), ...after.keys()])].filter((name) => before.get(name) !== after.get(name));
    return [...new Set([...edited, ...whatIsnt(folder)])];
  };
}

export const some = (names) => [...names.slice(0, 10).map((name) => `  ${name}`), ...(names.length > 10 ? [`  and ${names.length - 10} more`] : [])].join('\n');
