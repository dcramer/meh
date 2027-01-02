import { assert, render, test, type Effects, type MockProject, type MockThread, type Samples, type Rendered } from "meh/test";
import type { Listed, State } from "meh";

const ID = "00000000010000000000000001";
const STATES: State[] = ["needs_you", "failed", "unread", "working", "later", "quiet"];

const below: Listed = { id: "00000000020000000000000002", title: "Write tests", parent: ID, state: "working" };
const thread: MockThread = {
  id: ID,
  title: "Make the cart faster",
  project: "shop",
  is_chat: false,
  pull_request: { number: 7, url: "https://github.com/acme/shop/pull/7", state: "open" },
  github: { repository: "acme/shop" },
  saved: { "cart.ts": "basket" },
  saved_for_project: [1, 2],
  branch: "faster-cart",
  changes: [
    { path: "src/cart.ts", added: 300, removed: 2 },
    { path: "src/api.ts", added: 3, removed: 0 },
  ],
  diffs: { "src/cart.ts": "@@ -1,2 +1,3 @@\n const a = 1;\n+console.log(a);\n const b = 2;\n" },
  files: { "src/cart.ts": "const a = 1;\n", "src/api/index.ts": "", "big.log": { too_big: true }, "logo.png": { not_text: true }, "gone.ts": null },
  subthreads: [below],
};
const project: MockProject = {
  id: ID,
  name: "shop",
  threads: [{ id: ID, title: "Make the cart faster", state: "unread" }, below, ...STATES.map((state, at) => ({ id: `${ID.slice(0, 9)}${at + 4}${ID.slice(10)}`, title: state, state }))],
};

export const samples: Samples = { panel: { thread }, page: { project } };

const none: Effects = { sent: [], started: [], saved: [], saved_for_project: [], posted: [], sends_threads_to: [] };

test("a glance counts what changed", async () => {
  assert.deepEqual(await render.glance({ thread }), { says: "Changed", more: "2 files", counts: [303, 2], badge: 2, failed: true });
  assert.equal(await render.glance({ thread: { changes: [] } }), undefined);
});

test("it opens, looks for and picks what it shows", async () => {
  const panel: Rendered = await render.panel({ thread });
  assert.deepEqual(panel.requests, []);
  const words = await (await panel.open("Words")).search("cart");
  assert.match(words.text, /Looking for cart/);
  assert.equal((await words.pick("Keep for", "A week")).effects.started[0]?.text, "Keep it for 7 days");
  assert.deepEqual((await words.pick("Keep for", "Off")).effects.saved, [null]);
  const start = await words.open("Start");
  assert.equal(start.data.view, "rows");
  const code = await (await panel.open("Lists")).open("cart.ts");
  assert.deepEqual(code.data, { view: "code", path: "src/cart.ts", text: "const a = 1;\n", line: 2, saves: true });
});

test("it knows its thread", async () => {
  const { text } = await (await render.panel({ thread })).open("What it knows");
  for (const its of [ID, "shop", "acme/shop", "faster-cart", "api/, cart.ts", "Write tests: Working, true", "It's too big", "It isn't text", "It isn't there"]) assert.ok(text.includes(its), its);
});

test("a click does what it says", async () => {
  const words = await (await render.panel({ thread })).open("Words");
  assert.deepEqual((await words.click("Send it")).effects, { ...none, sent: ["Look at cart.ts"] });
  const renamed = await words.click("Rename it", { typed: "basket" });
  assert.deepEqual(renamed.effects, { ...none, saved: [{ "cart.ts": "basket" }], saved_for_project: [{ last: "basket" }] });
  const lists = await (await render.panel({ thread })).open("Lists");
  assert.deepEqual((await lists.row("cart.ts").click("Send it")).effects.sent, ["Look at cart.ts"]);
  assert.match(lists.row("file", 0).text, /file/);
});

test("a page lists its threads", async () => {
  const page = await render.page({ project });
  assert.match(page.row("Write tests").text, /Working/);
  assert.match((await page.open("quiet")).text, /shop string/);
  await assert.rejects(page.open("gone"), /gone/, "there's no such row");
});
