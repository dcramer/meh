import { assert, render, test, type Samples } from "meh/test";
import changes from "../tools.meh/main.ts";

const thread = {
  changes: [
    { path: "a.rs", added: 3, removed: 1 },
    { path: "b.rs", added: 1, removed: 0 },
  ],
  diffs: { "a.rs": "+a" },
};

export const samples: Samples = { panel: { thread } };

test("it lists the files, and each opens what changed in it", async () => {
  const panel = await render.panel({ thread });
  assert.equal(panel.text, "[Open a pull request]\n- a.rs (+3 -1)\n- b.rs (+1 -0)");
  assert.deepEqual((await panel.open("a.rs")).data, { view: "diff", path: "a.rs", text: "+a" });
  assert.deepEqual(await render.glance({ thread }), { badge: 2, counts: [4, 1], more: "2 files" });
});

test("nothing changed", async () => {
  assert.equal((await render.panel({ thread: { changes: [] } })).text, "No changes yet");
  assert.equal(await render.glance({ thread: { changes: [] } }), undefined);
});

test("it opens a pull request once, and none from a chat", async () => {
  const panel = await render.panel({ thread });
  const { effects } = await panel.click("Open a pull request");
  assert.match(effects.sent[0]!, /^Commit/);
  const pull_request = { number: 7, url: "https://github.com/acme/shop/pull/7", state: "open" as const };
  for (const more of [{ is_chat: true }, { pull_request }]) {
    const { text } = await render.panel({ thread: { ...thread, ...more } });
    assert.equal(text, "- a.rs (+3 -1)\n- b.rs (+1 -0)");
  }
  const late = async () => changes.panel!.actions!.open!({ pull_request } as never);
  await assert.rejects(late, /has a pull request already/, "also if it got one after it was drawn");
});

test("a thousand files with long names are all there", async () => {
  const long = (at: number) => `src/${"components/".repeat(20)}${at}.ts`;
  const changes = Array.from({ length: 1000 }, (_, at) => ({ path: long(at), added: 1000, removed: at }));
  const many = { changes, diffs: { [long(999)]: "+a" } };
  const panel = await render.panel({ thread: many });
  assert.equal(panel.text.split("\n").length, 1001);
  assert.equal((await panel.open(long(999))).data.text, "+a");
  assert.deepEqual(await render.glance({ thread: many }), { badge: 1000, counts: [1_000_000, 499_500], more: "1000 files" });
});
