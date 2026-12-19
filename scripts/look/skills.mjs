import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout } from 'node:timers/promises';

const FEW = {
  'pr-writer': 'Create or refresh reviewer-facing PR titles and descriptions. Use when opening a PR, updating its title or body, or preparing branch changes for review.',
  'ship-it': 'Checks, commits and pushes what you finished.',
  'write-tests': 'Writes tests the way we do, with one helper for each kind of wait. Use when a change has none, or a test only fails sometimes.',
};
const MANY = Object.fromEntries(Array.from({ length: 32 }, (_, at) => [`runbook-${at + 1}`, `What to do when service ${at + 1} is down.`]));
const TOO_BIG = 201 * 1024 * 1024;
const SLOW_MS = 8_000;
const repositories = { 'acme/skills': FEW, 'acme/runbooks': MANY, 'dana/dotfiles': null, 'acme/monorepo': null, 'acme/slow': FEW };

function archive(skills, version) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-look-skills-'));
  try {
    mkdirSync(join(folder, 'top'));
    for (const [name, about] of Object.entries(skills)) {
      const skill = join(folder, 'top', 'skills', name);
      mkdirSync(skill, { recursive: true });
      const changes = name === 'pr-writer' ? version : 1;
      writeFileSync(join(skill, 'SKILL.md'), `---\nname: ${name}\ndescription: ${about}\n---\nVersion ${changes}.\n`);
    }
    writeFileSync(join(folder, 'top', 'README.md'), 'Hello.\n');
    return execFileSync('tar', ['-czf', '-', '-C', folder, 'top'], { maxBuffer: 1 << 26 });
  } finally {
    rmSync(folder, { recursive: true });
  }
}

export async function answer(path, isSignedIn) {
  const [, repository, rest = ''] = /^\/repos\/([^/]+\/[^/]+)(\/.*)?$/.exec(path) ?? [];
  if (!(repository in repositories)) return undefined;
  const version = isSignedIn ? 2 : 1;
  if (!rest) return JSON.stringify({ full_name: repository, default_branch: 'main', permissions: { push: false } });
  if (rest.startsWith('/commits/')) return String(version).repeat(40);
  if (repository === 'acme/monorepo') return Buffer.alloc(TOO_BIG);
  if (repository === 'acme/slow') await setTimeout(SLOW_MS);
  return archive(repositories[repository] ?? {}, version);
}
