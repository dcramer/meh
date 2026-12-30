import { assert, cache, render, test, type MockAccount, type Samples } from "meh/test";

const account: MockAccount = {
  signed_in: true,
  responses: {
    "https://acme.dev/items": { json: [{ id: 1, title: "Cached item" }] },
  },
};

export const samples: Samples = {
  page: { account },
};

test("caches items across renders", async () => {
  const handle = await cache.open();
  const first = await render.page({ account, cache: handle });
  assert.equal(first.requests.length, 1);
  assert.match(first.text, /Cached item/);
  const second = await render.page({ account, cache: handle });
  assert.equal(second.requests.length, 0);
  assert.match(second.text, /Cached item/);
});
