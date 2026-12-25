import type { Listed } from "meh";
import { assert, test, tries, type PretendProject, type Samples, type Tried } from "meh/test";

const now = Date.now();
const ago = (minutes: number) => now - minutes * 60_000;
const id = (at: number) => `${at}`.padStart(26, "0");
const [checkout, api, cart, prices, webhooks, docs, footer, packages, archived, beside] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(id) as [string, string, string, string, string, string, string, string, string, string];
const listed = (id: string, title: string, state: Listed["state"], parent?: string): Listed => ({ id, title, state, ...(parent && { parent }) });

const threads = [
  listed(checkout, "Build the checkout", "working"),
  listed(api, "Cart API", "working", checkout),
  listed(cart, "Cart page", "needs_you", checkout),
  listed(prices, "Round prices in every currency the shop has", "quiet", checkout),
  listed(webhooks, "Webhooks", "failed", checkout),
  listed(docs, "Write the docs", "later", api),
  listed(footer, "Fix the footer", "quiet"),
  listed(packages, "Update the packages", "unread", archived),
];
const work: PretendProject["work"] = [
  {
    thread: checkout,
    from_ms: ago(94),
    plan: { done: 2, doing: 1, of: 5 },
    spans: [
      { is: "working", from_ms: ago(94), to_ms: ago(70) },
      { is: "working", from_ms: ago(62) },
    ],
    parts: [
      { id: "1", title: "Look at how orders are made", state: "done", from_ms: ago(93), to_ms: ago(84), did: [{ kind: "read", many: 11 }, { kind: "search", many: 3 }], files: [], helpers: [{ id: "h1", title: "Find each place that makes an order", state: "done", from_ms: ago(92), to_ms: ago(88), result: "Three: the cart, the admin and the import." }] },
      { id: "2", title: "Split it into threads", state: "done", from_ms: ago(83), to_ms: ago(70), did: [{ kind: "other", many: 4 }], files: [], helpers: [] },
      { id: "3", title: "Put it together", state: "going", from_ms: ago(12), did: [{ kind: "read", many: 2 }, { kind: "edit", many: 2 }, { kind: "run", many: 1 }], now: { kind: "run", what: "npm test", about: "Running the shop's tests" }, files: [{ path: "src/checkout.ts", added: 84, removed: 12 }, { path: "src/order.ts", added: 9, removed: 2 }], helpers: [] },
    ],
    details: {
      asked: "Build a checkout that works without an account. Split it up, and tell me before you change how orders are stored.",
      plan: [
        { text: "See how orders are made", status: "done" },
        { text: "Start a thread for each part", status: "done" },
        { text: "Put it together", status: "doing" },
        { text: "Try it with a slow connection", status: "pending" },
        { text: "Open a pull request", status: "pending" },
      ],
      parts: [
        {
          id: "3",
          title: "Put it together",
          asked: "Build a checkout that works without an account.",
          state: "going",
          from_ms: ago(12),
          files: [{ path: "src/checkout.ts", added: 84, removed: 12 }, { path: "src/order.ts", added: 9, removed: 2 }],
          helpers: [],
          steps: [
            { id: "a", kind: "read", what: "src/checkout.ts", from_ms: ago(12), to_ms: ago(12) },
            { id: "b", kind: "edit", what: "src/checkout.ts", from_ms: ago(9), to_ms: ago(8) },
            { id: "c", kind: "edit", what: "src/order.ts", from_ms: ago(6), to_ms: ago(5) },
            { id: "d", kind: "run", what: "npm test", about: "Running the shop's tests", from_ms: ago(2) },
          ],
        },
      ],
    },
  },
  {
    thread: api,
    from_ms: ago(80),
    plan: { done: 3, doing: 1, of: 4 },
    pull_requests: [{ number: 41, url: "https://github.com/acme/shop/pull/41", state: "open", status: "checks_run" }],
    spans: [{ is: "working", from_ms: ago(80) }],
    parts: [
      { id: "1", title: "Keep a cart without an account", state: "done", from_ms: ago(79), to_ms: ago(40), did: [{ kind: "edit", many: 3 }, { kind: "run", many: 6 }], result: "41 passed", files: [{ path: "src/cart.ts", added: 120, removed: 31 }], helpers: [] },
      { id: "2", title: "Remove old carts", state: "going", from_ms: ago(9), did: [{ kind: "read", many: 4 }], now: { kind: "read", what: "src/jobs/clean.ts" }, files: [], helpers: [{ id: "h1", title: "See what else reads a cart", state: "going", from_ms: ago(4), now: { kind: "search", what: "getCart" } }] },
    ],
  },
  {
    thread: cart,
    from_ms: ago(78),
    needs: "answer",
    question: { text: "Should a cart stay when somebody signs in, or take the place of the one in their account?", choices: ["Keep both", "Take its place", "Ask them"] },
    spans: [{ is: "working", from_ms: ago(78), to_ms: ago(31) }, { is: "asking", from_ms: ago(31) }],
    parts: [{ id: "1", state: "done", from_ms: ago(77), to_ms: ago(31), did: [{ kind: "read", many: 5 }, { kind: "edit", many: 2 }], files: [{ path: "src/pages/cart.tsx", added: 64, removed: 8 }, { path: "src/pages/cart.css", added: 22, removed: 0 }], helpers: [] }],
    details: { asked: "Build the page with the cart in it.", question: { text: "Should a cart stay when somebody signs in, or take the place of the one in their account?", choices: ["Keep both", "Take its place", "Ask them"] } },
  },
  { thread: prices, from_ms: ago(76), to_ms: ago(58), answer: "Prices are rounded once, when an order is made.", pull_requests: [{ number: 40, url: "https://github.com/acme/shop/pull/40", state: "merged", status: "merged" }], spans: [{ is: "working", from_ms: ago(76), to_ms: ago(58) }] },
  { thread: webhooks, from_ms: ago(66), to_ms: ago(20), failed: true, problem: "The payment service refused the key.", spans: [{ is: "working", from_ms: ago(66), to_ms: ago(20) }] },
  { thread: docs, from_ms: ago(30), waits: [{ for: "threads", threads: [cart] }], spans: [{ is: "working", from_ms: ago(30), to_ms: ago(26) }] },
  { thread: packages, from_ms: ago(140), to_ms: ago(101), answer: "Everything is up to date, and the tests pass.", spans: [{ is: "working", from_ms: ago(140), to_ms: ago(101) }] },
];
const asked: PretendProject["work"] = [
  {
    thread: beside,
    from_ms: ago(84),
    spans: [{ is: "working", from_ms: ago(84), to_ms: ago(80) }],
    parts: [{ id: "1", title: "Split it in two", state: "done", from_ms: ago(83), to_ms: ago(80), did: [{ kind: "read", many: 6 }], files: [], helpers: [] }],
    waits: [{ for: "threads", threads: [api, cart] }],
    details: { asked: "Keep what somebody puts into the cart, also without an account." },
  },
];
const thread = { id: beside, title: "Keep the cart", subthreads: threads.slice(1, 3).map((it) => ({ ...it, parent: beside })), work: [...asked, ...work] };

export const samples: Samples = { panel: { thread, taps: ["Cart page"] }, page: { project: { threads, work } } };

const shown = ({ data }: Tried) => data.threads.map(({ thread, below }: any) => [thread, below]);

test("a project shows whole families where something goes on", async () => {
  const page = await tries.page({ project: { threads } });
  assert.deepEqual(shown(page), [[checkout, undefined], [api, checkout], [cart, checkout], [prices, checkout], [webhooks, checkout], [docs, api], [packages, archived]]);
  assert.match(page.text, /^Build the checkout, running\n {2}Cart API, running\n {4}Write the docs, waiting\n {2}Cart page, needs you\n/);
  for (const quiet of [[threads[6]!], []]) {
    assert.equal((await tries.page({ project: { threads: quiet } })).text, "Nothing going on");
  }
});

test("beside a thread it shows that and what it started", async () => {
  const panel = await tries.panel({ thread });
  assert.deepEqual(shown(panel), [[beside, undefined], [api, beside], [cart, beside]]);
  assert.equal(panel.text, "Keep the cart\n  Cart API, running\n  Cart page, needs you");
  assert.deepEqual(shown(await tries.panel({ thread: { id: beside, subthreads: [] } })), [[beside, undefined]]);
});

test("a thousand threads with long titles, and a hundred one below the other", async () => {
  const its = (at: number) => `${10_000 + at}`.padStart(26, "0");
  const title = "Look into why the checkout takes longer than it did ".repeat(4);
  const draws = async (length: number, below: (at: number) => number) => {
    const last = length - 1;
    const all = Array.from({ length }, (_, at) => listed(its(at), `${title}${at}`, at === last ? "working" : "quiet", at ? its(below(at)) : undefined));
    const page = await tries.page({ project: { threads: all } });
    assert.equal(shown(page).length, length);
    assert.deepEqual(shown(page)[last], [its(last), its(below(last))]);
    return page.text;
  };
  assert.match(await draws(1000, () => 0), /\nand \d+ more$/);
  assert.match(await draws(50, (at) => at - 1), new RegExp(`\n {98}${title}49, running$`));
});
