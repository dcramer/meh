import type { Listed } from "meh";
import { assert, test, tries, type Samples, type Tried } from "meh/test";

const id = (at: number) => `0000000001000000000000000${at}`;
const [checkout, cart, loadTest, footer, orphan, archived, beside] = [1, 2, 3, 4, 5, 6, 7].map(id) as [string, string, string, string, string, string, string];
const listed = (id: string, title: string, state: Listed["state"], parent?: string): Listed => ({ id, title, state, ...(parent && { parent }) });

const threads = [
  listed(checkout, "Build the checkout", "quiet"),
  listed(cart, "Keep the cart", "quiet", checkout),
  listed(loadTest, "Load test the cart", "working", cart),
  listed(footer, "Fix the footer", "quiet"),
  listed(orphan, "Update the packages", "needs_you", archived),
];
const thread = { id: beside, subthreads: [listed(cart, "Keep the cart", "quiet", beside)] };

export const samples: Samples = { panel: { thread }, page: { project: { threads } } };

const boxes = ({ data }: Tried) => data.boxes.map(({ thread, below }: any) => [thread, below]);

test("a project shows whole families where something goes on", async () => {
  const page = await tries.page({ project: { threads } });
  assert.deepEqual(boxes(page), [[checkout, undefined], [cart, checkout], [loadTest, cart], [orphan, archived]]);
  for (const quiet of [[threads[3]!], []]) {
    assert.equal((await tries.page({ project: { threads: quiet } })).text, "Nothing going on");
  }
});

test("beside a thread it shows that and what it started", async () => {
  assert.deepEqual(boxes(await tries.panel({ thread })), [[beside, undefined], [cart, beside]]);
  assert.deepEqual(boxes(await tries.panel({ thread: { id: beside, subthreads: [] } })), [[beside, undefined]]);
});

test("a thousand threads with long titles, and a hundred one below the other", async () => {
  const its = (at: number) => `${10_000 + at}`.padStart(26, "0");
  const title = "Look into why the checkout takes longer than it did ".repeat(4);
  const draws = async (length: number, below: (at: number) => number) => {
    const last = length - 1;
    const all = Array.from({ length }, (_, at) => listed(its(at), `${title}${at}`, at === last ? "working" : "quiet", at ? its(below(at)) : undefined));
    const page = await tries.page({ project: { threads: all } });
    assert.equal(boxes(page).length, length);
    assert.deepEqual(boxes(page)[last], [its(last), its(below(last))]);
  };
  await draws(1000, () => 0);
  await draws(100, (at) => at - 1);
});
