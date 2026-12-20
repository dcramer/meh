import assert from "node:assert/strict";
import { test } from "node:test";
import { layOut } from "./drawings/flow.js";

const nodes = {
  agent: { at: [0, 0], name: "Agent" },
  tools: { at: [1, 0], name: "Tools", text: "What it calls, in a few more words than fit on one line" },
  works: { at: [2, 0], name: "Works?", is: "ask" },
  fix: { at: [2, 1], name: "Fix it" },
};
const edges = [
  { from: "agent", to: "tools", say: "Asks" },
  { from: "tools", to: "agent", say: "Answers" },
  { from: "tools", to: "works" },
  { from: "works", to: "fix", say: "No" },
  { from: "fix", to: "agent" },
];
const zones = [{ name: "A device", has: ["agent", "tools"] }];

for (const isNarrow of [false, true]) {
  const drawn = () => layOut({ nodes, edges, zones, isNarrow });
  const of = (all, id) => all.find((box) => box.id === id);
  const where = isNarrow ? "on a phone" : "on a computer";

  test(`everything is inside the drawing ${where}`, () => {
    const { width, height, boxes, areas } = drawn();
    for (const { x, y, width: w, height: h } of [...boxes, ...areas]) assert.ok(x >= 0 && y >= 0 && x + w <= width && y + h <= height);
  });

  test(`no two boxes overlap ${where}`, () => {
    const { boxes } = drawn();
    const apart = (a, b) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
    for (const a of boxes) for (const b of boxes) assert.ok(a === b || apart(a, b), `${a.id} and ${b.id}`);
  });

  test(`there and back are two lines ${where}`, () => {
    const [there, back] = drawn().lines;
    const across = isNarrow ? 0 : 1;
    assert.notEqual(there.points[0][across], back.points[0][across]);
  });

  test(`it goes ${isNarrow ? "down on a phone" : "to the right on a computer"}`, () => {
    const { boxes } = drawn();
    const [agent, tools] = [of(boxes, "agent"), of(boxes, "tools")];
    assert.ok(isNarrow ? tools.y > agent.y && tools.x === agent.x : tools.x > agent.x);
  });
}

test("a drawing that can't be right doesn't build", () => {
  assert.throws(() => layOut({ nodes, edges: [{ from: "agent", to: "nobody" }] }), /There's no nobody/);
  assert.throws(() => layOut({ nodes, edges: [{ from: "agent", to: "tools", say: "Much more than anyone would want to read above one short little arrow" }] }), /too long/);
  assert.throws(() => layOut({ nodes: { ...nodes, far: { at: [4, 0], name: "Far" } }, edges: [] }), /don't fit/);
});
