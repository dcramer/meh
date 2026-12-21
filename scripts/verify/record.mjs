import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export const NEEDED = ['inspect', 'command', 'app', 'update'];
export const NOT_TRIED = [
  "Apple's signature and notarization. ./dev release mac checks them where it builds",
  'Installing or opening the Mac apps, the Windows app, and anything for Linux on ARM',
  'Real agent accounts, microphones and graphics cards',
];
const FINE = ['passed', 'not applicable'];
const FILE = 'results.json';

export const sumOf = (file) => (existsSync(file) ? createHash('sha256').update(readFileSync(file)).digest('hex') : null);
export const sumsIn = (folder) => Object.fromEntries(['release.txt', 'release.txt.sig', 'install', 'notice'].map((name) => [name, sumOf(join(folder, name))]));

export const read = (report) => (existsSync(join(report, FILE)) ? JSON.parse(readFileSync(join(report, FILE), 'utf8')) : undefined);
export const write = (report, record) => writeFileSync(join(report, FILE), `${JSON.stringify(record, null, 2)}\n`);

export const whatsWrong = (record, needed = NEEDED) => needed.flatMap((scenario) => {
  const checks = record?.checks[scenario] ?? [];
  if (!checks.length) return [`${scenario} never ran`];
  return checks.filter(({ outcome }) => !FINE.includes(outcome)).map(({ name, outcome }) => `${scenario}: ${name} (${outcome})`);
});

export const whyNotToOffer = (record, { released, notice }) => {
  if (!record) return ['nobody verified it: ./dev release verify'];
  if (record.sums['release.txt'] !== released) return ["what's published isn't what was verified"];
  if (record.sums.notice !== notice) return ["this notice isn't the one that was verified"];
  return whatsWrong(record);
};

if (process.argv[1] === import.meta.filename) {
  const [report, released, notice] = process.argv.slice(2);
  const why = whyNotToOffer(read(report), { released: sumOf(released), notice: sumOf(notice) });
  if (why.length) {
    console.error(why.join('\n'));
    process.exit(1);
  }
}
