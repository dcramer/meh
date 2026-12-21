import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { KEPT } from './guests.mjs';
import { NOT_TRIED, read, sumOf, sumsIn, whatsWrong, write } from './record.mjs';
import * as scenarios from './scenarios.mjs';
import { site } from './site.mjs';

const root = resolve(import.meta.dirname, '../..');
const text = { type: 'string' };
const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { version: text, commit: text, keys: text, report: text, only: text, previous: text, installer: text, notes: text, 'written-notes': text, unsigned: { type: 'boolean' } },
});
const release = resolve(positionals[0]);
const { version, commit = '' } = values;
const report = resolve(values.report);
const known = { inspect, ...scenarios, site };
const chosen = Object.keys(known).filter((name) => values.only.split(',').includes(name));
if (chosen.length !== values.only.split(',').length) throw new Error(`don't know ${values.only}. There's ${Object.keys(known).join(', ')}`);

mkdirSync(report, { recursive: true });
const before = read(report);
const onlySite = chosen.length === 1 && chosen[0] === 'site';
const sums = onlySite ? before?.sums : sumsIn(release);
if (!sums) throw new Error('only what was verified can be compared with the site. Run ./dev release verify without site first');
const isSame = before?.commit === commit && JSON.stringify(before.sums) === JSON.stringify(sums);
const record = { version, commit, sums, checks: isSame ? before.checks : {}, notTried: NOT_TRIED };
for (const old of readdirSync(report)) {
  if (old.endsWith('.png') && (!isSame || chosen.some((name) => old.startsWith(`${name}-`)))) rmSync(join(report, old));
}
for (const name of chosen) record.checks[name] = [{ name: `All of ${name}`, outcome: 'unfinished' }];
write(report, record);

const about = (folder) => ({ version: basename(folder), mehd: sumOf(join(folder, 'mehd-linux-x64')) });
const note = (scenario, result) => {
  record.checks[scenario].splice(-1, 0, result);
  write(report, record);
  console.log(`${result.outcome.padEnd(14)} ${result.name}${result.why ? `: ${result.why}` : ''}`);
};

function inspect({ check }) {
  const said = execFileSync('docker', ['run', '--rm', '--network', 'none', '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges',
    '--user', `${process.getuid()}:${process.getgid()}`, '--env', 'HOME=/tmp', '--volume', `${root}/scripts:/scripts:ro`,
    '--volume', `${release}:/release:ro`, '--volume', `${resolve(values.installer)}:/install.sh:ro`, 'meh-verify',
    'node', '/scripts/verify/inspect.mjs', '/release', version, values.keys, '/install.sh', values.unsigned ? 'unsigned' : 'signed'], { encoding: 'utf8' });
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
      offered: version,
      client: join(KEPT, 'client'),
      pictures: report,
      check,
      skip: (name, why) => note(scenario, { name, outcome: 'not applicable', why }),
      release: scenario === 'site' ? { version } : about(release),
      previous: values.previous && about(resolve(values.previous)),
      notice: scenario === 'site' ? join(release, 'notice') : undefined,
      sums,
    });
    record.checks[scenario].pop();
  } catch (error) {
    note(scenario, { name: `All of ${scenario}`, outcome: 'blocked', why: error.message });
    record.checks[scenario].pop();
  }
  write(report, record);
};

for (const scenario of chosen) await run(scenario);
const wrong = whatsWrong(record, chosen);
console.log(`\n${wrong.length ? `Not fine:\n${wrong.join('\n')}` : 'Everything that ran is fine.'}\n\nNever tried here:\n${NOT_TRIED.join('\n')}\n\n${report} has the pictures. Look at each`);
process.exitCode = wrong.length ? 1 : 0;
