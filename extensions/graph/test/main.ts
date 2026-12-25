import type { Listed } from "meh";
import { assert, render, test, type MockProject, type Samples, type Rendered } from "meh/test";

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
const activity: MockProject["activity"] = [
  {
    thread: checkout,
    started_ms: ago(94),
    plan: { done: 2, in_progress: 1, total: 5 },
    intervals: [
      { state: "working", started_ms: ago(94), ended_ms: ago(70) },
      { state: "working", started_ms: ago(62) },
    ],
    groups: [
      { id: "1", title: "Look at how orders are made", state: "done", started_ms: ago(93), ended_ms: ago(84), step_counts: [{ kind: "read", count: 11 }, { kind: "search", count: 3 }], subagents: [{ id: "h1", title: "Find each place that makes an order", state: "done", started_ms: ago(92), ended_ms: ago(88), result: "Three: the cart, the admin and the import." }] },
      { id: "2", title: "Split it into threads", state: "done", started_ms: ago(83), ended_ms: ago(70), step_counts: [{ kind: "other", count: 4 }] },
      { id: "3", title: "Put it together", state: "running", started_ms: ago(12), step_counts: [{ kind: "read", count: 2 }, { kind: "edit", count: 2 }, { kind: "run", count: 1 }], current_step: { kind: "run", target: "npm test", description: "Running the shop's tests" }, files: [{ path: "src/checkout.ts", added: 84, removed: 12 }, { path: "src/order.ts", added: 9, removed: 2 }] },
    ],
    details: {
      prompt: "Build a checkout that works without an account. Split it up, and tell me before you change how orders are stored.",
      plan: [
        { text: "See how orders are made", status: "done" },
        { text: "Start a thread for each part", status: "done" },
        { text: "Put it together", status: "in_progress" },
        { text: "Try it with a slow connection", status: "pending" },
        { text: "Open a pull request", status: "pending" },
      ],
      groups: [
        {
          id: "3",
          title: "Put it together",
          prompt: "Build a checkout that works without an account.",
          state: "running",
          started_ms: ago(12),
          files: [{ path: "src/checkout.ts", added: 84, removed: 12 }, { path: "src/order.ts", added: 9, removed: 2 }],
          steps: [
            { id: "a", kind: "read", target: "src/checkout.ts", started_ms: ago(12), ended_ms: ago(12) },
            { id: "b", kind: "edit", target: "src/checkout.ts", started_ms: ago(9), ended_ms: ago(8) },
            { id: "c", kind: "edit", target: "src/order.ts", started_ms: ago(6), ended_ms: ago(5) },
            { id: "d", kind: "run", target: "npm test", description: "Running the shop's tests", started_ms: ago(2) },
          ],
        },
      ],
    },
  },
  {
    thread: api,
    started_ms: ago(80),
    plan: { done: 3, in_progress: 1, total: 4 },
    pull_requests: [{ number: 41, url: "https://github.com/acme/shop/pull/41", state: "open", status: "checks_running" }],
    intervals: [{ state: "working", started_ms: ago(80) }],
    groups: [
      { id: "1", title: "Keep a cart without an account", state: "done", started_ms: ago(79), ended_ms: ago(40), step_counts: [{ kind: "edit", count: 3 }, { kind: "run", count: 6 }], result: "41 passed", files: [{ path: "src/cart.ts", added: 120, removed: 31 }] },
      { id: "2", title: "Remove old carts", state: "running", started_ms: ago(9), step_counts: [{ kind: "read", count: 4 }], current_step: { kind: "read", target: "src/jobs/clean.ts" }, subagents: [{ id: "h1", title: "See what else reads a cart", state: "running", started_ms: ago(4), current_step: { kind: "search", target: "getCart" } }] },
    ],
  },
  {
    thread: cart,
    started_ms: ago(78),
    needs: "answer",
    question: { text: "Should a cart stay when somebody signs in, or take the place of the one in their account?", choices: ["Keep both", "Take its place", "Ask them"] },
    intervals: [{ state: "working", started_ms: ago(78), ended_ms: ago(31) }, { state: "asking", started_ms: ago(31) }],
    groups: [{ id: "1", state: "done", started_ms: ago(77), ended_ms: ago(31), step_counts: [{ kind: "read", count: 5 }, { kind: "edit", count: 2 }], files: [{ path: "src/pages/cart.tsx", added: 64, removed: 8 }, { path: "src/pages/cart.css", added: 22, removed: 0 }] }],
    details: { prompt: "Build the page with the cart in it.", question: { text: "Should a cart stay when somebody signs in, or take the place of the one in their account?", choices: ["Keep both", "Take its place", "Ask them"] } },
  },
  { thread: prices, started_ms: ago(76), ended_ms: ago(58), answer: "Prices are rounded once, when an order is made.", pull_requests: [{ number: 40, url: "https://github.com/acme/shop/pull/40", state: "merged", status: "merged" }], intervals: [{ state: "working", started_ms: ago(76), ended_ms: ago(58) }] },
  { thread: webhooks, started_ms: ago(66), ended_ms: ago(20), failed: true, problem: "The payment service refused the key.", intervals: [{ state: "working", started_ms: ago(66), ended_ms: ago(20) }] },
  { thread: docs, started_ms: ago(30), waiting_on: [{ kind: "threads", threads: [cart] }], intervals: [{ state: "working", started_ms: ago(30), ended_ms: ago(26) }] },
  { thread: packages, started_ms: ago(140), ended_ms: ago(101), answer: "Everything is up to date, and the tests pass.", intervals: [{ state: "working", started_ms: ago(140), ended_ms: ago(101) }] },
];
const besideActivity: MockProject["activity"] = [
  {
    thread: beside,
    started_ms: ago(84),
    intervals: [{ state: "working", started_ms: ago(84), ended_ms: ago(80) }],
    groups: [{ id: "1", title: "Split it in two", state: "done", started_ms: ago(83), ended_ms: ago(80), step_counts: [{ kind: "read", count: 6 }] }],
    waiting_on: [{ kind: "threads", threads: [api, cart] }],
    details: { prompt: "Keep what somebody puts into the cart, also without an account." },
  },
];
const thread = { id: beside, title: "Keep the cart", subthreads: threads.slice(1, 3).map((it) => ({ ...it, parent: beside })), activity: [...besideActivity, ...activity] };

export const samples: Samples = { panel: { thread, clicks: ["Cart page"] }, page: { project: { threads, activity } } };

const threadsOf = ({ data }: Rendered) => data.threads.map(({ thread, parent }: any) => [thread, parent]);

test("a project shows whole families where something goes on", async () => {
  const page = await render.page({ project: { threads } });
  assert.deepEqual(threadsOf(page), [[checkout, undefined], [api, checkout], [cart, checkout], [prices, checkout], [webhooks, checkout], [docs, api], [packages, archived]]);
  assert.match(page.text, /^Build the checkout, running\n {2}Cart API, running\n {4}Write the docs, waiting\n {2}Cart page, needs you\n/);
  for (const quiet of [[threads[6]!], []]) {
    assert.equal((await render.page({ project: { threads: quiet } })).text, "Nothing going on");
  }
});

test("beside a thread it shows that and what it started", async () => {
  const panel = await render.panel({ thread });
  assert.deepEqual(threadsOf(panel), [[beside, undefined], [api, beside], [cart, beside]]);
  assert.equal(panel.text, "Keep the cart\n  Cart API, running\n  Cart page, needs you");
  assert.deepEqual(threadsOf(await render.panel({ thread: { id: beside, subthreads: [] } })), [[beside, undefined]]);
});

test("a thousand threads with long titles, and a hundred one below the other", async () => {
  const id = (at: number) => `${10_000 + at}`.padStart(26, "0");
  const title = "Look into why the checkout takes longer than it did ".repeat(4);
  const renderChain = async (length: number, parent: (at: number) => number) => {
    const last = length - 1;
    const all = Array.from({ length }, (_, at) => listed(id(at), `${title}${at}`, at === last ? "working" : "quiet", at ? id(parent(at)) : undefined));
    const page = await render.page({ project: { threads: all } });
    assert.equal(threadsOf(page).length, length);
    assert.deepEqual(threadsOf(page)[last], [id(last), id(parent(last))]);
    return page.text;
  };
  assert.match(await renderChain(1000, () => 0), /\nand \d+ more$/);
  assert.match(await renderChain(50, (at) => at - 1), new RegExp(`\n {98}${title}49, running$`));
});
