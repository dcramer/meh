// Draws meh's icon, from the moon on the website: node scripts/icons.ts
//
// Needs Chrome, or CHROME naming another one like it. It writes crates/meh-app/icons: PNGs
// for Linux, an .ico for Windows and an .icns for macOS, both of which are PNGs in a row.

import { readFile, writeFile, mkdir } from "node:fs/promises";
import { launch } from "../web/conversation/test/browser/chrome.ts";

const root = new URL("..", import.meta.url);
const to = new URL("crates/meh-app/icons/", root);
const SIZES = [16, 24, 32, 48, 64, 128, 256, 512, 1024];
const INK = "#161719";
const TEXT = "#eceae6";

const face = (await readFile(new URL("web/site/src/face.js", root), "utf8")).replaceAll("export ", "");

/** Runs in the page. `size` is how wide the icon is, `inset` how much of it is empty edge. */
const page = `
${face}
async function icon(size, inset) {
  const scale = size < 128 ? 8 : 1; // Drawn bigger, then shrunk, so thin things stay smooth.
  const canvas = Object.assign(document.createElement("canvas"), { width: size * scale, height: size * scale });
  const c = canvas.getContext("2d");
  c.scale(scale * size, scale * size); // From here on the icon is 1 wide.
  c.translate(inset, inset);
  c.scale(1 - 2 * inset, 1 - 2 * inset);
  c.beginPath();
  c.roundRect(0, 0, 1, 1, 0.225);
  c.fillStyle = "${INK}";
  c.fill();
  if (size < 128) plain(c, size);
  else c.drawImage(await moon(size), 0, 0, 1, 1);
  const small = Object.assign(document.createElement("canvas"), { width: size, height: size });
  const s = small.getContext("2d");
  s.imageSmoothingQuality = "high";
  s.drawImage(canvas, 0, 0, size, size);
  return small.toDataURL("image/png").split(",")[1];
}
/** The site's own, which shrinks badly: its lines run together. */
async function moon(size) {
  const canvas = document.createElement("canvas");
  canvas.style = "position:fixed;left:0;top:0;width:1024px;height:1024px";
  document.body.append(canvas);
  const drawn = draw(canvas, { kind: "moon", ground: "${INK}", ink: "${TEXT}", place: () => [512, 512, 400], stars: null });
  await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  drawn.stop();
  canvas.remove();
  // Half as big each time, so every line counts and they don't shimmer.
  let shrunk = canvas;
  while (shrunk.width / 2 >= size) {
    const half = Object.assign(document.createElement("canvas"), { width: shrunk.width / 2, height: shrunk.width / 2 });
    half.getContext("2d").drawImage(shrunk, 0, 0, half.width, half.width);
    shrunk = half;
  }
  return shrunk;
}
/** The same face with only what you'd see from across the room. */
function plain(c, size) {
  const tiny = size < 32;
  c.fillStyle = "${TEXT}";
  c.beginPath();
  c.arc(0.5, 0.5, tiny ? 0.41 : 0.39, 0, 2 * Math.PI);
  c.fill();
  c.fillStyle = c.strokeStyle = "${INK}";
  c.lineCap = "round";
  c.lineWidth = tiny ? 0.075 : 0.05;
  for (const x of [0.355, 0.645]) {
    // Half an eye under a level lid.
    c.beginPath();
    c.arc(x, 0.45, tiny ? 0.075 : 0.07, 0, Math.PI);
    c.fill();
    c.beginPath();
    c.moveTo(x - 0.1, 0.45);
    c.lineTo(x + 0.1, 0.45);
    c.stroke();
  }
  c.beginPath();
  c.moveTo(0.385, 0.68);
  c.lineTo(0.615, 0.68);
  c.stroke();
}
window.icon = icon;
`;

const chrome = await launch();
try {
  const tab = await chrome.tab();
  await tab.run(page);
  const draw = async (size: number, inset = 0) =>
    Buffer.from(await tab.run<string>(`return icon(${size}, ${inset})`), "base64");
  await mkdir(to, { recursive: true });
  const drawn = new Map<number, Buffer>();
  for (const size of SIZES) drawn.set(size, await draw(size));
  for (const size of [48, 128, 256, 512]) await writeFile(new URL(`${size}.png`, to), drawn.get(size)!);
  await writeFile(new URL("meh.ico", to), ico([16, 24, 32, 48, 64, 256].map((size) => [size, drawn.get(size)!])));
  // macOS icons have an empty edge, so they're as big as their neighbours in the Dock.
  const mac: [string, number][] = [["icp4", 16], ["icp5", 32], ["ic07", 128], ["ic08", 256], ["ic09", 512], ["ic10", 1024], ["ic11", 32], ["ic12", 64], ["ic13", 256], ["ic14", 512]];
  const parts: [string, Buffer][] = [];
  for (const [kind, size] of mac) parts.push([kind, await draw(size, 0.0977)]);
  await writeFile(new URL("meh.icns", to), icns(parts));
} finally {
  await chrome.close();
}

function ico(images: [number, Buffer][]): Buffer {
  const head = Buffer.alloc(6 + 16 * images.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(images.length, 4);
  let at = head.length;
  images.forEach(([size, png], index) => {
    const entry = 6 + 16 * index;
    head.writeUInt8(size % 256, entry); // 256 is written as 0.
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
