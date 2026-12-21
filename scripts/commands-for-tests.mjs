#!/usr/bin/env node
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const [all] = process.argv.slice(2);
const here = resolve(root, 'agents/commands');
const manifest = JSON.parse(readFileSync(resolve(root, 'crates/meh-extensions/extensions/sentry/plugin.json'), 'utf8'));
const system = `${process.platform}-${process.arch}`;

rmSync(here, { recursive: true, force: true });
mkdirSync(here, { recursive: true });
for (const [name, { version, get }] of Object.entries(manifest.extensions['tools.meh'].commands)) {
  const { url, sha256 } = get[system];
  const program = resolve(all, `${name}-${version}-${sha256.slice(0, 12)}`, name);
  if (!existsSync(program)) {
    console.log(`getting ${name} ${version}, once for all worktrees`);
    const answer = await fetch(url);
    if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
    const bytes = Buffer.from(await answer.arrayBuffer());
    const found = createHash('sha256').update(bytes).digest('hex');
    if (found !== sha256) throw new Error(`${url} is ${found}`);
    mkdirSync(dirname(program), { recursive: true });
    writeFileSync(`${program}.coming`, bytes, { mode: 0o755 });
    renameSync(`${program}.coming`, program);
  }
  const now = new Date();
  utimesSync(dirname(program), now, now);
  symlinkSync(program, resolve(here, name));
}
