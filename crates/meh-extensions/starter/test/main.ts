import { assert, render, test, type Samples } from "meh/test";

const thread = { title: "Make the cart faster", changes: [{ path: "src/cart.ts", added: 30, removed: 2 }] };

export const samples: Samples = { panel: { thread } };

test("it lists what changed", async () => {
  const panel = await render.panel({ thread });
  assert.match(panel.text, /src\/cart\.ts/);
  assert.equal((await render.glance({ thread }))?.more, "1 file changed");
});

test("a click asks for an explanation", async () => {
  const panel = await render.panel({ thread });
  const { effects } = await panel.click("Explain the changes");
  assert.deepEqual(effects.sent, ["Explain what you changed, in two sentences."]);
});
