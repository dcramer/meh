#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const [all] = process.argv.slice(2);
const here = resolve(root, 'agents/commands');
const system = `${process.platform}-${process.arch}`;

const programsOf = (extension) => {
  const manifest = readFileSync(resolve(root, `crates/meh-extensions/extensions/${extension}/plugin.json`), 'utf8');
  const { commands = {}, agent } = JSON.parse(manifest).extensions['tools.meh'];
  return [...Object.entries(commands), ...(agent ? [[extension, { ...agent, isWhole: true }]] : [])];
};

rmSync(here, { recursive: true, force: true });
mkdirSync(here, { recursive: true });
for (const [name, { version, get, isWhole }] of ['sentry', 'github', 'pi'].flatMap(programsOf)) {
  const { url, sha256, file } = get[system];
  const folder = resolve(all, `${name}-${version}-${sha256.slice(0, 12)}`);
  const program = isWhole ? resolve(folder, 'whole', file) : resolve(folder, name);
  if (!existsSync(program)) {
    console.log(`getting ${name} ${version}, once for all worktrees`);
    const answer = await fetch(url);
    if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
    const bytes = Buffer.from(await answer.arrayBuffer());
    const found = createHash('sha256').update(bytes).digest('hex');
    if (found !== sha256) throw new Error(`${url} is ${found}`);
    const coming = resolve(folder, 'coming');
    rmSync(coming, { recursive: true, force: true });
    mkdirSync(coming, { recursive: true });
    const got = resolve(coming, 'got');
    writeFileSync(got, bytes);
    if (isWhole) {
      const whole = resolve(coming, 'whole');
      mkdirSync(whole);
      execFileSync('tar', ['-xf', got, '-C', whole]);
      renameSync(whole, resolve(folder, 'whole'));
    } else {
      if (file) execFileSync('tar', ['-xf', got, '-C', coming, file]);
      const its = file ? resolve(coming, file) : got;
      chmodSync(its, 0o755);
      renameSync(its, program);
    }
    rmSync(coming, { recursive: true });
  }
  const now = new Date();
  utimesSync(folder, now, now);
  symlinkSync(program, resolve(here, name));
}
