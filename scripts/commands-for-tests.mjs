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
  const manifest = readFileSync(resolve(root, `extensions/${extension}/plugin.json`), 'utf8');
  const { account, agent } = JSON.parse(manifest).extensions['tools.meh'];
  return [...Object.entries(account?.commands ?? {}), ...(agent ? [[extension, agent.program]] : [])];
};

rmSync(here, { recursive: true, force: true });
mkdirSync(here, { recursive: true });
const readJson = async (url) => {
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
  return answer.json();
};

const installFromNpm = async (name, npm, since, folder) => {
  const { time } = await readJson(`https://registry.npmjs.org/${npm.replace('/', '%2f')}`);
  const settledBy = new Date(Date.parse(time[since]) + 10 * 60_000).toISOString();
  const coming = `${folder}.coming`;
  rmSync(coming, { recursive: true, force: true });
  mkdirSync(coming, { recursive: true });
  writeFileSync(resolve(coming, 'package.json'), '{"private":true}');
  const quietly = ['--ignore-scripts', '--no-audit', '--no-fund', '--omit=dev', '--registry=https://registry.npmjs.org'];
  execFileSync('npm', ['install', ...quietly, '--before', settledBy, `${npm}@${since}`], { cwd: coming });
  const starts = `exec "${process.execPath}" "${folder}/node_modules/.bin/${name}" "$@"`;
  writeFileSync(resolve(coming, 'start'), `#!/bin/sh\n${starts}\n`, { mode: 0o755 });
  rmSync(folder, { recursive: true, force: true });
  renameSync(coming, folder);
};

for (const [name, { npm, since, version, get }] of ['sentry', 'github', 'pi'].flatMap(programsOf)) {
  if (npm) {
    const folder = resolve(all, `${name}-${since}-npm-${process.version}`);
    const program = resolve(folder, 'start');
    if (!existsSync(program)) {
      console.log(`getting ${name} ${since}, once for all worktrees`);
      await installFromNpm(name, npm, since, folder);
    }
    const now = new Date();
    utimesSync(folder, now, now);
    symlinkSync(program, resolve(here, name));
    continue;
  }
  const { url, sha256, file } = get[system];
  const folder = resolve(all, `${name}-${version}-${sha256.slice(0, 12)}`);
  const program = resolve(folder, name);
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
    if (file) execFileSync('tar', ['-xf', got, '-C', coming, file]);
    const its = file ? resolve(coming, file) : got;
    chmodSync(its, 0o755);
    renameSync(its, program);
    rmSync(coming, { recursive: true });
  }
  const now = new Date();
  utimesSync(folder, now, now);
  symlinkSync(program, resolve(here, name));
}
