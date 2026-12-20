import assert from "node:assert/strict";
import { test } from "node:test";
import { layOut } from "./drawings/sky.js";

const bodies = {
  agent: { is: "moon", at: [0, 0], name: "Agent" },
  tools: { is: "craft", at: [1, 0], name: "Tools", text: "What it calls, in a few more words than fit on one line" },
  gateway: { is: "sun", at: [2, 0], name: "Gateway" },
  command: { is: "craft", at: [1, 1], name: "A command" },
  you: { is: "star", at: [3, 0.5], name: "You" },
};
const beams = [
  { from: "agent", to: "tools", say: "Asks", back: "Answers" },
  { from: "tools", to: "gateway" },
  { from: "tools", to: "command", say: "Runs it" },
  { from: "gateway", to: "you", say: "News" },
];
const zones = [{ name: "A device", has: ["agent", "tools", "command"] }];

for (const isNarrow of [false, true]) {
  const where = isNarrow ? "on a phone" : "on a computer";
  const drawn = layOut({ bodies, beams, zones, isNarrow });

  test(`everything is inside the sky ${where}`, () => {
    const discs = drawn.bodies.map(({ x, y, r }) => ({ x: x - r, y: y - r, width: 2 * r, height: 2 * r }));
    for (const { x, y, width, height } of [...discs, ...drawn.areas, ...drawn.words]) assert.ok(x >= 0 && y >= 0 && x + width <= drawn.width && y + height <= drawn.height, `${x} ${y}`);
  });

  test(`no two names overlap ${where}`, () => {
    const apart = (a, b) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
    const named = drawn.words.filter(({ name }) => name);
    for (const a of named) for (const b of named) assert.ok(a === b || apart(a, b), `${a.name} and ${b.name}`);
  });

  test(`there and back are two beams ${where}`, () => assert.equal(drawn.lines.length, beams.length + 1));
}

test("a sky that can't be right doesn't build", () => {
  const only = (more) => layOut({ bodies, ...more });
  assert.throws(() => only({ beams: [{ from: "agent", to: "nobody" }] }), /There's no nobody/);
  assert.throws(() => only({ beams: [{ from: "agent", to: "gateway" }] }), /past what's between/);
  assert.throws(() => only({ beams: [{ from: "agent", to: "tools", say: "Much more than fits between them" }] }), /too long/);
  assert.throws(() => only({ zones: [{ name: "A device", has: ["agent", "gateway"] }] }), /would be drawn there/);
  assert.throws(() => layOut({ bodies: { comet: { is: "comet", at: [0, 0], name: "Comet" } } }), /no comet/);
  assert.throws(() => layOut({ bodies: { ...bodies, far: { is: "far", at: [4, 0], name: "Far" } } }), /4 bodies across/);
});
