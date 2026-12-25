import { assert, test, tries, type PretendAccount, type Samples } from "meh/test";

const orders = (day: number, hour: number) => Math.max(0, Math.round((day > 4 ? 30 : 18) - Math.abs(hour - (day > 4 ? 14 : 19)) * 3));
const hours = Array.from({ length: 7 * 24 }, (_, at) => ({ day: Math.floor(at / 24), hour: at % 24, orders: orders(Math.floor(at / 24), at % 24) }));
const account: PretendAccount = {
  signed_in: true,
  answers: {
    "https://acme.dev/api/orders?weeks=1": { json: { hours } },
  },
};

export const samples: Samples = { page: { account, taps: ["Saturday, 14:00"] } };

test("it asks for a week of orders", async () => {
  const page = await tries.page({ account });
  assert.deepEqual(page.requests, ["https://acme.dev/api/orders?weeks=1"]);
  assert.match(page.text, /^\d+ orders in a week$/);
  assert.equal(page.data.data.hours.length, 168);
  const gone = { ...account, answers: { "https://acme.dev/api/orders?weeks=1": { status: 503 } } };
  assert.match((await tries.page({ account: gone })).text, /Nothing to show/);
  assert.match((await tries.page({ account: { signed_in: false } })).text, /Not signed in/);
});
