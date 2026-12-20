import assert from "node:assert/strict";
import { test } from "node:test";
import { layOut } from "./drawings/route.js";

const stops = [
  { name: "Archived", text: "5 minutes later", say: "All pushed or merged", isLong: true },
  { name: "Clean-up", text: "Your script" },
  { name: "Still safe?", text: "It looks again, because something may have been written since" },
  { name: "You say so", is: "you" },
];
const turns = [
  { from: 0, to: 1, name: "Not pushed yet", text: "It stays", then: { name: "In a snapshot" }, or: { is: "you", name: "It would miss some" } },
  { from: 2, to: 2, name: "Not yet", text: "It waits" },
  { from: 3, to: 1, name: "Again" },
];

for (const isNarrow of [false, true]) {
  const where = isNarrow ? "on a phone" : "on a computer";
  const drawn = layOut({ stops, turns, isNarrow });

  test(`everything is inside the route ${where}`, () => {
    for (const { x, y, width, height } of drawn.words) assert.ok(x >= 0 && y >= -6 && x + width <= drawn.width + 1 && y + height <= drawn.height, `${x} ${y}`);
    for (const { x, y, size } of drawn.moons) assert.ok(x - size >= 0 && x + size <= drawn.width && y + size <= drawn.height);
  });

  test(`no two of its words overlap ${where}`, () => {
    const apart = (a, b) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
    const named = drawn.words.filter(({ name }) => name);
    for (const a of named) for (const b of named) assert.ok(a === b || apart(a, b), `${a.name} and ${b.name}`);
  });

  test(`a stop that's yours is marked ${where}`, () => assert.deepEqual(drawn.moons.map(({ isYours }) => isYours), [false, false, false, true]));
}

test("a route that can't be right doesn't build", () => {
  assert.throws(() => layOut({ stops: stops.slice(0, 1) }), /2 to 5 stops/);
  assert.throws(() => layOut({ stops, turns: [{ from: 7, name: "Lost" }] }), /isn't there/);
  assert.throws(() => layOut({ stops, turns: [{ from: 3, name: "Past the end" }] }), /last stop/);
  assert.throws(() => layOut({ stops: [{ name: "A", say: "Much more than anyone would want to read above one short line, and then some more of it" }, { name: "B" }, { name: "C" }] }), /too long/);
});
