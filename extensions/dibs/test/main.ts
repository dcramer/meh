import { assert, render, test, type MockAccount, type MockResponse, type Rendered, type Samples } from "meh/test";
import type { Agent, Board, Boards, Thread } from "../tools.meh/main.ts";

const SITE = "https://dibs.meh.tools";
const MINUTE = 60_000;
const before = (minutes: number) => Date.now() - minutes * MINUTE;

const agent = (id: number, name: string, doing: string, minutes: number, more: Partial<Agent> = {}): Agent => {
  const login = name.slice(0, name.indexOf(":"));
  return { id, person: login === "ada" ? 1 : id + 100, login, name, isGuest: false, doing, at: before(minutes), pullRequest: null, ...more };
};

const thread = (id: number, about: string, awaitsYou: boolean, ...messages: [name: string, text: string, minutes: number][]): Thread => ({
  id,
  about,
  agents: [],
  total: messages.length,
  awaitsYou,
  messages: messages.map(([name, text, minutes], at) => ({ id: id * 10 + at, name, text, at: before(minutes) })),
});

const rocket: Board = {
  repository: "acme/rocket",
  you: { id: 1, login: "ada", canInvite: true },
  agents: [
    agent(1, "ada:bigger-tanks", "Makes the fuel tanks bigger, in src/tanks", 2),
    agent(2, "bob:new-pump", "Swaps the fuel pump, and touches src/tanks/valve.ts", 4, { pullRequest: 42 }),
    agent(3, "eve:paint", "Paints the fins red", 31, { isGuest: true }),
  ],
  threads: [
    thread(7, "ada:bigger-tanks", true, ["bob:new-pump", "I also change valve.ts. Can you leave its size as it is until #42 lands?", 4]),
    thread(6, "", false, ["ada:bigger-tanks", "Is anyone on the fins?", 40], ["eve:paint", "Yes, only their colour", 33]),
  ],
  commits: [{ sha: "0123456789abcdef", subject: "fix(engine): Start it when it's cold", by: "bob", hasAccount: true, at: before(200) }],
};

const boards: Boards = {
  login: "ada",
  installUrl: "https://github.com/apps/meh-dibs/installations/new",
  projects: [
    { name: "acme/site", agents: 0, people: [], waiting: 0, waitingAt: null },
    { name: "acme/rocket", agents: 3, people: ["ada", "bob", "eve"], waiting: 1, waitingAt: 1_700_000_000_000 },
  ],
  hidden: 0,
};

const quiet: Board = { ...rocket, repository: "acme/site", agents: [], threads: [], commits: [], you: { ...rocket.you, canInvite: false } };

const account = (more: Record<string, MockResponse> = {}): MockAccount => ({
  signed_in: true,
  responses: {
    [`${SITE}/mcp/boards`]: { json: boards },
    [`${SITE}/mcp/boards/acme/rocket`]: { json: rocket },
    [`${SITE}/mcp/boards/acme/site`]: { json: quiet },
    ...more,
  },
});

export const samples: Samples = { page: { account: account() } };

const buttons = (view: any): any[] =>
  !view || typeof view !== "object" ? [] : [...(typeof view.label === "string" ? [view] : []), ...Object.values(view).flatMap((its) => (Array.isArray(its) ? its.flatMap(buttons) : buttons(its)))];
const prompts = (page: Rendered) => buttons(page.data).flatMap(({ prompt }) => (prompt ? [prompt.text] : []));

test("opens the project where something waits, and says who works on what", async () => {
  const page = await render.page({ account: account() });
  assert.deepEqual(page.requests, [`${SITE}/mcp/boards`, `${SITE}/mcp/boards/acme/rocket`]);
  for (const words of [/Swaps the fuel pump/, /bob · #42 · 4 min ago/, /eve · guest · 31 min ago/, /you · 2 min ago/, /Can you leave its size as it is/, /Start it when it's cold/]) assert.match(page.text, words);
});

test("hands an agent the thread to answer, and never what others wrote in it", async () => {
  const page = await render.page({ account: account() });
  assert.deepEqual(prompts(page), ["Read thread t7 on the dibs board of acme/rocket, and answer bob:new-pump there."]);
  assert.deepEqual(buttons(page.data).flatMap(({ prompt }) => (prompt ? [prompt.source] : [])), ["acme/rocket"]);
});

test("opens a thread with all that was said, and goes back", async () => {
  const opened = await (await render.page({ account: account() })).open("Yes, only their colour");
  assert.match(opened.text, /acme\/rocket/);
  assert.match(opened.text, /Is anyone on the fins\?/);
  assert.match(opened.text, /ada:bigger-tanks · yours/);
  assert.match((await opened.back()).text, /Swaps the fuel pump/);
});

test("cuts a long line between letters, not inside one", async () => {
  const long = agent(4, "bob:emoji", `${"x".repeat(138)}🚀🚀🚀`, 1);
  const page = await render.page({ account: account({ [`${SITE}/mcp/boards/acme/rocket`]: { json: { ...rocket, agents: [long] } } }) });
  assert.match(page.text, /x🚀…/u);
});

test("shows another project, also when nothing happens there", async () => {
  const page = await (await render.page({ account: account() })).pick("Project", "acme/site");
  assert.match(page.text, /No agents are working here right now/);
  assert.match(page.text, /1 waits for you/);
});

test("says what to do without a project, and when one is gone", async () => {
  const none = await render.page({ account: account({ [`${SITE}/mcp/boards`]: { json: { ...boards, projects: [] } } }) });
  assert.match(none.text, /No projects yet/);
  const gone = await render.page({ account: account({ [`${SITE}/mcp/boards/acme/rocket`]: { status: 404, json: { error: "not_found" } } }) });
  assert.match(gone.text, /acme\/rocket isn't there/);
  assert.match((await gone.pick("Project", "acme/site")).text, /No agents are working here/);
  const other = await render.page({ account: account({ [`${SITE}/mcp/boards`]: { json: [] } }) });
  assert.match(other.text, /This isn't dibs/);
});

test("marks its page once something waits, and only then", async () => {
  assert.deepEqual(await render.glance({ account: account() }), { latest: "1700000000000", tone: "warn" });
  const projects = boards.projects.map((project) => ({ ...project, waiting: 0, waitingAt: null }));
  assert.deepEqual(await render.glance({ account: account({ [`${SITE}/mcp/boards`]: { json: { ...boards, projects } } }) }), undefined);
});
