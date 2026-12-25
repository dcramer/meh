import { assert, render, test, type MockAccount, type Samples } from "meh/test";

const orders = (day: number, hour: number) => Math.max(0, Math.round((day > 4 ? 30 : 18) - Math.abs(hour - (day > 4 ? 14 : 19)) * 3));
const hours = Array.from({ length: 7 * 24 }, (_, at) => ({ day: Math.floor(at / 24), hour: at % 24, orders: orders(Math.floor(at / 24), at % 24) }));
const account: MockAccount = {
  signed_in: true,
  responses: {
    "https://acme.dev/api/orders?weeks=1": { json: { hours } },
    "https://acme.dev/api/orders?weeks=4": { json: { hours: hours.map((it) => ({ ...it, orders: it.orders * 4 })) } },
  },
};

export const samples: Samples = { page: { account, clicks: ["Saturday, 14:00", "4 weeks"] } };

test("it asks for a week of orders", async () => {
  const page = await render.page({ account });
  assert.deepEqual(page.requests, ["https://acme.dev/api/orders?weeks=1"]);
  assert.match(page.text, /^\d+ orders in a week$/);
  assert.equal(page.data.data.hours.length, 168);
  assert.match((await render.page({ account, at: { weeks: 4 } })).text, /in 4 weeks$/);
  const gone = { ...account, responses: { "https://acme.dev/api/orders?weeks=1": { status: 503 } } };
  assert.match((await render.page({ account: gone })).text, /Nothing to show/);
  assert.match((await render.page({ account: { signed_in: false } })).text, /Not signed in/);
});
