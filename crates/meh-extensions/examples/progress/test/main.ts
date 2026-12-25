import { assert, test, tries, type PretendThread, type Samples } from "meh/test";

const ID = "00000000010000000000000001";
const cart = { id: "00000000020000000000000002", title: "Cart page", parent: ID, state: "working" } as const;
const docs = { id: "00000000030000000000000003", title: "Docs", parent: ID, state: "quiet" } as const;

const thread: PretendThread = {
  id: ID,
  subthreads: [cart, docs],
  work: [
    {
      thread: cart.id,
      plan: { done: 2, doing: 1, of: 5 },
      pull_requests: [{ number: 12, url: "https://github.com/acme/shop/pull/12", state: "open", status: "checks_run" }],
      details: { parts: [{ id: "1", title: "Lay it out", state: "going", from_ms: 0, steps: [], files: [], helpers: [] }] },
    },
  ],
};

export const samples: Samples = { panel: { thread, taps: ["Cart page"] } };

test("it shows all, or only what's working", async () => {
  const all = await tries.panel({ thread });
  assert.equal(all.text, "Cart page: working\nDocs: quiet");
  assert.deepEqual(all.data.threads, [{ thread: cart.id }, { thread: docs.id }]);
  assert.match((await tries.panel({ thread: { subthreads: [] } })).text, /No subthreads/);
});
