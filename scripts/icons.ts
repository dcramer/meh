import { mkdir, readFile, writeFile } from "node:fs/promises";
import { launch } from "../web/conversation/test/browser/chrome.ts";
import { create } from "../web/site/node_modules/fontkitten/dist/index.js";
import sharp from "../web/site/node_modules/sharp/dist/index.mjs";
import { engraver } from "../web/site/src/face.js";
import { pen } from "../web/site/src/plates/pen.js";

const root = new URL("..", import.meta.url);
const NIGHT = { kind: "moon", ground: "#161719", ink: "#eceae6" };
const DAY = { kind: "sun", ground: "#f0b341", ink: "#1b1c1e" };
const { ground: INK, ink: TEXT } = NIGHT;
const BOLD = { rays: { count: 16, straight: 1.34, wavy: 1.26 }, rim: 0.012 };
const DESKTOP = [16, 24, 32, 48, 64, 128, 256, 512];
const STARS = [[0.055, 0.14, 7], [0.2, 0.09, 4], [0.36, 0.2, 9], [0.09, 0.86, 9], [0.29, 0.92, 5], [0.47, 0.84, 6], [0.5, 0.1, 5], [0.965, 0.12, 8], [0.955, 0.9, 5]];

const save = async (path: string, data: string | Buffer) => {
  const file = new URL(path, root);
  await mkdir(new URL(".", file), { recursive: true });
  await writeFile(file, data);
};
const svg = (width: number, height: number, inside: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}">${inside}</svg>\n`;

function simpleFace(middle: number, r: number, isTiny: boolean) {
  const [disc, half, eye] = isTiny ? [0.41, 0.0375, 0.075] : [0.39, 0.025, 0.07];
  const scale = r / disc;
  const n = (length: number) => +(length * scale).toFixed(4);
  const at = (x: number, y: number) => `${+(middle + (x - 0.5) * scale).toFixed(4)} ${+(middle + (y - 0.5) * scale).toFixed(4)}`;
  const arc = (radius: number, x: number, y: number) => `A${n(radius)} ${n(radius)} 0 0 1 ${at(x, y)}`;
  const eyes = [0.355, 0.645].map((x) => {
    const wide = Math.sqrt(eye ** 2 - half ** 2);
    return `M${at(x - 0.1, 0.45 - half)}L${at(x + 0.1, 0.45 - half)}${arc(half, x + 0.1, 0.45 + half)}L${at(x + wide, 0.45 + half)}${arc(eye, x - wide, 0.45 + half)}L${at(x - 0.1, 0.45 + half)}${arc(half, x - 0.1, 0.45 - half)}Z`;
  });
  const mouth = `M${at(0.385, 0.68 - half)}L${at(0.615, 0.68 - half)}${arc(half, 0.615, 0.68 + half)}L${at(0.385, 0.68 + half)}${arc(half, 0.385, 0.68 - half)}Z`;
  return `M${at(0.5 - disc, 0.5)}${arc(disc, 0.5 + disc, 0.5)}${arc(disc, 0.5 - disc, 0.5)}Z${eyes.join("")}${mouth}`;
}

function engraving({ kind, ground, ink }: typeof NIGHT, r: number, reach: number) {
  const c = pen(ground);
  const engraved = engraver(c, { kind, ground, ink });
  const middle = r * reach;
  engraved.measure(r);
  engraved.face(middle, middle);
  return svg(2 * middle, 2 * middle, `<g stroke-linecap="round" stroke-linejoin="round">${c.svg()}</g>`);
}

async function wordmark() {
  const font = create(await readFile(new URL("crates/meh-app/fonts/Besley-ExtraBold.ttf", root))) as any;
  const tight = -0.03 * font.unitsPerEm;
  const tenth = (n: number) => Math.round(n) / 10;
  const letters: any[] = font.glyphsForString("meh");
  const left = letters[0].bbox.minX;
  const top = Math.max(...letters.map(({ bbox }) => bbox.maxY));
  const bottom = Math.min(...letters.map(({ bbox }) => bbox.minY));
  const short = { moveTo: "M", lineTo: "L", quadraticCurveTo: "Q", bezierCurveTo: "C", closePath: "Z" } as Record<string, string>;
  let [d, x, right] = ["", -left, 0];
  for (const { path, bbox, advanceWidth } of letters) {
    for (const { command, args } of path.commands) {
      d += short[command] + args.map((n: number, i: number) => tenth(i % 2 ? top - n : n + x)).join(" ");
    }
    right = x + bbox.maxX;
    x += advanceWidth + tight;
  }
  return { d, width: tenth(right), height: tenth(top - bottom) };
}

function logo({ d, width, height }: Awaited<ReturnType<typeof wordmark>>, colour: string) {
  const left = +(height * 1.28).toFixed(1);
  const face = simpleFace(height / 2, height / 2, true);
  return svg(left + width, height, `<g fill="${colour}"><path fill-rule="evenodd" d="${face}"/><path transform="translate(${left})" d="${d}"/></g>`);
}

const face = (await readFile(new URL("web/site/src/face.js", root), "utf8")).replaceAll("export ", "");
const word = await wordmark();
const page = `
${face}
const blank = (width, height = width) => Object.assign(document.createElement("canvas"), { width, height });
const read = (canvas) => canvas.toDataURL("image/png").split(",")[1];
async function engrave(width, height, place, { stars, fine } = {}) {
  const canvas = document.createElement("canvas");
  canvas.style = \`position:fixed;left:0;top:0;width:\${width}px;height:\${height}px\`;
  document.body.append(canvas);
  const drawn = draw(canvas, { ...${JSON.stringify(NIGHT)}, place: () => place, stars: stars && (() => stars), fine });
  await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  drawn.stop();
  canvas.remove();
  return canvas;
}
function shrink(canvas, size) {
  let shrunk = canvas;
  while (shrunk.width / 2 >= size) {
    const half = blank(shrunk.width / 2);
    half.getContext("2d").drawImage(shrunk, 0, 0, half.width, half.width);
    shrunk = half;
  }
  const small = blank(size);
  const c = small.getContext("2d");
  c.imageSmoothingQuality = "high";
  c.drawImage(shrunk, 0, 0, size, size);
  return small;
}
const moon = async (size, r = 400) => shrink(await engrave(1024, 1024, [512, 512, r], { fine: Math.min(18, 3790 / size) }), size);
window.tile = async (size, inset, simple) => {
  const scale = simple ? 8 : 1;
  const canvas = blank(size * scale);
  const c = canvas.getContext("2d");
  c.scale(scale * size, scale * size);
  c.translate(inset, inset);
  c.scale(1 - 2 * inset, 1 - 2 * inset);
  c.beginPath();
  c.roundRect(0, 0, 1, 1, 0.225);
  c.fillStyle = "${INK}";
  c.fill();
  c.fillStyle = "${TEXT}";
  if (simple) c.fill(new Path2D(simple), "evenodd");
  else c.drawImage(await moon(size), 0, 0, 1, 1);
  const small = blank(size);
  const s = small.getContext("2d");
  s.imageSmoothingQuality = "high";
  s.drawImage(canvas, 0, 0, size, size);
  return read(small);
};
window.bold = async (look) => {
  const canvas = blank(1024);
  const c = canvas.getContext("2d");
  c.lineCap = c.lineJoin = "round";
  const engraved = engraver(c, { ...look, fine: 10.5, bold: ${JSON.stringify(BOLD)} });
  engraved.measure(370);
  engraved.face(512, 512);
  return read(canvas);
};
window.layer = async (size, r) => read(await moon(size, r));
window.banner = async (width, height) => {
  const canvas = blank(width, height);
  const c = canvas.getContext("2d");
  c.fillStyle = "${INK}";
  c.fillRect(0, 0, width, height);
  const r = height * 0.41;
  c.drawImage(await engrave(width, height, [width - r - height * 0.13, height / 2, r], { stars: ${JSON.stringify(STARS)} }), 0, 0);
  const scale = (width * 0.36) / ${word.width};
  c.translate(width * 0.075, (height - ${word.height} * scale) / 2);
  c.scale(scale, scale);
  c.fillStyle = "${TEXT}";
  c.fill(new Path2D("${word.d}"));
  return read(canvas);
};
`;

const chrome = await launch();
try {
  const tab = await chrome.tab();
  await tab.run(page);
  const png = async (call: string) => Buffer.from(await tab.run<string>(`return ${call}`), "base64");
  const tile = (size: number, inset = 0) =>
    png(`tile(${size}, ${inset}, ${size < 128 ? JSON.stringify(simpleFace(0.5, size < 32 ? 0.41 : 0.39, size < 32)) : null})`);
  const solid = (image: Buffer, background = INK) => sharp(image).flatten({ background }).removeAlpha().png({ compressionLevel: 9 }).toBuffer();

  const drawn = new Map<number, Buffer>();
  for (const size of DESKTOP) drawn.set(size, await tile(size));
  const some = (sizes: number[]) => sizes.map((size): [number, Buffer] => [size, drawn.get(size)!]);
  for (const [size, image] of some([48, 128, 512])) await save(`crates/meh-app/icons/${size}.png`, image);
  await save("crates/meh-app/icons/meh.ico", ico(some([16, 24, 32, 48, 64, 256])));
  const mac: [string, number][] = [["icp4", 16], ["icp5", 32], ["ic07", 128], ["ic08", 256], ["ic09", 512], ["ic10", 1024], ["ic11", 32], ["ic12", 64], ["ic13", 256], ["ic14", 512]];
  const parts: [string, Buffer][] = [];
  for (const [kind, size] of mac) parts.push([kind, await tile(size, 0.0977)]);
  await save("crates/meh-app/icons/meh.icns", icns(parts));

  const site = "web/site/public";
  await save(`${site}/favicon.ico`, ico(some([16, 32, 48])));
  await save(`${site}/favicon.svg`, svg(32, 32, `<rect width="32" height="32" rx="7.2" fill="${INK}"/><path fill="${TEXT}" fill-rule="evenodd" d="${simpleFace(16, 13.12, true)}"/>`));
  await save(`${site}/apple-touch-icon.png`, await solid(await png("layer(180)")));
  await save(`${site}/icon-192.png`, await tile(192));
  await save(`${site}/icon-512.png`, drawn.get(512)!);
  await save(`${site}/icon-maskable.png`, await solid(await png("layer(512)")));
  await save(`${site}/share.png`, await solid(await png("banner(1200, 630)")));

  const sun = await png(`bold(${JSON.stringify(DAY)})`);
  const moon = await png(`bold(${JSON.stringify(NIGHT)})`);
  await save("brand/banner.png", await solid(await png("banner(1500, 500)")));
  await save("brand/ios/icon.png", await solid(sun, DAY.ground));
  await save("brand/ios/icon-dark.png", moon);
  await save("brand/ios/icon-tinted.png", await sharp(moon).greyscale().toColourspace("srgb").png().toBuffer());
  const appIcon = "ios/Meh/Assets.xcassets/AppIcon.appiconset";
  for (const name of ["icon.png", "icon-dark.png", "icon-tinted.png"]) await save(`${appIcon}/${name}`, await readFile(new URL(`brand/ios/${name}`, root)));
  await save("brand/android/foreground.png", await png("layer(432, 290)"));
  await save("brand/android/monochrome.svg", svg(108, 108, `<path fill="#fff" fill-rule="evenodd" d="${simpleFace(54, 28, false)}"/>`));
  await save("brand/android/notification.svg", svg(24, 24, `<path fill="#fff" fill-rule="evenodd" d="${simpleFace(12, 11, true)}"/>`));
  await save("brand/android/play-icon.png", await solid(await png("layer(512)")));
  await save("brand/android/play-feature.png", await solid(await png("banner(1024, 500)")));
} finally {
  await chrome.close();
}

await save("brand/moon.svg", engraving(NIGHT, 240, 1.01));
await save("brand/sun.svg", engraving(DAY, 200, 1.55));
for (const path of ["brand/face.svg", "crates/meh-app/logos/meh-face.svg"]) {
  await save(path, svg(24, 24, `<path fill-rule="evenodd" d="${simpleFace(12, 12, true)}"/>`));
}
for (const [on, colour] of [["dark", TEXT], ["light", DAY.ink]]) {
  await save(`brand/wordmark-on-${on}.svg`, svg(word.width, word.height, `<path fill="${colour}" d="${word.d}"/>`));
  await save(`brand/logo-on-${on}.svg`, logo(word, colour));
}

function ico(images: [number, Buffer][]): Buffer {
  const head = Buffer.alloc(6 + 16 * images.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(images.length, 4);
  let at = head.length;
  images.forEach(([size, png], index) => {
    const entry = 6 + 16 * index;
    head.writeUInt8(size % 256, entry);
    head.writeUInt8(size % 256, entry + 1);
    head.writeUInt16LE(1, entry + 4);
    head.writeUInt16LE(32, entry + 6);
    head.writeUInt32LE(png.length, entry + 8);
    head.writeUInt32LE(at, entry + 12);
    at += png.length;
  });
  return Buffer.concat([head, ...images.map(([, png]) => png)]);
}

function icns(parts: [string, Buffer][]): Buffer {
  const pieces = parts.map(([kind, png]) => {
    const head = Buffer.alloc(8);
    head.write(kind, "latin1");
    head.writeUInt32BE(png.length + 8, 4);
    return Buffer.concat([head, png]);
  });
  const head = Buffer.alloc(8);
  head.write("icns", "latin1");
  head.writeUInt32BE(8 + pieces.reduce((sum, piece) => sum + piece.length, 0), 4);
  return Buffer.concat([head, ...pieces]);
}
