import { heightOf, widthOf } from "./lettering.js";

const SIZES = {
  sun: { r: 40, foot: 38 }, planet: { r: 42, foot: 30 }, moon: { r: 31 }, star: { r: 24, side: 21 },
  craft: { r: 34, foot: 26 }, far: { r: 38, side: 30, foot: 24 }, window: { r: 32, foot: 26 }, phone: { r: 33, side: 20 }, log: { r: 30, side: 24 },
};

const WIDE = { width: 736, inset: 14, top: 22, bottom: 20 };
const NARROW = { width: 350, inset: 22, top: 18, bottom: 18 };
const TALLEST = 42;
const UNDER = 7;
const TITLE = 30;
const BOW = 9;

const most = (all) => Math.max(...all);
const mix = (a, b, part) => a + (b - a) * part;

export function layOut({ bodies, beams = [], zones = [], isNarrow = false }) {
  const { width, inset, top, bottom } = isNarrow ? NARROW : WIDE;
  const all = Object.entries(bodies).map(([id, body]) => {
    const size = SIZES[body.is];
    if (!size) throw new Error(`There's no ${body.is} in the sky`);
    const [across, down] = isNarrow ? [body.at[1], body.at[0]] : body.at;
    return { ...body, id, across, down, r: size.r, side: size.side ?? size.r, foot: size.foot ?? size.r };
  });
  const find = (id) => {
    const body = all.find((one) => one.id === id);
    if (!body) throw new Error(`There's no ${id} in the sky`);
    return body;
  };
  const columns = Math.ceil(most(all.map(({ across }) => across))) + 1;
  const rows = Math.ceil(most(all.map(({ down }) => down))) + 1;
  if (columns > (isNarrow ? 3 : 4)) throw new Error("A sky has 4 bodies across and 3 down at most");
  const cell = (width - 2 * inset) / columns;
  for (const body of all) {
    body.x = inset + cell * (body.across + 0.5);
    const isAlone = all.every((other) => other === body || Math.abs(other.down - body.down) >= 1);
    body.room = isAlone && columns > 1 && isNarrow ? 2 * Math.min(body.x, width - body.x) - 32 : Math.min(cell - 12, 210);
    body.tall = heightOf(body, body.room);
  }

  const areas = zones.map(({ name, has }) => ({ name, within: has.map(find) }));
  const startsAt = (row) => areas.some(({ within }) => Math.floor(Math.min(...within.map(({ down }) => down))) === row);
  const endsAt = (row) => areas.some(({ within }) => Math.ceil(most(within.map(({ down }) => down))) === row);
  const crosses = (row) => beams.some(({ from, to }) => {
    const [a, b] = [find(from), find(to)].map(({ down }) => down).toSorted((x, y) => x - y);
    return b - a >= 1 && a < row && b >= row;
  });
  const middles = [];
  let y = top;
  for (let row = 0; row < rows; row++) {
    if (row > 0) y += crosses(row) ? (beams.some(({ say, back }) => say || back) ? 58 : 44) : 26;
    if (row > 0 && endsAt(row - 1)) y += 14;
    if (startsAt(row)) y += TITLE;
    middles[row] = y + TALLEST;
    y += TALLEST + UNDER + most(all.filter(({ down }) => Math.round(down) === row).map(({ foot, tall }) => foot + tall));
  }
  for (const body of all) body.y = mix(middles[Math.floor(body.down)], middles[Math.ceil(body.down)], body.down % 1);
  const height = y + bottom + (endsAt(rows - 1) ? 6 : 0);
  const below = ({ y, foot, tall }) => y + foot + UNDER + tall;

  for (const area of areas) {
    const { within } = area;
    const half = cell / 2 - 3 + (isNarrow ? 14 : 0);
    area.x = Math.min(...within.map(({ x }) => x)) - half;
    area.width = most(within.map(({ x }) => x)) + half - area.x;
    area.y = middles[Math.floor(Math.min(...within.map(({ down }) => down)))] - TALLEST - TITLE;
    area.height = most(within.map(below)) + 12 - area.y;
    const titled = area.x + 18 + widthOf(area.name);
    area.isRight = beams.some(({ from, to }) => {
      const [upper, lower] = [find(from), find(to)].toSorted((one, other) => one.y - other.y);
      return upper.y < area.y && within.includes(lower) && lower.x - BOW < titled + 6;
    });
    for (const body of all) {
      const isInside = body.x > area.x && body.x < area.x + area.width && body.y > area.y && body.y < area.y + area.height;
      if (isInside && !within.includes(body)) throw new Error(`${body.name} isn't in “${area.name}”, but would be drawn there`);
    }
  }

  const lines = [];
  const words = [];
  const tell = (say, at) => {
    if (say) words.push({ say, ...at });
  };
  for (const { from, to, say, back } of beams) {
    const [a, b] = [find(from), find(to)];
    const isBoth = back !== undefined;
    const isLevel = Math.abs(a.y - b.y) < 1;
    const isUpright = Math.abs(a.x - b.x) < 1;
    if (isLevel) {
      const way = Math.sign(b.x - a.x);
      const [start, end] = [a.x + way * (a.side + 9), b.x - way * (b.side + 9)];
      if (Math.abs(a.across - b.across) > 1) throw new Error(`${a.name} can't reach ${b.name} past what's between them`);
      const room = Math.abs(end - start);
      for (const text of [say, back]) if (text && widthOf(text) > room + 12) throw new Error(`“${text}” is too long to go between ${a.name} and ${b.name}`);
      const middle = (start + end) / 2;
      const beam = (x1, x2, y, bow) => lines.push({ path: `M${x1} ${y}Q${middle} ${y + bow} ${x2} ${y}`, tip: [x2, y, x2 > x1 ? 0 : 180] });
      const box = { x: middle - 80, width: 160, height: 17, side: "middle", sits: "middle" };
      const lift = isBoth ? BOW : 0;
      beam(start, end, a.y - lift, isBoth ? -8 : 0);
      tell(say, { ...box, y: a.y - lift - (isBoth ? 26 : 22) });
      if (isBoth) {
        beam(end, start, a.y + lift, 8);
        tell(back === true ? undefined : back, { ...box, y: a.y + lift + 9 });
      }
      continue;
    }
    const isDown = b.y > a.y;
    const [upper, lower] = isDown ? [a, b] : [b, a];
    if (isUpright || isNarrow) {
      if (Math.abs(a.down - b.down) > 1 && isUpright) throw new Error(`${a.name} can't reach ${b.name} past what's between them`);
      const [y1, y2] = [below(upper) + 8, lower.y - lower.r - 7];
      const shift = isBoth ? BOW : 0;
      const middle = (y1 + y2) / 2;
      const beam = (side, isGoingDown) => {
        const [x1, x2] = [upper.x + side, lower.x + side];
        const curve = isUpright ? `M${x1} ${y1}V${y2}` : `M${x1} ${y1}C${x1} ${middle} ${x2} ${middle} ${x2} ${y2}`;
        const back = isUpright ? `M${x1} ${y2}V${y1}` : `M${x2} ${y2}C${x2} ${middle} ${x1} ${middle} ${x1} ${y1}`;
        lines.push({ path: isGoingDown ? curve : back, tip: isGoingDown ? [x2, y2, 90] : [x1, y1, -90] });
      };
      const [x, center] = [(upper.x + lower.x) / 2, width / 2];
      const box = { y: middle - 9, height: 17, sits: "middle" };
      const right = { ...box, x: x + shift + 9, width: Math.min(150, width - x - shift - 9), side: "start" };
      if (!isUpright) {
        if (isBoth) throw new Error(`${a.name} and ${b.name} need a straight line to go there and back`);
        beam(0, isDown);
        const isOutward = Math.abs(lower.x - center) > Math.abs(upper.x - center);
        const outer = isOutward ? lower : upper;
        const isRight = outer.x > x;
        const from = x + (isRight ? 14 : -14);
        tell(say, { height: 17, sits: "middle", y: middle + (isOutward ? -24 : 7), x: isRight ? from : 0, width: isRight ? width - from : from, side: isRight ? "start" : "end" });
        continue;
      }
      beam(-shift, isDown);
      if (isBoth) {
        beam(shift, !isDown);
        const left = { ...box, x: 0, width: x - shift - 9, side: "end" };
        if (say && widthOf(say) > left.width) throw new Error(`“${say}” is too long to go beside the way to ${b.name}`);
        tell(say, left);
        tell(back === true ? undefined : back, right);
      } else tell(say, right);
      continue;
    }
    const way = Math.sign(b.x - a.x);
    const [x1, x2] = [a.x + way * (a.side + 9), b.x - way * (b.side + 9)];
    const middle = (x1 + x2) / 2;
    if (isBoth) throw new Error(`${a.name} and ${b.name} need a straight line to go there and back`);
    lines.push({ path: `M${x1} ${a.y}C${middle} ${a.y} ${middle} ${b.y} ${x2} ${b.y}`, tip: [x2, b.y, way > 0 ? 0 : 180] });
    tell(say, { x: way > 0 ? middle + 8 : middle - 158, y: mix(a.y, b.y, 0.3) - 9, width: 150, height: 17, side: way > 0 ? "start" : "end", sits: "middle" });
  }

  const dust = [];
  const isCrossed = beams.some(({ from, to }) => Math.abs(find(from).down - find(to).down) > 1 || Math.abs(find(from).across - find(to).across) > 1);
  for (let row = 0; row < rows && !isCrossed; row++) {
    for (let column = 0; column < columns; column++) {
      if (all.some(({ across, down }) => Math.abs(across - column) < 1 && Math.abs(down - row) < 1)) continue;
      const [x, y] = [inset + cell * (column + 0.5), middles[row]];
      if (areas.some((area) => x > area.x && x < area.x + area.width && y > area.y && y < area.y + area.height)) continue;
      const lean = (row * 7 + column * 5) % 3;
      dust.push([x - 34 + lean * 9, y + 6 - lean * 8, 5], [x + 12 - lean * 12, y + 34, 3.5], [x + 40, y - 6 + lean * 9, 7]);
    }
  }

  for (const { name, text, x, y, foot, room, tall } of all) words.push({ name, text, x: x - room / 2, y: y + foot + UNDER, width: room, height: tall, side: "middle", sits: "high" });
  return { width, height, bodies: all.map(({ is, x, y, r }) => ({ is, x, y, r })), areas: areas.map(({ within, ...area }) => area), lines, words, dust };
}
