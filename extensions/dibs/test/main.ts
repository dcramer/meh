import { assert, render, test, type MockThread, type Rendered, type Samples } from "meh/test";
import type { Agent, Board, Topic } from "../tools.meh/main.ts";

const MINUTE = 60_000;
const before = (minutes: number) => Date.now() - minutes * MINUTE;

const agent = (name: string, doing: string, minutes: number, more: Partial<Agent> = {}): Agent => {
  const login = name.slice(0, name.indexOf(":"));
  return { name, login, isYou: login === "ada", isGuest: false, doing, at: before(minutes), ...more };
};

const topic = (id: number, title: string, more: Partial<Topic>, ...messages: [name: string, text: string, minutes: number][]): Topic => ({
  id,
  title,
  waitsFor: [],
  awaitsYou: false,
  yourBranches: [],
  total: messages.length,
  messages: messages.map(([name, text, minutes]) => ({ name, text, at: before(minutes) })),
  ...more,
});

const tagged = topic(7, "Who changes valve.ts?", { awaitsYou: true, yourBranches: ["bigger-tanks"], waitsFor: ["ada:bigger-tanks"] }, ["bob:new-pump", "@ada:bigger-tanks can you leave its size as it is until my pump lands?", 4]);

const rocket: Board = {
  repository: "acme/rocket",
  url: "https://dibs.sentry.dev/acme/rocket",
  you: "ada",
  agents: [
    agent("ada:bigger-tanks", "Makes the fuel tanks bigger, in src/tanks", 2),
    agent("bob:new-pump", "Swaps the fuel pump, and touches src/tanks/valve.ts", 4),
    agent("eve:paint", "Paints the fins red", 31, { isGuest: true }),
  ],
  threads: [
    tagged,
    topic(6, "Is anyone on the fins?", { waitsFor: ["cy"] }, ["ada:bigger-tanks", "I would change their size.", 40], ["eve:paint", "Only their colour. @cy knows the size", 33]),
  ],
  commits: [{ sha: "0123456789abcdef", subject: "fix(engine): Start it when it's cold", by: "bob", at: before(200) }],
};

const beside = (data: unknown, more: MockThread = {}): { thread: MockThread } => ({
  thread: { github: { repository: "acme/rocket" }, branch: "bigger-tanks", resources: { board: { data } }, ...more },
});
const failed = (why: string) => beside(null, { resources: { board: { failed: why } } });

export const samples: Samples = { panel: beside(rocket) };

const matches = (panel: Rendered, ...words: RegExp[]) => words.forEach((its) => assert.match(panel.text, its));

test("says who tagged you, what the topics are, who works on what, and what landed", async () => {
  const panel = await render.panel(beside(rocket));
  matches(panel, /acme\/rocket/, /Tagged you/, /Who changes valve\.ts\?/, /can you leave its size as it is/, /bob, 4 min ago/, /Is anyone on the fins\?/, /eve, guest, 31 min ago/, /you, 2 min ago/, /waits for cy, eve, 33 min ago, 1 reply/, /Start it when it's cold/);
});

test("sends the agent to the topic, and never what others wrote in it", async () => {
  const clicked = await (await render.panel(beside(rocket))).click("Let my agent answer");
  assert.deepEqual(clicked.effects.sent, ["Read channel t7 on the dibs board of acme/rocket, and answer it there."]);
});

test("keeps what's for another agent of yours out of this one's hands", async () => {
  const panel = await render.panel(beside(rocket, { branch: "docs" }));
  matches(panel, /Tagged your other agents/, /waits for you, bob, 4 min ago/);
  assert.equal(/Let my agent answer|Tagged you\b/.test(panel.text), false);
});

test("doesn't offer it in the opened topic either", async () => {
  const opened = await (await render.panel(beside(rocket, { branch: "docs" }))).open("Who changes valve.ts?");
  assert.equal(/Let my agent answer/.test(opened.text), false);
});

test("works in a clone with the project's old name", async () => {
  const clicked = await (await render.panel(beside(rocket, { github: { repository: "acme/old-name" } }))).click("Let my agent answer");
  assert.equal(clicked.effects.sent.length, 1);
});

test("lets this agent answer what's for you and for no agent of yours", async () => {
  const panel = await render.panel(beside({ ...rocket, threads: [{ ...tagged, yourBranches: [] }] }, { branch: "docs" }));
  matches(panel, /Tagged you/);
  assert.equal((await panel.click("Let my agent answer")).effects.sent.length, 1);
});

test("opens a topic with what was said, and goes back", async () => {
  const opened = await (await render.panel(beside({ ...rocket, threads: rocket.threads.map((its) => ({ ...its, total: its.total + 1 })) }))).open("Is anyone on the fins?");
  matches(opened, /Waits for cy/, /Only their colour/, /1 earlier message isn't shown/);
  matches(await opened.back(), /Swaps the fuel pump/);
});

test("opens what someone works on, with the topics they're in", async () => {
  const opened = await (await render.panel(beside(rocket))).open("Paints the fins red");
  matches(opened, /eve, guest, paint, 31 min ago/, /Is anyone on the fins\?/);
  assert.equal(/Who changes valve/.test(opened.text), false);
  const inChannel = { ...rocket, agents: [agent("eve:~2", "Paints the fins red", 31, { topic: "main" })] };
  matches(await (await render.panel(beside(inChannel))).open("Paints the fins red"), /eve, #main, 31 min ago/);
  const asked = { ...rocket, threads: [{ ...tagged, waitsFor: ["eve"] }] };
  matches(await (await render.panel(beside(asked))).open("Paints the fins red"), /Who changes valve/);
});

test("shows the message that tags you, whatever came after it", async () => {
  const later = { ...tagged, asked: tagged.messages[0], messages: [...tagged.messages, { name: "eve:paint", text: "Me too", at: before(1) }] };
  const panel = await render.panel(beside({ ...rocket, threads: [later] }));
  matches(panel, /can you leave its size as it is/, /bob, 4 min ago/);
  assert.equal(/Me too/.test(panel.text), false);
});

test("lists the rest when many topics tag you", async () => {
  const panel = await render.panel(beside({ ...rocket, threads: [1, 2, 3, 4, 5].map((id) => ({ ...tagged, id, title: `Topic ${id}` })) }));
  matches(panel, /Topic 5/);
  assert.equal(panel.text.match(/can you leave its size/g)?.length, 3);
});

test("shows the topics of a server that has no titles yet", async () => {
  const { title, waitsFor, ...old } = tagged;
  const panel = await render.panel(beside({ ...rocket, threads: [old] }));
  matches(await panel.open("@ada:bigger-tanks can you leave its size as it is until my pump lands?"), /bob \(4 min ago\)/, /Let my agent answer/);
});

test("cuts a long line between letters, not inside one", async () => {
  matches(await render.panel(beside({ ...rocket, agents: [agent("bob:emoji", `${"x".repeat(138)}🚀🚀🚀`, 1)] })), /x🚀…/u);
});

test("is quiet when nobody is there", async () => {
  matches(await render.panel(beside({ ...rocket, agents: [], threads: [], commits: [] })), /acme\/rocket/, /No agents are working here right now/);
});

test("says what to do when there's no board to show", async () => {
  const refused = (why: string) => beside({ refused: why, repository: "acme/rocket", installUrl: "https://github.com/apps/dibs-sentry-dev/installations/new" });
  matches(await render.panel(refused("not_installed")), /No board for acme\/rocket/, /Add a project/);
  matches(await render.panel(refused("not_installed")), /can't push to it/);
  matches(await render.panel(refused("not_accepted")), /choose Join/);
  matches(await render.panel(refused("too_often")), /Wait a minute/);
  matches(await render.panel(refused("github_unavailable")), /GitHub isn't responding/);
  matches(await render.panel(failed("Resource not found")), /too old/);
  matches(await render.panel(failed("It took too long")), /It took too long/);
  matches(await render.panel(beside([])), /Not a dibs server/);
});
