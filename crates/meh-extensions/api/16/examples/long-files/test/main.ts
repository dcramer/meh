import { assert, render, test, type Samples } from "meh/test";

const thread = {
  changes: [{ path: "cart.ts", added: 300, removed: 2 }],
  diffs: { "cart.ts": "+ a line" },
};

export const samples: Samples = { panel: { thread } };

test("long files can be split up", async () => {
  const panel = await render.panel({ thread });
  assert.match(panel.text, /cart\.ts/);
  const { effects } = await panel.click("Split them up");
  assert.deepEqual(effects.sent, ["Split these into smaller files:\n\ncart.ts"]);
});
