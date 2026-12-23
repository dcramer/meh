import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { Frame } from './frame.mjs';
import { PARTS, read } from './record.mjs';

const LOOKS_THE_SAME = 8;
const SHOWS_THE_SAME_AS = { '7-updated': '4-thread' };
const systemOf = (scenario) => ({ app: 'linux', update: 'linux' })[scenario] ?? scenario.split('-')[0];
const escaped = (text) => `${text}`.replace(/[&<>"]/g, (one) => `&#${one.charCodeAt(0)};`);

const changed = (before, now) => {
  const [[one, [left, top, width, height]], [other, [itsLeft, itsTop, itsWidth, itsHeight]]] = [before, now];
  const differs = (a, b) => [16, 8, 0].some((bits) => Math.abs(((a >> bits) & 255) - ((b >> bits) & 255)) > LOOKS_THE_SAME);
  const [across, down] = [Math.min(width, itsWidth), Math.min(height, itsHeight)];
  let same = 0;
  for (let y = 0; y < down; y += 1) {
    for (let x = 0; x < across; x += 1) if (!differs(one.colour(left + x, top + y), other.colour(itsLeft + x, itsTop + y))) same += 1;
  }
  return 1 - same / (Math.max(width, itsWidth) * Math.max(height, itsHeight));
};

const allIn = (report) => {
  const known = new Map(Object.values(PARTS).flatMap((part) => {
    const record = read(report, part);
    return Object.entries(record?.pictures ?? {}).map(([file, its]) => [file, { file, isNew: its.version === record.version, ...its }]);
  }));
  const files = readdirSync(report).filter((file) => file.endsWith('.png') && !file.includes('-failed-')).sort();
  return files.map((file) => known.get(file) ?? { file, isNew: true, scenario: file, step: '', version: '' });
};

export const compared = (report) => {
  const all = allIn(report);
  const shares = all.filter(({ isNew }) => isNew).map((now) => {
    const step = SHOWS_THE_SAME_AS[now.step] ?? now.step;
    const before = now.version && all.find((one) => !one.isNew && one.step === step && systemOf(one.scenario) === systemOf(now.scenario));
    if (!now.window || !before?.window) return { before, now };
    const [was, is] = [before, now].map(({ file, window }) => {
      const frame = Frame.png(readFileSync(join(report, file)));
      return [frame, frame.within(window)];
    });
    return { before, now, share: changed(was, is) };
  });
  const seen = new Set(shares.map(({ before }) => before));
  const alone = all.filter((one) => !one.isNew && !seen.has(one)).map((before) => ({ before }));
  return [...shares.sort((one, other) => (other.share ?? -1) - (one.share ?? -1)), ...alone];
};

const shown = (one) => (one
  ? `<figure><a href="${escaped(one.file)}"><img loading="lazy" src="${escaped(one.file)}" alt=""></a><figcaption>${escaped(one.version)}</figcaption></figure>`
  : '<figure></figure>');

export function writesPage(report) {
  const rows = compared(report).map(({ before, now, share }) => {
    const { scenario, step } = now ?? before;
    const says = share === undefined ? '' : ` <small>${(share * 100).toFixed(2)}% changed</small>`;
    return `<section><h2>${escaped(scenario)} ${escaped(step)}${says}</h2>${shown(before)}${shown(now)}</section>`;
  });
  const page = join(report, 'pictures.html');
  writeFileSync(page, `<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Before and now</title>
<style>
:root { color-scheme: light dark; font: 15px/1.4 system-ui, sans-serif; }
body { margin: 24px; }
section { display: grid; grid-template-columns: 1fr 1fr; gap: 8px 16px; margin-bottom: 40px; }
h2 { grid-column: 1 / -1; margin: 0; font-size: 17px; }
small, figcaption { font-size: 13px; font-weight: 400; opacity: 0.7; }
figure { margin: 0; }
img { display: block; width: 100%; }
</style>
${rows.join('\n')}
`);
  return page;
}

export const triesPage = (report) => {
  try {
    return `${writesPage(report)} shows them beside the release before, what changed most first`;
  } catch (error) {
    return `The page that compares them couldn't be made: ${error.message}`;
  }
};

if (import.meta.main) console.log(triesPage(process.argv[2]));
