import { execFileSync } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { create } from '../web/site/node_modules/fontkitten/dist/index.js';
import sharp from '../web/site/node_modules/sharp/dist/index.mjs';
import { engrave, plate, scenes } from '../web/site/src/plates/scenes.js';
import { accounts, identities } from './nightly-notes/contributors.mjs';

const [WIDE, TALL] = [1600, 900];
const [NIGHT, PAPER] = ['#161719', '#eceae6'];
const [LEFT, RIGHT, TOP] = [130, 1470, 250];
const MIDDLE = WIDE / 2;
const SHORT = { moveTo: 'M', lineTo: 'L', quadraticCurveTo: 'Q', bezierCurveTo: 'C', closePath: 'Z' };

const fonts = Object.fromEntries(await Promise.all(Object.entries({ besley: 'Besley-ExtraBold', geist: 'Geist-Medium', bold: 'Geist-SemiBold' })
  .map(async ([name, file]) => [name, create(await readFile(new URL(`../crates/meh-app/fonts/${file}.ttf`, import.meta.url)))])));

function shaped(font, words, size, tight = 0) {
  const scale = size / fonts[font].unitsPerEm;
  let x = 0;
  const letters = fonts[font].glyphsForString(words).map((glyph) => {
    const from = x;
    x += glyph.advanceWidth * scale + tight * size;
    return { glyph, from };
  });
  return { letters, scale, width: x - tight * size };
}

function text(font, words, size, x, y, { align = 'middle', tight = 0, most = Infinity } = {}) {
  const { letters, scale, width } = shaped(font, words, size, tight);
  if (width > most) throw new Error(`"${words}" is ${Math.ceil(width - most)} px too wide`);
  const left = x - { start: 0, middle: width / 2, end: width }[align];
  const d = letters.map(({ glyph, from }) => glyph.path.commands
    .map(({ command, args }) => SHORT[command] + args.map((n, i) => (i % 2 ? y - n * scale : left + from + n * scale).toFixed(1)).join(' ')).join('')).join('');
  return `<path fill="${NIGHT}" d="${d}"/>`;
}

const edge = (x) => TOP - 9 * Math.cos(((x - LEFT) / (RIGHT - LEFT)) * 2 * Math.PI + 0.35) + 2 * Math.sin(x / 83);

function reader({ body, paper, stars }) {
  stars([92, 84, 15], [236, 176, 8], [356, 62, 9], [470, 150, 5], [1130, 158, 5], [1236, 72, 9], [1352, 160, 15], [1500, 72, 8], [1540, 206, 7], [58, 214, 7]);
  body('moon', MIDDLE, 214, 200, { lids: 0.2, gaze: [0, 0.035], fine: 3.8 });
  const sheet = (down, by) => {
    const xs = Array.from({ length: 81 }, (_, i) => LEFT + by + ((RIGHT - LEFT - 2 * by) * i) / 80);
    return [...xs.map((x) => [x, edge(x) + down]), [RIGHT - by + 26, TALL + 20], [LEFT + by - 26, TALL + 20]];
  };
  for (const [down, by] of [[-13, 10], [-7, 5]]) paper(sheet(down, by), 0.3, { outline: 2 });
  paper(sheet(0, 0), (x, y) => {
    const side = Math.min(x - LEFT, RIGHT - x);
    return 0.5 * Math.exp(-Math.max(0, side + 20) / 22) + 0.22 * Math.exp(-(y - edge(x)) / 9);
  }, { gap: 4, outline: 2.4 });
}

const inked = (art) => art.replaceAll('var(--band)', NIGHT).replaceAll('var(--on-band)', PAPER);

function picture(name, x, y, width, height) {
  const across = (323 * width) / height;
  return `<svg x="${x}" y="${y}" width="${width}" height="${height}" viewBox="${360 - across / 2} 0 ${across} 323"><rect x="${360 - across / 2}" width="${across}" height="323" fill="${NIGHT}"/>${inked(engrave(name, true))}</svg>`;
}

function page({ version, when, highlights, numbers }) {
  const [from, to] = [LEFT + 44, RIGHT - 44];
  const rule = (y, width) => `<path stroke="${NIGHT}" stroke-width="${width}" d="M${from} ${y}H${to}"/>`;
  const gap = 28;
  const wide = (to - from - gap * (highlights.length - 1)) / highlights.length;
  const row = numbers.map(([number, name]) => {
    const big = shaped('besley', number, 62, -0.02).width;
    return { number, name, big, width: big + 14 + shaped('bold', name, 30).width };
  });
  const apart = (to - from - row.reduce((sum, { width }) => sum + width, 0)) / (row.length - 1);
  return [
    text('besley', `meh ${version}`, 104, MIDDLE, 362, { tight: -0.03 }),
    text('geist', when, 26, from, 360, { align: 'start' }),
    text('geist', 'meh.tools', 26, to, 360, { align: 'end' }),
    rule(387, 5),
    rule(395, 1.6),
    ...highlights.flatMap(({ scene, name, about }, at) => {
      const x = from + at * (wide + gap);
      return [picture(scene, x, 416, wide, 236), text('besley', name, 42, x + wide / 2, 704, { tight: -0.015, most: wide }), text('geist', about, 25, x + wide / 2, 742, { most: wide })];
    }),
    rule(770, 1.6),
    ...row.flatMap(({ number, name, big }, at) => {
      const x = from + row.slice(0, at).reduce((sum, one) => sum + one.width + apart, 0);
      return [text('besley', number, 62, x, 848, { align: 'start', tight: -0.02 }), text('bold', name, 30, x + big + 14, 848, { align: 'start' })];
    }),
  ].join('');
}

export function draw(release) {
  for (const { scene } of release.highlights) if (!Object.hasOwn(scenes, scene)) throw new Error(`There's no scene "${scene}". Take one of ${Object.keys(scenes).join(', ')}`);
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${WIDE} ${TALL}" width="${WIDE}" height="${TALL}"><rect width="100%" height="100%" fill="${NIGHT}"/><g stroke-linecap="round" stroke-linejoin="round">${inked(plate(true, reader))}${page(release)}</g></svg>`;
}

const run = (command, ...args) => execFileSync(command, args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }).trim();

function count(tag) {
  const before = run('git', 'describe', '--tags', '--abbrev=0', '--match', 'v*', '--exclude', '*-dev.*', `${tag}^`);
  const titles = run('git', 'log', '--no-merges', '--format=%s', `${before}..${tag}`).split('\n');
  const of = (kind) => titles.filter((title) => new RegExp(`^${kind}[(!:]`).test(title)).length;
  const people = accounts(identities(before, undefined, tag)).length;
  const parts = [[titles.length, 'change'], [of('feat'), 'addition'], [of('fix'), 'fix', 'fixes'], [people, 'contributor']];
  return parts.filter(([number]) => number).map(([number, one, many = `${one}s`]) => [number.toLocaleString('en-US'), number === 1 ? one : many]);
}

if (process.argv[1] === import.meta.filename) {
  const [tag, to, ...named] = process.argv.slice(2);
  const highlights = named.map((one) => one.split('|')).map(([scene, name, about]) => ({ scene, name, about }));
  if (!/^v\d+\.\d+\.\d+$/.test(tag) || !to || ![2, 3].includes(highlights.length) || highlights.some(({ about }) => !about)) {
    console.error(`release-image.mjs <v1.2.3> <file.png> and two or three of 'scene|name|what it is'. The scenes are ${Object.keys(scenes).join(', ')}`);
    process.exit(2);
  }
  const published = run('gh', 'release', 'view', tag, '--json', 'publishedAt', '--jq', '.publishedAt');
  const when = new Date(published).toLocaleDateString('en-US', { dateStyle: 'long' });
  const svg = draw({ version: tag.slice(1), when, highlights, numbers: count(tag) });
  await writeFile(to, await sharp(Buffer.from(svg), { density: 144 }).resize(WIDE, TALL).png({ compressionLevel: 9 }).toBuffer());
}
