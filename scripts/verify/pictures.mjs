import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { Frame } from './frame.mjs';
import { PARTS, read } from './record.mjs';

const LOOKS_THE_SAME = 8;
const CELL = 20;
const SHOWS_THE_SAME_AS = { '7-updated': '4-thread' };
const systemOf = (scenario) => ({ app: 'linux', update: 'linux' })[scenario] ?? scenario.split('-')[0];
const escaped = (text) => `${text}`.replace(/[&<>"]/g, (one) => `&#${one.charCodeAt(0)};`);

const differs = (one, other) => [16, 8, 0].some((bits) => Math.abs(((one >> bits) & 255) - ((other >> bits) & 255)) > LOOKS_THE_SAME);

const together = (cells) => {
  const areas = [];
  for (const first of cells) {
    cells.delete(first);
    const area = [first];
    for (const cell of area) {
      const [x, y] = cell.split(' ').map(Number);
      for (const near of [-1, 0, 1].flatMap((down) => [-1, 0, 1].map((across) => `${x + across} ${y + down}`))) if (cells.delete(near)) area.push(near);
    }
    const [across, down] = [0, 1].map((axis) => area.map((cell) => Number(cell.split(' ')[axis])));
    const [left, top] = [Math.min(...across), Math.min(...down)];
    areas.push([left, top, Math.max(...across) - left + 1, Math.max(...down) - top + 1].map((cell) => cell * CELL));
  }
  return areas;
};

const changed = ([one, [left, top, width, height]], [other, [itsLeft, itsTop, itsWidth, itsHeight]]) => {
  const [across, down] = [Math.min(width, itsWidth), Math.min(height, itsHeight)];
  const cells = new Set();
  let same = 0;
  for (let y = 0; y < down; y += 1) {
    for (let x = 0; x < across; x += 1) {
      if (differs(one.colour(left + x, top + y), other.colour(itsLeft + x, itsTop + y))) cells.add(`${Math.floor(x / CELL)} ${Math.floor(y / CELL)}`);
      else same += 1;
    }
  }
  const areas = together(cells);
  const inside = (frame, [atLeft, atTop]) => areas.map(([x, y, wide, tall]) => [(atLeft + x) / frame.width, (atTop + y) / frame.height, wide / frame.width, tall / frame.height]);
  return { share: 1 - same / (Math.max(width, itsWidth) * Math.max(height, itsHeight)), marks: [inside(one, [left, top]), inside(other, [itsLeft, itsTop])] };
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
    if (was[0].width !== is[0].width || was[0].height !== is[0].height) return { before, now };
    return { before, now, ...changed(was, is) };
  });
  const seen = new Set(shares.map(({ before }) => before));
  const alone = all.filter((one) => !one.isNew && !seen.has(one)).map((before) => ({ before }));
  return [...shares.sort((one, other) => (other.share ?? -1) - (one.share ?? -1)), ...alone];
};

const framed = (places = []) => places.map((place) => {
  const [left, top, width, height] = place.map((part) => `${(part * 100).toFixed(2)}%`);
  return `<i style="left:${left};top:${top};width:${width};height:${height}"></i>`;
}).join('');
const shown = (one, marks) => (one
  ? `<figure><a href="${escaped(one.file)}"><img loading="lazy" src="${escaped(one.file)}" alt="">${framed(marks)}</a><figcaption>${escaped(one.version)}</figcaption></figure>`
  : '<figure></figure>');

export function writesPage(report) {
  const rows = compared(report).map(({ before, now, share, marks = [] }) => {
    const { scenario, step } = now ?? before;
    const says = share === undefined ? '' : ` <small>${(share * 100).toFixed(2)}% changed</small>`;
    return `<section><h2>${escaped(scenario)} ${escaped(step)}${says}</h2>${shown(before, marks[0])}${shown(now, marks[1])}</section>`;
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
a { display: block; position: relative; }
img { display: block; width: 100%; }
i { position: absolute; box-sizing: border-box; outline: 2px solid #e5484d; outline-offset: 1px; }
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
