import { createHash } from 'node:crypto';
import { existsSync, readFileSync, readdirSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

export const PARTS = {
  linux: {
    file: 'results.json',
    needed: ['inspect', 'command', 'app', 'update', 'windows', 'windows-update'],
    notTried: [
      "Apple's signature and notarization. scripts/package.sh checks them where it builds",
      'Installing or opening the Mac apps. ./dev release verify does that on a Mac',
      'Installing or opening anything for Linux on ARM',
      "A Windows that's activated, setting up mehd in WSL, and what SmartScreen says to a download",
      'Real agent accounts, microphones and graphics cards',
    ],
  },
  mac: {
    file: 'mac.json',
    needed: ['mac', 'mac-x64', 'mac-command', 'mac-update'],
    notTried: [
      'A real Intel Mac. The Intel app runs with Rosetta',
      'Updating the Intel app. Only the one for Apple silicon is updated',
      'Any macOS but the one in the VM, whose System Integrity Protection is off',
      'A second device, real agent accounts, microphones and real graphics cards',
    ],
  },
};
export const HERE = PARTS[process.platform === 'darwin' ? 'mac' : 'linux'];
const FINE = ['passed'];
const NEEDS_A_RELEASE_BEFORE = ['update', 'windows-update', 'mac-update'];

export const sumOf = (file) => createHash('sha256').update(readFileSync(file)).digest('hex');
export const sumsIn = (folder) => Object.fromEntries(readdirSync(folder).filter((name) => name !== 'build').sort().map((name) => [name, sumOf(join(folder, name))]));

export const listedIn = (text) => new Map([...text.matchAll(/^([0-9a-f]{64}) {2}(\S+)/gm)].map(([, sum, name]) => [name, sum]));
export const isAsListed = (folder, sums) => {
  const listed = listedIn(readFileSync(join(folder, 'release.txt'), 'utf8'));
  const wrong = [...listed].filter(([name, sum]) => sums[name] !== sum).map(([name]) => name);
  if (wrong.length) throw new Error(`release.txt lists another ${wrong.join(' and ')}, so nothing was tried`);
};

export const read = (report, { file } = HERE) => (existsSync(join(report, file)) ? JSON.parse(readFileSync(join(report, file), 'utf8')) : undefined);
export const write = (report, record, { file } = HERE) => {
  writeFileSync(join(report, `${file}.new`), `${JSON.stringify(record, null, 2)}\n`);
  renameSync(join(report, `${file}.new`), join(report, file));
};
export const forget = (report, scenarios) => {
  const record = read(report);
  if (!record?.checks) return;
  for (const name of scenarios) record.checks[name] = [{ name: `All of ${name}`, outcome: 'unfinished' }];
  write(report, record);
};

export const whatsWrong = (record, needed) => needed.flatMap((scenario) => {
  const checks = record?.checks[scenario] ?? [];
  if (!checks.length) return [`${scenario} never ran`];
  const isFine = ({ outcome }) => FINE.includes(outcome) || (outcome === 'not applicable' && NEEDS_A_RELEASE_BEFORE.includes(scenario) && !record.previous);
  return checks.filter((check) => !isFine(check)).map(({ name, outcome }) => `${scenario}: ${name} (${outcome})`);
});

export const whyNotToOffer = (report, { version, previous, onGitHub, notice }) => {
  const [linux, mac] = [PARTS.linux, PARTS.mac].map((part) => read(report, part));
  if (!linux) return ['nobody verified it: ./dev release verify'];
  if (!mac) return [`nobody verified its Mac apps: ./dev release verify on a Mac, and copy ${PARTS.mac.file} from there to ${report}`];
  const verified = { ...onGitHub, notice };
  const names = new Set([linux, mac].flatMap(({ sums }) => Object.keys(sums)).concat(Object.keys(verified)));
  return [['Linux', linux, PARTS.linux], ['the Mac', mac, PARTS.mac]].flatMap(([where, record, { needed }]) => {
    const others = [...names].filter((name) => !verified[name] || record.sums[name] !== verified[name]);
    if (record.version !== version) return [`${where} verified ${record.version}, not ${version}`];
    if (others.length) return [`${where} verified another ${others.join(' and ')} than what's here and on GitHub`];
    if (record.previous !== previous) return [`${where} updated from ${record.previous ?? 'nothing'}, and the release before this one is ${previous ?? 'none'}`];
    return whatsWrong(record, needed);
  });
};
