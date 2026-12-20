import { heightOf, linesOf, widthOf } from "./lettering.js";

const WIDE = { width: 736, edge: 28, moon: 26, lane: 96, bend: 84, loop: 27, under: 22 };
const NARROW = { width: 350, main: 28, lane: 76, words: 104, moon: 24, gap: 22, least: 56 };

const sum = (all) => all.reduce((total, one) => total + one, 0);
const least = (all) => Math.min(...all);
const most = (all) => Math.max(...all);

function check({ stops, turns }) {
  if (stops.length < 2 || stops.length > 5) throw new Error(`A route has 2 to 5 stops, not ${stops.length}`);
  for (const { name, from, to } of turns) {
    if (!stops[from]) throw new Error(`“${name}” leaves from a stop that isn't there`);
    if (to !== undefined && !stops[to]) throw new Error(`“${name}” goes to a stop that isn't there`);
    if (to === undefined && from === stops.length - 1) throw new Error(`“${name}” can't leave from the last stop`);
  }
}

const curve = (x1, y1, x2, y2) => {
  const middle = (x1 + x2) / 2;
  return `C${middle} ${y1} ${middle} ${y2} ${x2} ${y2}`;
};
const drop = (x1, y1, x2, y2) => {
  const middle = (y1 + y2) / 2;
  return `C${x1} ${middle} ${x2} ${middle} ${x2} ${y2}`;
};

export function layOut({ stops, turns = [], isNarrow = false }) {
  check({ stops, turns });
  return isNarrow ? down(stops, turns) : across(stops, turns);
}

function across(stops, turns) {
  const { width, edge, moon, lane, bend, loop, under } = WIDE;
  const last = stops.length - 1;
  const parts = stops.slice(0, last).map(({ isLong }) => (isLong ? 2.1 : 1));
  const part = (width - 2 * edge) / sum(parts);
  const xOf = (at) => edge + part * sum(parts.slice(0, at));
  const after = (at) => part * parts[Math.min(at, last - 1)];
  const before = (at) => part * parts[Math.max(at - 1, 0)];
  const words = [];
  const roomFor = (at) => (at === 0 ? after(at) * 0.62 : at === last ? before(at) * 0.62 : least([before(at), after(at)]) - 14);
  const tall = most(stops.map((stop, at) => heightOf(stop, roomFor(at))));
  const main = tall + 10 + moon;
  stops.forEach((stop, at) => {
    const room = roomFor(at);
    const x = at === 0 ? 0 : at === last ? width - room : xOf(at) - room / 2;
    words.push({ ...stop, say: undefined, x, y: main - moon - 8 - tall, width: room, height: tall, side: at === 0 ? "start" : at === last ? "end" : "middle", sits: "low" });
    if (!stop.say) return;
    const between = after(at) - 2 * moon - 6;
    if (widthOf(stop.say) > between) throw new Error(`“${stop.say}” is too long for its part of the route`);
    words.push({ say: stop.say, x: xOf(at) + moon + 3, y: main - 30, width: between, height: 20, side: "middle", sits: "low" });
  });
  const lines = [{ is: "goes", path: `M${xOf(0)} ${main}H${xOf(last)}`, points: stops.slice(1).map((_, at) => [xOf(at) + after(at) / 2, main, 0]) }];
  const marks = [];
  const used = [];
  let bottom = main + moon;

  const laneFor = (from, to) => {
    const row = Array.from({ length: used.length + 1 }, (_, at) => at).find((at) => !(used[at] ?? []).some(([a, b]) => from < b && to > a));
    (used[row] ??= []).push([from, to]);
    return row;
  };
  const say = (label, x, y, room, side) => {
    const height = heightOf(label, room);
    words.push({ ...label, x, y, width: room, height, side, sits: "high" });
    bottom = Math.max(bottom, y + height);
  };

  for (const turn of turns) {
    const { from, to, is = "waits" } = turn;
    const start = xOf(from);
    if (to === from) {
      const y = main + moon + loop - 6;
      const room = Math.min(least([before(from), after(from)]) - 20, 190);
      laneFor(start - room / 2, start + room / 2);
      lines.unshift({ is, path: `M${start - loop} ${y}A${loop} ${loop} 0 1 1 ${start + loop} ${y}A${loop} ${loop} 0 1 1 ${start - loop} ${y}`, points: [[start, y + loop, 180]] });
      const x = Math.min(Math.max(start - room / 2, 0), width - room);
      say(turn, x, y + loop + 14, room, x === 0 && from === 0 ? "start" : "middle");
      continue;
    }
    if (to !== undefined) {
      const end = xOf(to);
      const way = Math.sign(end - start);
      const long = Math.min(bend, Math.abs(end - start) / 2 - 14);
      const row = laneFor(least([start, end]) + 1, most([start, end]) - 1);
      const y = main + lane * (row + 1);
      const [a, b] = [start + way * long, end - way * long];
      const middle = turn.or ? Math.min(a + 96, b - 40) : (a + b) / 2;
      lines.unshift(
        { is, path: `M${start} ${main}${curve(start, main, a, y)}H${middle}`, points: [] },
        { is: turn.then ? "saved" : is, path: `M${middle} ${y}H${b}${curve(b, y, end, main)}`, points: turn.then ? [] : [[(middle + b) / 2, y, way > 0 ? 0 : 180]] },
      );
      marks.push({ is, x: middle, y });
      if (turn.then) say(turn.then, end - long / 2 + 34, main + moon + 14, after(to) - 20, "start");
      const room = turn.or ? middle - start - 50 : Math.min(Math.abs(end - start) - 24, 240);
      say(turn, turn.or ? start + 60 : middle - room / 2, y + under, room, turn.or ? "start" : "middle");
      if (turn.or) {
        (used[row + 1] ??= []).push([middle, middle + 270]);
        ends(turn.or, middle, y, y + lane);
      }
      continue;
    }
    ends(turn, start, main, main + lane * (laneFor(start + 1, Math.min(start + 270, width)) + 1));
  }

  function ends(turn, start, y1, y2) {
    const { is = "waits" } = turn;
    const room = Math.min(width - start - bend + 30, 250);
    const stop = Math.min(width - 12, start + bend + most([90, Math.min(room, widthOf(turn.name) * 1.2)]));
    lines.unshift({ is, path: `M${start} ${y1}${curve(start, y1, start + bend, y2)}H${stop}`, points: [[(start + bend + stop) / 2, y2, 0]] });
    marks.push({ is, x: stop, y: y2, isEnd: true });
    say(turn, start + bend - 24, y2 + under - 4, room, "start");
  }

  return { width, height: bottom + 4, lines, marks, words, moons: stops.map((stop, at) => ({ x: xOf(at), y: main, size: moon, isYours: stop.is === "you" })) };
}

function down(stops, turns) {
  const { width, main, lane, words: left, moon, gap, least: low } = NARROW;
  const room = width - left;
  const words = [];
  const [lines, marks, moons] = [[], [], []];
  let y = 0;
  const place = (label) => {
    const height = Math.max(heightOf(label, room), low);
    const middle = y + height / 2;
    words.push({ ...label, say: undefined, x: left, y, width: room, height, side: "start", sits: "middle" });
    y += height + gap;
    return middle;
  };
  const at = [];
  const later = [];
  stops.forEach((stop, i) => {
    at[i] = place(stop);
    moons.push({ x: main, y: at[i], size: moon, isYours: stop.is === "you" });
    if (stop.say) {
      const height = linesOf(stop.say, room, 6.9) * 17;
      words.push({ say: stop.say, x: left, y: y - 6, width: room, height, side: "start", sits: "middle" });
      y += height + gap - 6;
    }
    for (const turn of turns.filter(({ from }) => from === i)) {
      const middle = place(turn);
      const { is = "waits", to } = turn;
      if (to === i) {
        lines.push({ is, path: `M${main} ${at[i]}${drop(main, at[i], lane, middle - 15)}M${lane - 15} ${middle}A15 15 0 1 1 ${lane + 15} ${middle}A15 15 0 1 1 ${lane - 15} ${middle}`, points: [[lane, middle + 15, 180]] });
        continue;
      }
      lines.push({ is, path: `M${main} ${at[i]}${drop(main, at[i], lane, middle)}`, points: [] });
      marks.push({ is, x: lane, y: middle, isEnd: to === undefined });
      const from = turn.then ? place(turn.then) : middle;
      if (turn.or) {
        const end = place(turn.or);
        lines.push({ is: turn.or.is ?? "waits", path: `M${lane} ${middle}V${end}`, points: [] });
        marks.push({ is: turn.or.is ?? "waits", x: lane, y: end, isEnd: true });
      }
      if (to !== undefined) later.push({ turn, middle, from, is });
    }
  });
  for (const { turn, middle, from, is } of later) {
    const end = at[turn.to];
    const isBack = end < middle;
    const kind = turn.then ? "saved" : is;
    const path = isBack ? `M${lane} ${middle}V${end + 50}${drop(lane, end + 50, main, end)}` : `M${lane} ${middle}V${Math.max(from, middle)}${drop(lane, Math.max(from, middle), main, end)}`;
    lines.push({ is: kind, path: turn.or ? `M${lane} ${middle}${drop(lane, middle, main, from + 10)}` : path, points: isBack ? [[lane, (middle + end) / 2, -90]] : [] });
  }
  lines.push({ is: "goes", path: `M${main} ${at[0]}V${at.at(-1)}`, points: [] });
  return { width, height: y - gap + 2, lines, marks, words, moons };
}
