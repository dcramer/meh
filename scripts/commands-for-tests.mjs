#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';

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

const emptied = (folder) => {
  rmSync(folder, { recursive: true, force: true });
  mkdirSync(folder, { recursive: true });
  return folder;
};

const installFromNpm = async (name, npm, since, folder) => {
  const { time } = await readJson(`https://registry.npmjs.org/${npm.replace('/', '%2f')}`);
  const settledBy = new Date(Date.parse(time[since]) + 10 * 60_000).toISOString();
  const coming = emptied(`${folder}.coming`);
  writeFileSync(resolve(coming, 'package.json'), '{"private":true}');
  const quietly = ['--ignore-scripts', '--no-audit', '--no-fund', '--omit=dev', '--registry=https://registry.npmjs.org'];
  execFileSync('npm', ['install', ...quietly, '--before', settledBy, `${npm}@${since}`], { cwd: coming });
  const starts = `exec "${process.execPath}" "${folder}/node_modules/.bin/${name}" "$@"`;
  writeFileSync(resolve(coming, 'start'), `#!/bin/sh\n${starts}\n`, { mode: 0o755 });
  rmSync(folder, { recursive: true, force: true });
  renameSync(coming, folder);
};

const getFromGitHub = async (name, repository, since, file, folder) => {
  const named = file[system].replaceAll('${VERSION}', since);
  const releases = await readJson(`https://api.github.com/repos/${repository}/releases?per_page=100`);
  const asset = releases.flatMap(({ assets }) => assets).find((its) => its.name === named);
  if (!asset) throw new Error(`no release of ${repository} has ${named}`);
  const answer = await fetch(asset.browser_download_url);
  if (!answer.ok) throw new Error(`${asset.browser_download_url} answered ${answer.status}`);
  const bytes = Buffer.from(await answer.arrayBuffer());
  const found = `sha256:${createHash('sha256').update(bytes).digest('hex')}`;
  if (found !== asset.digest) throw new Error(`${named} is ${found}`);
  const coming = emptied(`${folder}.coming`);
  const got = resolve(coming, named);
  writeFileSync(got, bytes);
  const unpacked = emptied(resolve(coming, 'unpacked'));
  execFileSync('tar', ['-xf', got, '-C', unpacked]);
  const all = readdirSync(unpacked, { recursive: true }).map((path) => resolve(unpacked, path));
  const isIt = (path) => basename(path) === name && statSync(path).isFile() && statSync(path).mode & 0o111;
  renameSync(all.find(isIt), resolve(coming, 'start'));
  rmSync(unpacked, { recursive: true });
  rmSync(got);
  rmSync(folder, { recursive: true, force: true });
  renameSync(coming, folder);
};

for (const [name, { npm, github, since, file }] of ['sentry', 'github', 'pi'].flatMap(programsOf)) {
  const folder = resolve(all, `${name}-${since}-${npm ? `npm-${process.version}` : 'github'}`);
  const program = resolve(folder, 'start');
  if (!existsSync(program)) {
    console.log(`getting ${name} ${since}, once for all worktrees`);
    await (npm ? installFromNpm(name, npm, since, folder) : getFromGitHub(name, github, since, file, folder));
  }
  const now = new Date();
  utimesSync(folder, now, now);
  symlinkSync(program, resolve(here, name));
}
