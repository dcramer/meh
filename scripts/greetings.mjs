import { createRequire } from "node:module";
import { mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { plate } from "../web/site/src/plates/scenes.js";
import { ellipse, smooth } from "../web/site/src/plates/tools.js";

const sharp = createRequire(new URL("../web/site/package.json", import.meta.url))("sharp");
const folder = new URL("../brand/greetings/", import.meta.url);
const color = "var(--on-band)",
  bg = "var(--band)";
const at = (x, y, scale, turn, art) => `<g transform="translate(${x} ${y}) rotate(${turn}) scale(${scale})">${art}</g>`;

function typewriter(dark, phase, writing) {
  const part = (fn) => plate(dark, fn);
  const sheet = part(({ paper, line, loop }) => {
    const edge = [[224, 5], [499, 5], [507, 27], [509, 58], [509, 164], [238, 164], [238, 57], [234, 24]];
    paper(edge, (x, y) => 0.08 + 0.38 * Math.exp(-y / 13) + Math.max(0, y - 100) * 0.012, { gap: 4, outline: 2 });
    loop(edge, 2);
    for (let j = 0; writing && j < 5; j++) {
      for (let i = 0; i < (j === 4 ? 1 : 3); i++) {
        const x = 258 + i * 58 + j * 1.5;
        line(
          [[x, 28 + j * 11], [x + 21 + 26 * Math.abs(Math.sin(j * i + 2 * i + j)), 28 + j * 11]],
          2.6,
          "var(--black)",
        );
      }
    }
  });
  const front = part(({ hatch, loop, arc, lathe, line, fill, tube }) => {
    const metal = (p, n = 0.3, angle = 0, outline = 2.1) => hatch(p, n, { outline, gap: 3.65, lean: angle });
    for (let i = 0; i < 6; i++) {
      const w = 303 - i * 18;
      line(
        [[375 - w + Math.sin(i * 53) * 14, 287 + i * 4], [375 + w, 287 + i * 4]],
        1.4 - i * 0.15,
      );
    }
    for (let x of [239, 510]) lathe([x, 278], [x, 294], 26, { gap: 3.5, tilt: 0.14 });
    tube(
      [[167, 120], [117, 63], [40, 63]],
      4.2,
      { outline: 1.9 },
    );
    lathe([36, 63], [85, 63], 9, { tilt: 0.28, gap: 4, outline: 2 });
    lathe([123, 106], [617, 106], 7, { tilt: 0.01, outline: 2 });
    for (const x of [125, 614]) {
      lathe([x - 15, 106], [x + 15, 106], 20, { tilt: 0.16, gap: 4.8, outline: 2 });
      for (let i = 0; i < 5; i++)
        line([[x - 12, 94 + i * 6], [x + 13, 94 + i * 6]], 1.25);
    }
    metal(
      [[161, 89], [579, 89], [586, 96], [586, 126], [156, 126], [156, 98]],
      0.22,
      0,
      2,
    );
    metal(
      [[238, 87], [509, 87], [509, 128], [238, 128]],
      0.94,
      0,
      1,
    );
    lathe([169, 104], [575, 104], 4, { tilt: 0 });
    for (let x of [221, 522]) lathe([x - 7, 104], [x + 7, 104], 11, { gap: 4, tilt: 0.1 });
    metal(
      [[163, 125], [580, 125], [580, 145], [163, 145]],
      0.68,
      0.2,
    );
    for (let x = 172; x < 579; x += 5)
      line([[x, 127], [x, x % 25 === 2 ? 139 : 133]], 1.4);
    const box = [[180, 147], [199, 135], [544, 135], [565, 147], [592, 259], [591, 279], [581, 289], [161, 289], [150, 279], [150, 259]];
    metal(box, (x, y) => 0.18 + 0.32 * Math.sin(x / 158) + 0.12 * Math.cos(y / 9), 0.02, 2.4);
    metal(
      [[157, 265], [586, 265], [586, 281], [157, 281]],
      0.16,
      0,
    );
    line([[153, 272], [590, 272]], 1.7);
    metal(
      [[200, 170], [541, 170], [566, 259], [174, 259]],
      0.07,
      0,
    );
    metal(
      [
        [179, 150],
        [194, 134],
        [292, 134],
        [312, 145],
        [434, 145],
        [453, 134],
        [545, 134],
        [563, 150],
        [559, 185],
        [182, 185],
      ],
      (x, y) => 0.68 - (y - 130) * 0.007 - 0.15 * Math.cos(x / 40),
      0.12,
    );
    for (let x of [238, 503]) {
      metal(ellipse(x, 151, 34, 11), 0.18, 0);
      arc(x, 151, 24, 7, 0, 6.283, 1.3);
      arc(x, 151, 10, 4, 0, 6.283, 1.5);
    }
    for (let i = 0; i < 24; i++) {
      const a = (i - 12) * 0.085;
      line([[372 + Math.sin(a) * 70, 130 + Math.cos(a) * 47], [372 + Math.sin(a) * 24, 123 + Math.cos(a) * 17]], 1.8);
    }
    line([[179, 181], [562, 181]], 1.5);
    metal(
      [[360, 135], [354, 111], [361, 111], [367, 122], [377, 122], [382, 111], [389, 111], [384, 135]],
      0.35,
      0,
      1.8,
    );
    for (let j = 0; j < 4; j++) {
      const n = j % 2 === 0 ? 11 : 12;
      for (let i = 0; i < n; i++) {
        const x = 371 + (i - (n - 1) / 2) * (29 + j * 0.95),
          y = 194 + j * 16;
        line([[x, y], [x, y + 12]], 4.1);
        fill(ellipse(x, y + 3, 11, 6), bg);
        loop(ellipse(x, y + 3, 11, 6), 1.5);
        fill(ellipse(x, y, 11, 6), bg);
        loop(ellipse(x, y, 11, 6), 2.5);
        line([[x - 2, y], [x + 2, y]], 2.1);
      }
    }
    metal(
      [[257, 253], [487, 253], [491, 263], [253, 263]],
      0.7,
      0,
    );
  });

  const page = at(0, writing ? 0 : 50, 1, 0, sheet);
  return at(167, 36, 0.88, 0, page + front + papers(dark, phase));
}

function papers(d, i) {
  if (i === 0) return "";
  const crinkle = plate(d, scraps);
  let balls = at(12, 244, 1.04, -10, crinkle);
  if (i === 2) balls = at(-75, 238, 1.07, 47, crinkle) + at(-33, 174, 0.99, 13, crinkle) + balls + at(-35, 251, 0.93, 87, crinkle);
  return (
    "<g>" +
    Array.from(
      { length: 5 },
      (_, k) =>
        '<path stroke="white" stroke-width="1.4" d="M' + (i === 2 ? -152 + k * 14 : -50 + k * 10) + " " + (279 + 5 * k) + 'H170"/>',
    ).join("") +
    balls +
    "</g>"
  );
}

const radii = [70, 51, 30];
function sewing(dark, i, writing) {
  const r = radii[i];
  const start = "M" + (531 - r) + " 202";
  const paths = [
    "C411 249 381 270 351 275C301 283 232 251 195 257C156 263 153 284 135 294C126 301 115 307 109 320",
    "C425 261 325 301 302 218C284 151 389 178 361 240C316 333 198 236 150 274C126 286 112 295 109 320",
    "C342 367 248 92 392 168C468 212 276 339 181 257C90 175 249 180 215 232C182 282 109 262 109 320",
  ];
  const taut = "C405 240 343 254 302 257C224 264 196 261 164 268C139 274 120 286 115 298C111 306 110 311 109 320";

  return (
    plate(dark, (tools) => spool(tools, i)) + '<path stroke="white" stroke-width="3.6" d="' + start + (writing ? taut : paths[i]) + '"/>'
  );
}

function floor(line, cx, width, y) {
  for (let k = 0; k < 7; k++) {
    const w = width * Math.sqrt(1 - (k / 7) ** 2);
    for (let j = 0; j < 3; j++) {
      const a = cx - w + (j * w * 2) / 3 + Math.sin(k * 21 + j * 34) * 12,
        b = a + w * 0.63 + 8 * Math.cos(13 * k - 4 * j);
      line(
        [[a, y + k * 4], [b, y + 4 * k]],
        1.3 - k * 0.12,
      );
    }
  }
}
function spool({ line, lathe, arc }, phase) {
  floor(line, 561, 150, 283);
  const x = 535,
    r = radii[phase];
  const rim = (y) => {
    lathe([x, y], [x, y + 20], 83, { tilt: 0.24, gap: 4, outline: 2.2 });
    arc(x, y, 76, 18, 0, Math.PI * 2, 1.25);
  };
  rim(252);
  lathe([x, 88], [x, 257], (t) => r + 6 * Math.sin(Math.PI * t) ** 0.55, {
    tilt: 0.24,
    gap: 4.4,
    outline: 2.2,
    cap: "none",
    grain: (s, a) => 0.055 * Math.sin(s * 0.9 + a),
  });
  for (let i = 0; i < 3; i++) {
    const points = smooth([[x - r - 4, 145 + i * 8], [x - r * 0.5, 171 + i * 8], [x + r * 0.5, 196 + 8 * i], [x + r + 4, 199 + i * 8]]);
    line(points, 5, bg);
    line(points, 2);
  }
  rim(70);
  lathe([x, 68], [x, 71], 23, { tilt: 0.24, cap: "open", gap: 4, outline: 2 });
}
function lamp({ lathe, line, fill, hatch, loop, tube, arc }) {
  const hinge = (x, y, r) => {
    lathe([x - 3, y - 2], [x + 3, y + 2], r, { tilt: 0.85, outline: 1.9 });
    hatch(ellipse(x - 2, y - 1, r * 0.4), 0.45, { gap: 3, outline: 1.8 });
    line([[x - 5, y - 4], [x + 1, y + 2]], 2);
  };
  floor(line, 492, 168, 286);
  const lead = smooth([[573, 279], [615, 283], [642, 274], [679, 282], [699, 312]]);
  line(lead, 4);
  lathe(
    [510, 259],
    [510, 281],
    [[0, 39], [0.5, 87], [0.58, 94], [1, 94]],
    { gap: 4, tilt: 0.16, outline: 2.2 },
  );
  lathe(
    [510, 225],
    [510, 265],
    [[0, 11], [0.6, 11], [0.67, 22], [1, 22]],
    { tilt: 0.2, outline: 2 },
  );
  for (const dx of [-8, 8]) {
    tube(
      [[510 + dx, 237], [578 + dx, 109]],
      5,
      { cut: true, outline: 1.9 },
    );
    tube(
      [[578 + dx, 109], [412 + dx, 42 + dx * 0.85]],
      4,
      { cut: true, outline: 1.9 },
    );
  }
  const spring = (x, y, dx, dy, n) => {
    const p = Array.from({ length: n * 10 }, (_, i) => {
      const t = i / (n * 10),
        a = t * n * Math.PI * 2;
      return [x + t * dx + 6 * Math.sin(a), y + t * dy + 3 * Math.cos(a)];
    });
    line(p, 1.8);
  };
  line([[511, 234], [564, 218], [582, 111]], 2.4);
  spring(561, 218, 15, -80, 14);
  line([[417, 44], [481, 98], [568, 106]], 2.5);
  for (let i = 0; i < 14; i++) arc(486 + i * 5, 98 + i * 0.45, 3, 6, 0, Math.PI * 2, 1.5);
  hinge(510, 233, 13);
  hinge(578, 108, 14);
  hinge(410, 43, 11);
  tube(
    [[407, 42], [385, 68]],
    6,
    { outline: 2 },
  );
  lathe([394, 56], [372, 86], 20, { tilt: 0.22, outline: 2 });
  lathe(
    [378, 81],
    [333, 140],
    [[0, 29], [0.23, 33], [0.32, 38], [0.8, 65], [1, 68]],
    { tilt: -0.25, gap: 4, outline: 2.2 },
  );
  const lip = ellipse(333, 140, 69, 16, { lean: 0.65 });
  fill(lip, bg);
  loop(lip, 2);
  hatch(ellipse(333, 140, 64, 12, { lean: 0.65 }), 0.91, { gap: 4, lean: 0.65, outline: 1.8 });
  const bulb = ellipse(328, 147, 19, 15, { lean: 0.65, from: 0, to: 0.5 });
  fill(bulb, color);
  line(bulb, 2.4);
}
function coffee({ tube, lathe, line, arc, loop, swell, fill }) {
  for (let i = 0; i < 5; i++)
    line(
      [[85 + i * 13, 286 + 4 * i], [341 - i * 17, 286 + i * 4]],
      1.35 - i * 0.11,
    );
  lathe(
    [190, 276],
    [190, 282],
    [[0, 98], [1, 71]],
    { tilt: 0.13, gap: 4, outline: 2 },
  );
  arc(190, 276, 88, 10, 0, Math.PI * 2, 1.45);
  tube(
    [[234, 215], [268, 211], [275, 229], [263, 248], [232, 254]],
    6.5,
    { gap: 3, outline: 1.9 },
  );
  lathe([190, 198], [190, 273], (t) => 56 - 15 * t ** 3, { tilt: 0.2, cap: "open", gap: 4, outline: 2.3 });
  const inside = ellipse(190, 198, 50, 8.7);
  fill(inside, bg);
  loop(inside, 1.5);
  line([[150, 199], [168, 197], [208, 197]], 1.5);
  for (let i = 0; i < 3; i++) {
    const x = 163 + i * 26;
    const steam = smooth([[x, 177], [x + 3, 153], [x - 7, 128], [x - 10, 101], [x + 4, 70 + 12 * Math.cos(i * 3)]]);
    swell(steam.map(([x, y], j) => [x, y, (i === 1 ? 2.9 : 1.9) * Math.sin((Math.PI * j) / steam.length), 0]));
  }
}
function book({ line, paper, loop, fill }) {
  const p = "var(--black)";
  for (let i = 0; i < 4; i++)
    line(
      [[36 + i * 17, 292 + 4 * i], [376 - i * 27, 292 + i * 4]],
      1.5 - i * 0.23,
    );
  for (let s of [-1, 1]) {
    const page = (t, h) => [213 + s * t * 144, h - 22 * Math.sin(t * Math.PI * 0.85) + t * (s === 1 ? -2 : 1)];
    const row = (h, w = 1) => Array.from({ length: 21 }, (_, i) => page((i / 20) * w, h));
    const leaf = (x, y) => [213 + s * (127 * x + 17 * y), 231 + 52 * y - 22 * Math.sin(x * Math.PI * 0.85)];
    line([[213, 296], [213 + s * 150, 276]], 5);
    for (let i = 3; i >= 0; i--) {
      const path = [...Array.from({ length: 16 }, (_, k) => leaf(k / 15, 0)), ...row(283 + i * 3.5).reverse()].map(([x, y]) => [
        x,
        y + i * 1.3,
      ]);
      fill(path);
      loop(path, 1.9);
    }
    paper(
      [...Array.from({ length: 16 }, (_, k) => leaf(k / 15, 0)), ...row(283).reverse()],
      (x, y) => 0.18 + 0.25 * Math.exp(-Math.abs(x - 213) / 22),
      { gap: 4.5, lean: s * 0.12, outline: 1.7 },
    );
    for (let j = 1; j <= 6; j++) {
      for (let k = 0; k < 2; k++) {
        const from = 0.1 + k * 0.41,
          to = from + 0.34 - 0.08 * Math.sin(j * j + k * 12);
        line(
          Array.from({ length: 11 }, (_, i) => leaf(from + ((to - from) * i) / 10, j / 7)),
          1.5,
          p,
        );
      }
    }
  }
}
function moth({ hatch, line, tube }) {
  for (let s of [-1, 1]) {
    const pts = [[2, -7], [17, -23], [35, -28], [32, -15], [25, -4], [16, 4], [24, 6], [17, 16], [9, 17], [1, 8]].map(([x, y]) => [x * s, y]);
    hatch(pts, 0.68, { gap: 3.4, lean: s * 0.63, outline: 2 });
    line([[s * 4, 0], [s * 17, -8], [s * 25, -18]], 1.6);
    line([[s * 2, -6], [s * 5, -19], [s * 11, -24]], 1.5);
  }
  tube(
    [[0, -10], [0, 15]],
    3.2,
    { outline: 1.7 },
  );
}
function late(tools) {
  const { line } = tools;
  for (let i = 0; i < 20; i++) {
    const ang = i * 0.44,
      x = 195 - Math.cos(ang) * 50 - i * 4,
      y = 148 + Math.sin(ang) * 25 - i * 3;
    if (i % 3 !== 2)
      line([[x, y], [x - 3 + 10 * Math.sin(ang), y + 6 * Math.cos(ang)]], 1.45);
  }
}
function scraps({ hatch, line, loop, fill }) {
  const poly = [
    [-45, 1],
    [-38, -25],
    [-21, -29],
    [-16, -42],
    [2, -37],
    [19, -40],
    [31, -25],
    [39, -24],
    [36, -8],
    [47, 3],
    [42, 24],
    [21, 37],
    [3, 33],
    [-9, 41],
    [-27, 36],
    [-39, 15],
  ];
  fill(poly);
  const hubs = [[-20, -6], [5, -17], [23, 4], [6, 19], [-15, 18]];
  const ps = [0, 3, 7, 10, 13, 16];
  for (let i = 0; i < 16; i++) {
    const n = ps.findIndex((a) => a > i) - 1;
    const a = poly[i],
      b = poly[(i + 1) % 16],
      c = hubs[n];
    hatch([a, b, c], [0.25, 0.48, 0.95, 0.2, 0.72, 0.89, 0.25, 0.52, 0.91, 0.06, 0.6, 0.26, 0.35, 0.87, 0.53, 0.7][i], {
      gap: 3.5,
      lean: i * 0.8,
      outline: 1,
    });
    if (i + 1 === ps[n + 1]) hatch([b, c, hubs[(n + 1) % 5]], 0.28 + (n % 3) * 0.22, { gap: 3.7, outline: 1 });
  }
  hatch(hubs, 0.68, { gap: 3.2, lean: 0.88 });
  line([[-15, 18], [5, -17], [6, 19]], 1.7);
  loop(poly, 2.3);
}

function desk(dark, phase, writing) {
  const props = [coffee, book, late];
  let beam = "";
  if (writing || phase === 2) {
    for (let i = 0; i < 36; i++) {
      const t = i / 36;
      const end = 290 + Math.min(86, t * 310) - 18 * t;
      beam += `<path stroke-width="${2.6 - 1.6 * t}" d="M${278 - 212 * t} ${110 + 201 * t}H${end}"/>`;
    }
    for (let i = 0; i < 7; i++) beam += '<path stroke-width="1" d="M333 146L' + (82 + 42 * i) + ' 310"/>';
  }
  const moths = phase === 2 ? at(219, 120, 1, -26, plate(dark, moth)) + at(149, 191, 0.63, 38, plate(dark, moth)) : "";
  return (
    '<g stroke="white" opacity="' + (writing ? 0.85 : 0.42) + '">' + beam + "</g>" + plate(dark, lamp) + plate(dark, props[phase]) + moths
  );
}

async function mask(name, drawing, dark) {
  const paths = drawing
    .replaceAll(color, "white")
    .replaceAll(bg, "black")
    .replaceAll("var(--black)", dark ? "black" : "white");
  const svg =
    '<svg xmlns="http://www.w3.org/2000/svg" width="1520" height="620" viewBox="0 0 760 310" fill="none" stroke-linecap="round" stroke-linejoin="round">' +
    paths +
    "</svg>";
  const alpha = await sharp(Buffer.from(svg)).flatten({ background: "black" }).resize(760).extractChannel(0).raw().toBuffer();
  const rgba = Buffer.alloc(alpha.length * 4, 255);
  for (const [i, value] of alpha.entries()) rgba[4 * i + 3] = value;
  await sharp(rgba, { raw: { width: 760, height: 310, channels: 4 } })
    .png({ compressionLevel: 9 })
    .toFile(fileURLToPath(new URL(name + ".png", folder)));
}

await mkdir(folder, { recursive: true });
for (const [name, draw] of Object.entries({ lamp: desk, typewriter, spool: sewing })) {
  for (const [i, time] of ["morning", "afternoon", "evening"].entries()) {
    for (const dark of [true, false]) {
      for (const writing of [false, true]) {
        await mask([name, time, dark ? "dark" : "light"].join("-") + (writing ? "-writing" : ""), draw(dark, i, writing), dark);
      }
    }
  }
}
