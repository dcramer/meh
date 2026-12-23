import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const VERSION = resolve(root, '.node-version');
const SUMS = resolve(root, 'agents/node.sums');
const FOR_A_DEVICE = /-(darwin|linux)-(arm64|x64)\.tar\.gz$/;
const NOT_ON_A_BARE_LINUX = 'libatomic.so';
const SETTLES_IN_MS = 3 * 24 * 60 * 60 * 1000;

async function get(url) {
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`${url} said ${answer.status}`);
  return Buffer.from(await answer.arrayBuffer());
}

export function newest(releases, line, now) {
  const isSettled = ({ date, security }) => security || now - Date.parse(date) >= SETTLES_IN_MS;
  const found = releases.find((release) => release.version.startsWith(`v${line}.`) && isSettled(release));
  if (!found) throw new Error(`there's no Node ${line}`);
  return found.version.slice(1);
}

async function startsOnABareLinux(at, name, sum) {
  const archive = await get(`${at}/${name}`);
  if (createHash('sha256').update(archive).digest('hex') !== sum) throw new Error(`${name} isn't the file its checksum is for`);
  const { status, stdout, stderr } = spawnSync('tar', ['-xzOf', '-', `${name.replace('.tar.gz', '')}/bin/node`], { input: archive, maxBuffer: 2 ** 30 });
  if (status !== 0) throw new Error(`couldn't unpack ${name}: ${stderr}`);
  if (stdout.includes(NOT_ON_A_BARE_LINUX)) throw new Error(`${name} needs ${NOT_ON_A_BARE_LINUX}, which a bare Ubuntu or Debian doesn't have, so Claude Code couldn't be installed there`);
}

export async function wanted(line, { dist = 'https://nodejs.org/dist', now = Date.now() } = {}) {
  const version = newest(JSON.parse(await get(`${dist}/index.json`)), line, now);
  const at = `${dist}/v${version}`;
  const sums = (await get(`${at}/SHASUMS256.txt`)).toString().split('\n').filter((sum) => FOR_A_DEVICE.test(sum));
  const forLinux = sums.map((sum) => sum.split(/\s+/)).filter(([, name]) => name.includes('-linux-'));
  await Promise.all(forLinux.map(([sum, name]) => startsOnABareLinux(at, name, sum)));
  return { version: `${version}\n`, sums: `${sums.join('\n')}\n` };
}

if (process.argv[1] === import.meta.filename) {
  const has = { version: readFileSync(VERSION, 'utf8'), sums: readFileSync(SUMS, 'utf8') };
  const [asked] = process.argv.slice(2);
  const isCheck = asked === '--check';
  const line = asked && !isCheck ? asked : has.version.split('.')[0];
  const { version, sums } = await wanted(line);
  const isCurrent = version === has.version && sums === has.sums;
  if (isCheck && !isCurrent) {
    console.error(`meh brings Node ${has.version.trim()}, and should bring ${version.trim()}. Run: node scripts/node.mjs`);
    process.exitCode = 1;
  } else if (!isCheck) {
    writeFileSync(VERSION, version);
    writeFileSync(SUMS, sums);
    const { status } = spawnSync('mise', ['lock', 'node'], { cwd: root, stdio: 'inherit' });
    process.exitCode = status ?? 1;
  }
}
