const SIZES = {
  wide: { width: 736, gaps: [0, 150, 104, 76], down: 46, widest: 220 },
  narrow: { width: 350, gaps: [0, 62, 40], down: 46, widest: 210 },
};
const EDGE = 14;
const ZONE_NAME = 32;
const NAME = { line: 19, letter: 7.7 };
const TEXT = { line: 16, letter: 6.1 };
const SAY = { line: 15, letter: 6.1 };
const TIP = 5;
const POINT = 16;
const APART = 11;
const ROUND = 9;

const fits = (say, { width, height }) => linesOf(say, width - 8, SAY.letter) * SAY.line <= height;

function linesOf(text, width, letter) {
  if (!text) return 0;
  const most = Math.max(1, Math.floor(width / letter));
  let [lines, used] = [1, 0];
  for (const word of text.split(" ")) {
    const next = used ? used + 1 + word.length : word.length;
    if (used && next > most) [lines, used] = [lines + 1, word.length];
    else used = next;
  }
  return lines;
}

const sum = (all) => all.reduce((total, one) => total + one, 0);
const least = (all) => Math.min(...all);
const most = (all) => Math.max(...all);

export function layOut({ nodes, edges, zones = [], isNarrow = false }) {
  const size = isNarrow ? SIZES.narrow : SIZES.wide;
  const placed = Object.entries(nodes).map(([id, node]) => {
    const [column, row] = isNarrow ? node.at.toReversed() : node.at;
    return { id, ...node, column, row };
  });
  const columns = most(placed.map(({ column }) => column)) + 1;
  const rows = most(placed.map(({ row }) => row)) + 1;
  const gap = size.gaps[columns - 1];
  if (gap === undefined) throw new Error(`${columns} boxes don't fit beside each other${isNarrow ? " on a phone" : ""}`);
  const pad = zones.length ? EDGE : 1;
  const width = Math.min(size.widest, (size.width - 2 * pad - gap * (columns - 1)) / columns);
  const left = (size.width - columns * width - gap * (columns - 1)) / 2;

  const heightOf = (box) => {
    const room = width - 2 * box.inset - (box.glyph ? 22 : 0);
    const text = linesOf(box.text, width - 2 * box.inset, TEXT.letter) * TEXT.line;
    return linesOf(box.name, room, NAME.letter) * NAME.line + text + 20;
  };
  for (const box of placed) {
    box.inset = box.is === "ask" ? POINT + 4 : box.is === "end" ? 16 : 10;
    box.width = width;
    box.height = heightOf(box);
    box.x = left + box.column * (width + gap);
  }
  const holds = zones.map(({ name, has }) => ({ name, boxes: placed.filter(({ id }) => has.includes(id)) }));
  const startsAt = (row) => holds.some(({ boxes }) => least(boxes.map((box) => box.row)) === row);
  const heights = Array.from({ length: rows }, (_, row) => most(placed.filter((box) => box.row === row).map(({ height }) => height)));
  const above = heights.map((_, row) => (row ? size.down : pad) + (startsAt(row) ? ZONE_NAME - (row ? 8 : pad) : 0));
  const topOf = (row) => sum(above.slice(0, row + 1)) + sum(heights.slice(0, row));
  for (const box of placed) {
    box.y = topOf(box.row) + (heights[box.row] - box.height) / 2;
    if (box.is === "ask") box.outline = hexagon(box);
  }
  const at = Object.fromEntries(placed.map((box) => [box.id, box]));

  const lines = edges.map((edge) => {
    const [from, to] = [edge.from, edge.to].map((id) => at[id]);
    if (!from || !to) throw new Error(`There's no ${from ? edge.to : edge.from} in this drawing`);
    const isPair = edges.some((other) => other.from === edge.to && other.to === edge.from);
    const goesDown = (edge.via === "down") !== isNarrow;
    const line = drawLine(from, to, { isPair, goesDown, gap });
    if (edge.say && !fits(edge.say, line.label)) throw new Error(`“${edge.say}” is too long for its arrow`);
    return { say: edge.say, ...line };
  });
  const areas = holds.map(({ name, boxes }) => {
    const [x, y] = [least(boxes.map((box) => box.x)) - EDGE, least(boxes.map((box) => box.row))];
    const top = topOf(y) - ZONE_NAME;
    const bottom = most(boxes.map((box) => topOf(box.row) + heights[box.row])) + EDGE;
    const right = most(boxes.map((box) => box.x + box.width)) + EDGE;
    const comesIn = lines.some(({ points }) => points.some(([px, py], i) => {
      const next = points[i + 1];
      return next && px === next[0] && px < (x + right) / 2 - 1 && px > x && least([py, next[1]]) < top && most([py, next[1]]) > top;
    }));
    return { name, x, y: top, width: right - x, height: bottom - top, isRight: comesIn };
  });
  const height = topOf(rows - 1) + heights[rows - 1] + pad;
  return { width: size.width, height, boxes: placed, areas, lines };
}

function hexagon({ x, y, width, height }) {
  const middle = y + height / 2;
  return `M${x} ${middle}L${x + POINT} ${y}H${x + width - POINT}L${x + width} ${middle}L${x + width - POINT} ${y + height}H${x + POINT}Z`;
}

const middleOf = (box) => [box.x + box.width / 2, box.y + box.height / 2];

function drawLine(from, to, { isPair, goesDown, gap }) {
  const [[fx, fy], [tx, ty]] = [middleOf(from), middleOf(to)];
  const [right, down] = [Math.sign(tx - fx), Math.sign(to.row - from.row)];
  const side = (box, way) => (way > 0 ? box.x + box.width : box.x);
  const end = (box, way) => (way > 0 ? box.y + box.height : box.y);
  if (from.row === to.row) {
    const y = fy + (isPair ? -right * APART : 0);
    const points = [[side(from, right), y], [side(to, -right), y]];
    const x = Math.min(points[0][0], points[1][0]);
    const lies = !isPair || right > 0 ? "above" : "below";
    const height = 48;
    return finish(points, { x: x + 2, y: lies === "above" ? y - height - 3 : y + 3, width: Math.abs(points[1][0] - points[0][0]) - 4, height, side: lies });
  }
  if (from.column === to.column) {
    const x = fx + (isPair ? down * APART : 0);
    const points = [[x, end(from, down)], [x, end(to, -down)]];
    const [middle, height] = [(points[0][1] + points[1][1]) / 2, 34];
    const width = isPair ? from.width / 2 - APART : from.width;
    const lies = !isPair ? "on" : down > 0 ? "after" : "before";
    return finish(points, { x: lies === "on" ? x - width / 2 : lies === "after" ? x + 3 : x - width - 3, y: middle - height / 2, width, height, side: lies });
  }
  if (goesDown) {
    const points = [[fx, end(from, down)], [fx, ty], [side(to, -right), ty]];
    const y = points[0][1] + down * 23;
    return finish(points, { x: fx - from.width / 2, y: y - 17, width: from.width, height: 34, side: "on" });
  }
  const points = [[side(from, right), fy], [tx, fy], [tx, end(to, -down)]];
  const x = right > 0 ? points[0][0] : points[0][0] - gap;
  return finish(points, { x: x + 2, y: fy - 51, width: gap - 4, height: 48, side: "above" });
}

function finish(points, label) {
  const [[bx, by], [ex, ey]] = points.slice(-2);
  const [wx, wy] = [Math.sign(ex - bx), Math.sign(ey - by)];
  const tip = [ex - wx * 3, ey - wy * 3];
  const shown = [...points.slice(0, -1), tip];
  let path = `M${shown[0].join(" ")}`;
  shown.slice(1).forEach(([x, y], i) => {
    const next = shown[i + 2];
    if (!next) return void (path += `L${x} ${y}`);
    const [px, py] = shown[i];
    const [ix, iy, ox, oy] = [Math.sign(x - px), Math.sign(y - py), Math.sign(next[0] - x), Math.sign(next[1] - y)];
    path += `L${x - ix * ROUND} ${y - iy * ROUND}Q${x} ${y} ${x + ox * ROUND} ${y + oy * ROUND}`;
  });
  const wing = (way) => `${tip[0] - wx * TIP + wy * way * TIP} ${tip[1] - wy * TIP + wx * way * TIP}`;
  return { points, path, head: `M${wing(1)}L${tip.join(" ")}L${wing(-1)}`, label };
}
