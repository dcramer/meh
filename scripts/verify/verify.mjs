import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { KEPT } from './guests.mjs';
import { macs } from './mac.mjs';
import { HERE, isAsListed, read, sumOf, sumsIn, whatsWrong, write } from './record.mjs';
import * as scenarios from './scenarios.mjs';
import { triesPage } from './pictures.mjs';
import { site } from './site.mjs';
import { windows, windowsUpdate } from './windows.mjs';

const SECONDS_FOR_THE_SITE = 900;
const root = resolve(import.meta.dirname, '../..');
const text = { type: 'string' };
const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { version: text, commit: text, keys: text, report: text, only: text, previous: text, last: text, installer: text, notes: text, 'written-notes': text, channel: { ...text, default: 'stable' }, 'nightly-keys': { ...text, default: '' }, unsigned: { type: 'boolean' }, here: { type: 'boolean', default: false }, 'site-until': text, 'site-notice': text },
});
const release = resolve(positionals[0]);
const { version, commit = '' } = values;
const report = resolve(values.report);
const known = process.platform === 'darwin' ? { ...macs, site } : { inspect, ...scenarios, windows, 'windows-update': windowsUpdate, site };
const chosen = Object.keys(known).filter((name) => values.only.split(',').includes(name));
if (chosen.length !== values.only.split(',').length) throw new Error(`don't know ${values.only}. There's ${Object.keys(known).join(', ')}`);

mkdirSync(report, { recursive: true });
const before = read(report);
const onlySite = chosen.length === 1 && chosen[0] === 'site';
const sums = onlySite ? before?.sums : sumsIn(release);
if (!sums) throw new Error('only what was verified can be compared with the site. Run mise release verify without site first');
if (!values.unsigned && !onlySite) isAsListed(release, sums);
const previous = values.last || (values.previous ? basename(resolve(values.previous)) : (onlySite && before.previous) || null);
const isSame = before?.commit === commit && before.previous === previous && JSON.stringify(before.sums) === JSON.stringify(sums);
const record = { version, commit, previous, sums, checks: isSame ? before.checks : {}, seconds: (isSame && before.seconds) || {}, pictures: (isSame && before.pictures) || {}, notTried: values.here ? HERE.notTriedOnGitHub : HERE.notTried, ...(values.here && { at: 'github' }) };
const longestFirst = Object.keys(known).sort((one, other) => other.length - one.length);
for (const old of readdirSync(report)) {
  const its = /\.(png|log)$/.test(old) && longestFirst.find((name) => old.startsWith(`${name}-`));
  if (its && (!isSame || chosen.includes(its))) {
    rmSync(join(report, old));
    delete record.pictures[old];
  }
}
for (const name of chosen) {
  record.checks[name] = [{ name: `All of ${name}`, outcome: 'unfinished' }];
  delete record.seconds[name];
}
write(report, record);

const about = (folder) => {
  const its = readFileSync(join(folder, 'release.txt'), 'utf8').match(/^mehd (\S+)\n/)[1];
  return { version: its, name: basename(folder), isNightly: its.includes('-dev.'), folder, mehd: sumOf(join(folder, 'mehd-linux-x64')) };
};
const note = (scenario, result) => {
  record.checks[scenario].splice(-1, 0, result);
  write(report, record);
  console.log(`${result.outcome.padEnd(14)} ${result.name}${result.why ? `: ${result.why}` : ''}`);
};

function inspect({ check }) {
  const said = execFileSync('docker', ['run', '--rm', '--network', 'none', '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges',
    '--user', `${process.getuid()}:${process.getgid()}`, '--env', 'HOME=/tmp', '--volume', `${root}/scripts:/scripts:ro`,
    '--volume', `${release}:/release:ro`, '--volume', `${resolve(values.installer)}:/install.sh:ro`, 'meh-verify',
    'node', '/scripts/verify/inspect.mjs', '/release', version, values.keys, '/install.sh', values.unsigned ? 'unsigned' : 'signed', values.channel, values['nightly-keys']], { encoding: 'utf8' });
  for (const line of said.trim().split('\n')) note('inspect', JSON.parse(line));
  if (values.notes) {
    return check('GitHub shows the release notes that are on main', () => {
      const [shown, written] = [values.notes, values['written-notes']].map((file) => readFileSync(file, 'utf8').replaceAll('\r', '').trim());
      if (!written || shown !== written) throw new Error(`they differ from release-notes/${version}.md`);
    });
  }
}

const run = async (scenario) => {
  let stuckAt;
  const check = async (name, does) => {
    if (stuckAt) return note(scenario, { name, outcome: 'blocked', why: `after: ${stuckAt}` });
    const began = Date.now();
    try {
      await does();
      note(scenario, { name, outcome: 'passed', why: '', seconds: Math.round((Date.now() - began) / 1000) });
    } catch (error) {
      if (known[scenario] !== site) stuckAt = name;
      note(scenario, { name, outcome: 'failed', why: error.message });
    }
  };
  try {
    await known[scenario]({
      releases: resolve(release, '..'),
      offered: values.channel === 'nightly' ? values.last : version,
      client: join(KEPT, 'client'),
      pictures: report,
      isHere: values.here,
      check,
      drew: (file, its) => {
        record.pictures[file] = its;
        write(report, record);
      },
      took: (what, seconds) => {
        record.seconds[scenario] = { ...record.seconds[scenario], [what]: seconds };
        write(report, record);
      },
      skip: (name, why) => note(scenario, { name, outcome: 'not applicable', why }),
      release: ['inspect', 'site'].includes(scenario) ? { version } : about(release),
      previous: values.previous && about(resolve(values.previous)),
      notice: scenario === 'site' ? values['site-notice'] ?? join(release, 'notice') : undefined,
      sums: values['site-notice'] ? { ...sums, notice: sumOf(values['site-notice']) } : sums,
      until: Number(values['site-until'] ?? Date.now() / 1000 + SECONDS_FOR_THE_SITE),
    });
    record.checks[scenario].pop();
  } catch (error) {
    note(scenario, { name: `All of ${scenario}`, outcome: 'blocked', why: error.message });
    record.checks[scenario].pop();
  }
  write(report, record);
};

for (const scenario of chosen) await run(scenario);
const toSign = values.unsigned ? record.checks.inspect.filter(({ outcome }) => outcome === 'not applicable') : [];
const wrong = whatsWrong(record, chosen).filter((its) => !toSign.some(({ name }) => its === `inspect: ${name} (not applicable)`));
const left = values.unsigned || values.channel === 'nightly' ? [] : whatsWrong(record, HERE.needed.filter((name) => !chosen.includes(name)));
console.log(`\n${wrong.length ? `Not fine:\n${wrong.join('\n')}` : 'Everything that ran is fine.'}\n${left.length ? `\nStill open from before:\n${left.join('\n')}\n` : ''}\n\nNever tried here:\n${record.notTried.join('\n')}\n${onlySite ? '' : `\n${triesPage(report)}`}`);
process.exitCode = wrong.length ? 1 : 0;
