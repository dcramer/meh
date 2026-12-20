import assert from "node:assert/strict";
import { test } from "node:test";
import { WHOLE, isWhole, within, zoomed } from "../src/viewer/zoom.ts";

const picture = { width: 400, height: 200 };
const room = { width: 500, height: 500 };

test("what you point at stays there while you zoom", () => {
  const at = { x: 80, y: -30 };
  const once = zoomed(WHOLE, 2, at);
  const twice = zoomed(once, 5, at);
  for (const { by, x, y } of [once, twice]) assert.deepEqual([(at.x - x) / by, (at.y - y) / by], [80, -30]);
});

test("a picture goes no further than its edge, and stays in the middle where it fits", () => {
  assert.deepEqual(within({ by: 2, x: 900, y: 900 }, picture, room), { by: 2, x: 150, y: 0 });
  assert.deepEqual(within({ by: 4, x: -900, y: -900 }, picture, room), { by: 4, x: -550, y: -150 });
});

test("it never gets smaller than whole", () => {
  assert.ok(isWhole(within({ by: 0.4, x: 30, y: 30 }, picture, room)));
});
