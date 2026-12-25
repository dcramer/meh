import { assert, render, test, type MockThread, type Samples } from "meh/test";

const ID = "00000000010000000000000001";
const cart = { id: "00000000020000000000000002", title: "Cart page", parent: ID, state: "working" } as const;
const docs = { id: "00000000030000000000000003", title: "Docs", parent: ID, state: "quiet" } as const;

const thread: MockThread = {
  id: ID,
  subthreads: [cart, docs],
  activity: [
    {
      thread: cart.id,
      plan: { done: 2, in_progress: 1, total: 5 },
      pull_requests: [{ number: 12, url: "https://github.com/acme/shop/pull/12", state: "open", status: "checks_running" }],
      details: { groups: [{ title: "Lay it out", state: "running", steps: [{ kind: "edit", target: "src/cart.tsx" }] }] },
    },
  ],
};

export const samples: Samples = { panel: { thread, clicks: ["Cart page", "Only what's working"] } };

test("it shows all, or only what's working", async () => {
  const all = await render.panel({ thread });
  assert.equal(all.text, "Cart page: working\nDocs: quiet");
  assert.deepEqual(all.data.threads, [{ thread: cart.id }, { thread: docs.id }]);
  const working = await render.panel({ thread, at: { only: "working" } });
  assert.equal(working.text, "[Back]\nCart page: working");
  assert.match((await render.panel({ thread: { subthreads: [] } })).text, /No subthreads/);
});
