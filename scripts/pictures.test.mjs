import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { Frame } from './verify/frame.mjs';
import { Home, darkZone } from './verify/home.mjs';
import { compared, triesPage } from './verify/pictures.mjs';
import { PARTS, write } from './verify/record.mjs';

const [WIDTH, HEIGHT] = [200, 160];
const WINDOW = [10, 10, 180, 140];
const BUTTON = [60, 60, 40, 20];
const isIn = (x, y, [left, top, width, height]) => x >= left && y >= top && x < left + width && y < top + height;
const dots = (extra) => (x, y) => {
  if (extra && isIn(x, y, extra.at)) return extra.colour;
  if (isIn(x, y, BUTTON)) return 0x101010 * (x % 12);
  return isIn(x, y, WINDOW) ? 0xfafafa : 0xff00ff;
};
const ppm = (colour) => {
  const header = Buffer.from(`P6\n${WIDTH} ${HEIGHT}\n255\n`);
  const bytes = Buffer.alloc(header.length + WIDTH * HEIGHT * 3);
  header.copy(bytes);
  for (let y = 0; y < HEIGHT; y += 1) for (let x = 0; x < WIDTH; x += 1) bytes.writeUIntBE(colour(x, y), header.length + (y * WIDTH + x) * 3, 3);
  return Frame.ppm(bytes);
};
const bmp = (colour, isUpsideDown) => {
  const bytes = Buffer.alloc(54 + WIDTH * HEIGHT * 4, 255);
  bytes.writeUInt32LE(54, 10);
  bytes.writeInt32LE(WIDTH, 18);
  bytes.writeInt32LE(isUpsideDown ? HEIGHT : -HEIGHT, 22);
  bytes.writeUInt16LE(32, 28);
  for (let y = 0; y < HEIGHT; y += 1) {
    const row = isUpsideDown ? HEIGHT - 1 - y : y;
    for (let x = 0; x < WIDTH; x += 1) bytes.writeUIntLE(colour(x, y), 54 + (row * WIDTH + x) * 4, 3);
  }
  return Frame.bmp(bytes);
};

let folder;
before(() => { folder = mkdtempSync(join(tmpdir(), 'meh-pictures-')); });
after(() => rmSync(folder, { recursive: true }));

test('a screen of any system becomes the same picture', () => {
  const picture = ppm(dots()).png();
  for (const isUpsideDown of [true, false]) assert.ok(bmp(dots(), isUpsideDown).png().equals(picture));
  const again = Frame.png(picture);
  for (const [x, y] of [[0, 0], [10, 10], [65, 70], [199, 159]]) assert.equal(again.colour(x, y), dots()(x, y));
});

test('a picture needs what it names, and no hole in the window', async (t) => {
  let now = 0;
  t.mock.method(Date, 'now', () => (now += 4000));
  const takes = async (frames, does, window = WINDOW) => {
    const [drew, left] = [[], [...frames]];
    const guests = { screen: () => ppm(dots(left.length > 1 ? left.shift() : left[0])) };
    const home = new Home({ name: 'try', guests, pictures: folder, drew: (...its) => drew.push(its), release: { version: '0.2.0' }, check() {}, wait: () => {} });
    home.version = '0.2.0';
    home.screen = (guest, ...asked) => asked.filter((step) => /^where:|^window$/.test(step)).map((step) => ({ 'where:Continue': BUTTON, 'where:Empty': [120, 100, 20, 10], window })[step].join(' ')).join('\r\n');
    await does(home);
    return drew;
  };
  const [hole, old] = [{ at: [120, 100, 1, 1], colour: 0xff00ff }, { at: BUTTON, colour: 0xfafafa }];
  const shows = (...names) => (home) => home.picture('desk', 'one', ...names);
  assert.deepEqual(await takes([undefined], shows('Continue')), [['try-one.png', { scenario: 'try', step: 'one', version: '0.2.0', window: WINDOW }]]);
  await assert.rejects(takes([undefined], shows('Continue', 'Empty')), /Empty isn't drawn: 1 colours$/);
  await assert.rejects(takes([hole], shows('Continue')), /wallpaper shows through/);
  await takes([{ at: [10, 10, 4, 4], colour: 0xff00ff }], shows('Continue'));
  await assert.rejects(takes([undefined], shows('Continue'), [10, 10, 40, 140]), /its window is only 40 by 140/);
  await assert.rejects(takes([undefined], shows('Continue'), [10, 10, 180, 66]), /Continue isn't completely in sight: it's at 60 60 40 20, and the window at 10 10 180 66$/);
  await assert.rejects(takes([undefined], shows('Continue'), [10, 10, 180, 74]), /isn't completely in sight/, 'the frame around the page hides its end');
  await takes([undefined], shows('Continue'), [10, 10, 180, 78]);
  await takes([undefined], (home) => home.isDrawn('desk', 'the button', BUTTON));
  await assert.rejects(takes([undefined], (home) => home.isDrawn('desk', 'the button', BUTTON), [10, 10, 180, 66]), /the button isn't completely in sight/);
  const spins = Array.from({ length: 40 }, (_, colour) => ({ at: [120, 40, 5, 5], colour }));
  await assert.rejects(takes(spins, shows('Continue')), /the screen never got still$/);
  await takes([old, old, undefined], shows('Continue'));
  assert.ok(readFileSync(join(folder, 'try-one.png')).equals(ppm(dots()).png()), "what's kept was taken once it was there");
  await assert.rejects(takes([undefined], (home) => home.pictureOfTheSystem('desk', 'one', () => { throw new Error('the question went away'); })), /the question went away/);
  rmSync(join(folder, 'try-one.png'));
});

test('a picture waits neither for a cursor that blinks nor for what moves around the app', async () => {
  const looksAt = async (frames, stillPart) => {
    let looks = 0;
    const guests = { screen: () => ppm(dots(frames[Math.min(looks++, frames.length - 1)])) };
    const home = new Home({ name: 'try', guests, pictures: folder, drew() {}, release: { version: '0.2.0' }, check() {}, wait: () => {} });
    Object.assign(home, { stillPart });
    await home.pictureOfTheSystem('desk', 'still', () => {});
    return looks;
  };
  const cursor = { at: [120, 40, 1, 10], colour: 0 };
  const around = [1, 2, 3, 4, 5].map((colour) => ({ at: [0, 0, 5, 5], colour }));
  const within = [1, 2, 3, 3].map((colour) => ({ at: [120, 40, 5, 5], colour }));
  assert.equal(await looksAt([undefined, undefined, cursor, undefined, cursor]), 5);
  assert.equal(await looksAt(around, WINDOW), 3);
  assert.equal(await looksAt(within, WINDOW), 5);
  rmSync(join(folder, 'try-still.png'));
});

test('only a release before this one may have the old button in its header', () => {
  const home = new Home({ release: { version: '0.5.0' }, check() {} });
  const has = (button) => (_, name) => {
    if (name !== button) throw new Error(`no ${name}`);
    return BUTTON;
  };
  home.where = has('Show the side panel');
  home.version = '0.4.0';
  assert.deepEqual(home.headerButton('desk'), BUTTON);
  home.version = '0.5.0';
  assert.throws(() => home.headerButton('desk'), /no Open a tab/);
  home.where = has('Open a tab');
  for (const version of ['0.4.0', '0.5.0']) {
    home.version = version;
    assert.deepEqual(home.headerButton('desk'), BUTTON);
  }
});

test('it is night in every VM, whenever it starts', () => {
  for (let hour = 0; hour < 24; hour += 1) {
    const now = new Date(Date.UTC(2026, 6, 1, hour, 59));
    const there = Number(new Intl.DateTimeFormat('en', { hour: 'numeric', hourCycle: 'h23', timeZone: darkZone(now).unix }).format(now));
    assert.ok(there >= 21 || there < 5, `${hour} UTC is ${there} there`);
  }
});

test('the page puts what changed most first, beside the release before', () => {
  const changedBy = (size) => ({ at: [60, 90, size, size], colour: 0x123456 });
  const pictures = {};
  const drew = (scenario, step, version, extra, window = WINDOW) => {
    const file = `${scenario}-${step}.png`;
    writeFileSync(join(folder, file), ppm(dots(extra)).png());
    pictures[file] = { scenario, step, version, window };
  };
  drew('app', '1-welcome', '0.2.0');
  drew('update', '1-welcome', '0.1.0');
  drew('app', '4-thread', '0.2.0', changedBy(10));
  drew('update', '4-thread', '0.1.0');
  drew('update', '6-update', '0.1.0');
  drew('update', '7-updated', '0.2.0', changedBy(40));
  drew('windows', '1-welcome', '0.2.0', undefined, [-8, 10, 300, 200]);
  drew('windows-update', '1-welcome', '0.1.0', undefined, [-8, 10, 300, 200]);
  drew('windows', '8-rebooted', '0.2.0');
  write(folder, { version: '0.2.0', pictures }, PARTS.linux);
  drew('mac-x64', '4-thread', '0.2.0');
  write(folder, { version: '0.2.0', pictures: { 'mac-x64-4-thread.png': pictures['mac-x64-4-thread.png'], 'gone.png': {} } }, PARTS.mac);

  writeFileSync(join(folder, 'windows-4-thread.png'), ppm(dots()).png());
  writeFileSync(join(folder, 'app-failed-desk.png'), ppm(dots()).png());

  const all = compared(folder);
  assert.deepEqual(all.map(({ before, now }) => [before?.file, now?.file]), [
    ['update-4-thread.png', 'update-7-updated.png'],
    ['update-4-thread.png', 'app-4-thread.png'],
    ['update-1-welcome.png', 'app-1-welcome.png'],
    ['windows-update-1-welcome.png', 'windows-1-welcome.png'],
    [undefined, 'mac-x64-4-thread.png'],
    [undefined, 'windows-4-thread.png'],
    [undefined, 'windows-8-rebooted.png'],
    ['update-6-update.png', undefined],
  ]);
  assert.equal(all[1].share.toFixed(5), (100 / (180 * 140)).toFixed(5));
  assert.deepEqual(all[1].marks[0], [[50 / 200, 90 / 160, 20 / 200, 20 / 160]], 'a frame around what differs');
  assert.deepEqual(all[2].marks, [[], []]);
  assert.match(triesPage(folder), /pictures\.html shows them/);
  assert.match(readFileSync(join(folder, 'pictures.html'), 'utf8'), /update 7-updated <small>6\.35% changed/);
  writeFileSync(join(folder, 'app-1-welcome.png'), 'not a picture');
  assert.match(triesPage(folder), /couldn't be made/, 'a release passes or fails without it');
});
