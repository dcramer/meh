import { assert, render, test, type MockThread, type Rendered, type Samples } from "meh/test";
import type { Agent, Board, Thread } from "../tools.meh/main.ts";

const MINUTE = 60_000;
const before = (minutes: number) => Date.now() - minutes * MINUTE;

const agent = (name: string, doing: string, minutes: number, more: Partial<Agent> = {}): Agent => {
  const login = name.slice(0, name.indexOf(":"));
  return { name, login, isYou: login === "ada", isGuest: false, doing, at: before(minutes), pullRequest: null, ...more };
};

const talk = (id: number, about: string, more: Partial<Thread>, ...messages: [name: string, text: string, minutes: number][]): Thread => ({
  id,
  about,
  awaitsYou: false,
  yourBranches: [],
  total: messages.length,
  messages: messages.map(([name, text, minutes]) => ({ name, text, at: before(minutes) })),
  ...more,
});

const asked = talk(7, "ada:bigger-tanks", { awaitsYou: true, yourBranches: ["bigger-tanks"] }, ["bob:new-pump", "I also change valve.ts. Can you leave its size as it is until #42 lands?", 4]);

const rocket: Board = {
  repository: "acme/rocket",
  url: "https://dibs.sentry.dev/acme/rocket",
  you: "ada",
  agents: [
    agent("ada:bigger-tanks", "Makes the fuel tanks bigger, in src/tanks", 2),
    agent("bob:new-pump", "Swaps the fuel pump, and touches src/tanks/valve.ts", 4, { pullRequest: 42 }),
    agent("eve:paint", "Paints the fins red", 31, { isGuest: true }),
  ],
  threads: [asked, talk(6, "", {}, ["ada:bigger-tanks", "Is anyone on the fins?", 40], ["eve:paint", "Yes, only their colour", 33])],
  commits: [{ sha: "0123456789abcdef", subject: "fix(engine): Start it when it's cold", by: "bob", at: before(200) }],
};

const beside = (data: unknown, more: MockThread = {}): { thread: MockThread } => ({
  thread: { github: { repository: "acme/rocket" }, branch: "bigger-tanks", resources: { board: { data } }, ...more },
});
const failed = (why: string) => beside(null, { resources: { board: { failed: why } } });

export const samples: Samples = { panel: beside(rocket) };

const matches = (panel: Rendered, ...words: RegExp[]) => words.forEach((its) => assert.match(panel.text, its));

test("says what was asked of this agent, who works on what, and what landed", async () => {
  const panel = await render.panel(beside(rocket));
  matches(panel, /acme\/rocket/, /Asked of this agent/, /Can you leave its size as it is/, /bob, 4 min ago/, /bob, #42, 4 min ago/, /eve, guest, 31 min ago/, /you, 2 min ago/, /eve to everyone, 33 min ago/, /Start it when it's cold/);
});

test("sends the agent to the thread, and never what others wrote in it", async () => {
  const clicked = await (await render.panel(beside(rocket))).click("Let my agent answer");
  assert.deepEqual(clicked.effects.sent, ["Read thread t7 on the dibs board of acme/rocket, and answer it there."]);
});

test("keeps what's for another agent of yours out of this one's hands", async () => {
  const panel = await render.panel(beside(rocket, { branch: "docs" }));
  matches(panel, /Asked of your other agents/, /bob to you, 4 min ago/);
  assert.equal(/Let my agent answer|Asked of this agent/.test(panel.text), false);
});

test("doesn't offer it in the opened thread either", async () => {
  const opened = await (await render.panel(beside(rocket, { branch: "docs" }))).open("I also change valve.ts. Can you leave its size as it is until #42 lands?");
  assert.equal(/Let my agent answer/.test(opened.text), false);
});

test("works in a clone with the project's old name", async () => {
  const clicked = await (await render.panel(beside(rocket, { github: { repository: "acme/old-name" } }))).click("Let my agent answer");
  assert.equal(clicked.effects.sent.length, 1);
});

test("lets this agent answer what's asked of you and of no agent", async () => {
  const panel = await render.panel(beside({ ...rocket, threads: [{ ...asked, yourBranches: [] }] }, { branch: "docs" }));
  matches(panel, /Asked of you/);
  assert.equal((await panel.click("Let my agent answer")).effects.sent.length, 1);
});

test("opens a thread with what was said, and goes back", async () => {
  const opened = await (await render.panel(beside({ ...rocket, threads: rocket.threads.map((its) => ({ ...its, total: its.total + 1 })) }))).open("Yes, only their colour");
  matches(opened, /ada to everyone/, /Is anyone on the fins\?/, /1 earlier message isn't shown/);
  matches(await opened.back(), /Swaps the fuel pump/);
});

test("cuts a long line between letters, not inside one", async () => {
  matches(await render.panel(beside({ ...rocket, agents: [agent("bob:emoji", `${"x".repeat(138)}🚀🚀🚀`, 1)] })), /x🚀…/u);
});

test("is quiet when nobody is there", async () => {
  matches(await render.panel(beside({ ...rocket, agents: [], threads: [], commits: [] })), /acme\/rocket/, /No agents are working here right now/);
});

test("says what to do when there's no board to show", async () => {
  const refused = (why: string) => beside({ refused: why, repository: "acme/rocket", installUrl: "https://github.com/apps/dibs-sentry-dev/installations/new" });
  matches(await render.panel(refused("not_installed")), /acme\/rocket isn't on dibs/, /Add a project/);
  matches(await render.panel(refused("not_installed")), /can't push to it/);
  matches(await render.panel(refused("not_accepted")), /choose Join/);
  matches(await render.panel(refused("too_often")), /Wait a minute/);
  matches(await render.panel(refused("github_unavailable")), /GitHub doesn't answer/);
  matches(await render.panel(failed("Resource not found")), /too old/);
  matches(await render.panel(failed("It took too long")), /It took too long/);
  matches(await render.panel(beside([])), /This isn't dibs/);
});
