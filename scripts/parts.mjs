import { readFileSync } from 'node:fs';

const LEAST_ROOM = 90;
const MOST_BETWEEN = 48;
const set = JSON.parse(readFileSync(new URL('../crates/meh-extensions/parts.json', import.meta.url), 'utf8'));
const [page, density] = process.argv.slice(2);

if (page === undefined) {
  set.forEach((its) => console.log(its.page));
} else {
  const entities = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
  const drawn = readFileSync(0, 'utf8').replace(/&(#?\w+);/g, (whole, name) => entities[name] ?? (name[0] === '#' ? String.fromCodePoint(+name.slice(1)) : whole));
  const its = set.find((each) => each.page === page);
  const missing = its.has.flatMap((each) => each.sees).filter((words) => !drawn.includes(words));
  const widths = (words) => drawn.split('<node ').filter((node) => node.includes(words)).map((node) => {
    const [left, right] = node.match(/bounds="\[(-?\d+),-?\d+\]\[(-?\d+),/).slice(1).map((at) => (at * 160) / density);
    return right - left;
  });
  const narrow = its.has.flatMap((each) => each.has_room ?? []).filter((words) => !widths(words).some((width) => width >= LEAST_ROOM));
  const tops = (screen, words) => screen.split('<node ').filter((node) => node.includes(`text="${words}"`)).map((node) => node.match(/bounds="\[-?\d+,(-?\d+)\]/)[1]);
  const isInOneLine = (all) => drawn.split('<hierarchy').some((screen) => tops(screen, all[0]).some((top) => all.every((words) => tops(screen, words).includes(top))));
  const apart = its.has.map((each) => each.in_one_line).filter((all) => all && !isInOneLine(all));
  const sides = (screen, words) => screen.split('<node ').filter((node) => node.includes(`text="${words}"`)).map((node) => node.match(/bounds="\[-?\d+,(-?\d+)\]\[-?\d+,(-?\d+)\]/).slice(1).map((at) => (at * 160) / density));
  const isClose = ([above, below, most = MOST_BETWEEN]) => drawn.split('<hierarchy').some((screen) => sides(screen, above).some(([, bottom]) => sides(screen, below).some(([top]) => top >= bottom && top - bottom <= most)));
  const far = its.has.flatMap((each) => each.close ?? []).filter((pair) => !isClose(pair));
  if (missing.length || narrow.length || apart.length || far.length) {
    console.error([missing.length && `${page} doesn't show: ${missing.join(', ')}`, narrow.length && `${page} leaves no room for: ${narrow.join(', ')}`, apart.length && `${page} doesn't have in one line: ${apart.join('; ')}`, far.length && `${page} leaves a gap between: ${far.map(([above, below]) => `${above} and ${below}`).join('; ')}`].filter(Boolean).join('. '));
    process.exit(1);
  }
}
