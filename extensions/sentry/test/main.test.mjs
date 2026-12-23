import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

const MEH = new URL("../../../crates/meh-extensions/engine/src/meh.js", import.meta.url).href;
registerHooks({ resolve: (name, about, next) => (name === "meh" ? { url: MEH, format: "module", shortCircuit: true } : next(name, about)) });

const { compare, default: sentry, RESPONSES, RUNS } = await import("../tools.meh/main.ts");
const { reads } = await import("../../../scripts/look/sentrys_api.mjs");

const DAYS = 29;
const LATELY = 22;
const jitter = (day, by = 0.08) => 1 + by * Math.sin(day * 2.4 + 1);
const month = (each) => Array.from({ length: DAYS }, (_, day) => ({ count: 60, read: 40_000, wrote: 500, ...each(day) }));
const responses = (value, more = () => ({})) => month((day) => ({ value: value(day) * jitter(day), ...more(day) }));
const says = (days, rules = RESPONSES) => {
  const said = compare(days, rules);
  return typeof said === "string" ? said : { ...said, from: Math.round(said.from / 100) / 10, to: Math.round(said.to / 100) / 10 };
};

test("a model that got slower and stayed there is a line, with the day it began", () => {
  const slower = says(responses((day) => (day < 20 ? 3600 : 4900)));
  assert.equal(slower.since, 20);
  assert.ok(slower.from > 3.4 && slower.from < 3.8 && slower.to > 4.6 && slower.to < 5.2, JSON.stringify(slower));
  assert.equal(says(responses((day) => (day < 24 ? 5000 : 3000))), "same", "only 5 of the last 7 days");
  assert.equal(says(responses((day) => (day < 23 ? 5000 : 3000))).since, 23, "faster counts too");
});

test("too little data is never a line", () => {
  const slower = (day) => (day < LATELY ? 3000 : 6000);
  assert.equal(says([]), "too little");
  assert.equal(says(responses(slower, () => ({ count: 19 }))), "too little");
  assert.equal(says(responses(slower, (day) => ({ count: day < 18 ? 0 : 60 }))), "too little", "4 days before");
  assert.equal(says(responses(slower, (day) => ({ count: day > 25 ? 3 : 60 }))), "too little", "4 days lately");
  const runs = (count) => month((day) => ({ value: slower(day) * jitter(day), count }));
  assert.equal(says(runs(4), RUNS), "too little");
  assert.equal(says(runs(5), RUNS).since, LATELY, "a command needs fewer");
});

test("odd days change nothing, neither their number nor when it began", () => {
  for (const odd of [5, 22, 25, 28]) assert.equal(says(responses((day) => (day === odd ? 20_000 : 3000))), "same", `day ${odd}`);
  assert.equal(says(responses((day) => ([22, 24, 26].includes(day) ? 9000 : 3000))), "same");
  const step = (day) => (day < LATELY ? 3000 : 4500);
  assert.equal(says(responses((day) => (day === 9 ? 12_000 : step(day)))).since, LATELY);
  assert.equal(says(responses((day) => (day === 25 ? 3000 : step(day)))).since, LATELY);
});

test("a slow drift has no day it began", () => {
  const drift = says(responses((day) => 3000 + day * 100));
  assert.equal(drift.since, undefined);
  assert.ok(drift.to > drift.from * 1.2);
  assert.equal(says(responses((day) => 3000 + day * 15)), "same");
});

test("a switch of effort is two short histories, not a slower model", () => {
  const isHigh = (day) => day >= LATELY;
  const at = (high) => responses(() => (high ? 7000 : 3000), (day) => ({ count: isHigh(day) === high ? 60 : 0 }));
  assert.deepEqual([at(true), at(false)].map((days) => says(days)), ["too little", "too little"]);
});

test("longer answers and more to read explain a slower model, so it's no line", () => {
  const slower = (day) => (day < LATELY ? 3000 : 4500);
  const from = (one, other) => (day) => (day < LATELY ? one : other);
  assert.equal(says(responses(slower, (day) => ({ wrote: from(500, 800)(day) }))), "same");
  assert.equal(says(responses(slower, (day) => ({ read: from(40_000, 90_000)(day) }))), "same");
  assert.equal(says(responses(slower, (day) => ({ wrote: from(800, 500)(day) }))), "same", "shorter ones are other work");
  assert.equal(says(responses(slower, () => ({ wrote: null }))), "same", "nobody knows how much");
  assert.equal(says(responses(slower, (day) => ({ wrote: from(500, 520)(day) }))).since, LATELY);
});

test("a new model has nothing to compare with", () => {
  assert.equal(says(responses(() => 6000, (day) => ({ count: day < 19 ? 0 : 90 }))), "too little");
});

test("a week off changes nothing", () => {
  const off = (first) => (day) => ({ count: day >= first && day < first + 7 ? 0 : 60, value: day >= first && day < first + 7 ? null : 3000 * jitter(day) });
  assert.equal(says(month(off(10))), "same");
  assert.equal(says(month(off(15))), "same", "just before");
  assert.equal(says(month(off(22))), "too little", "all of the last days");
  const back = says(responses((day) => (day < 20 ? 3000 : 4500), (day) => ({ count: day >= 13 && day < 20 ? 0 : 60 })));
  assert.equal(back.since, 20, "it began on the first day back");
});

test("a command has to move by something you'd notice", () => {
  const from = (one, other) => says(month((day) => ({ value: (day < LATELY ? one : other) * jitter(day) })), RUNS);
  assert.equal(from(40, 80), "same");
  assert.equal(from(40_000, 60_000).since, LATELY);
});

test("what only goes up and down is next to never a line, however wildly", () => {
  let seed = 7;
  const random = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
  const noise = (wide) => month(() => ({ value: 3000 * Math.exp(wide * (random() + random() + random() - 1.5)) }));
  const lines = (wide) => Array.from({ length: 2000 }, () => says(noise(wide))).filter((it) => typeof it !== "string").length;
  assert.equal(lines(0.2), 0);
  for (const wide of [0.5, 1]) assert.ok(lines(wide) < 4, `${lines(wide)} of 2000`);
});

const SCOPES = ["org:read"];
const US = "https://us.sentry.io";
const PROJECTS = new Map(reads(new URL(`${US}/api/0/organizations/acme/projects/`), SCOPES).body.map(({ slug, id }) => [slug, id]));

async function draws(slug, { at, account = { signed_in: true, user_id: "1" }, isPartial = () => false } = {}) {
  const asked = [];
  const get = async (url) => {
    asked.push(new URL(url).searchParams);
    const { status, body } = reads(new URL(url), SCOPES);
    if (status !== 200) throw Object.assign(new Error(`us.sentry.io answered ${status}`), { status, json: body });
    const answer = structuredClone(body);
    if (isPartial(asked.at(-1).get("query"))) for (const { meta } of answer.timeSeries ?? []) meta.dataScanned = "partial";
    return answer;
  };
  const sends_to = slug && { label: `acme/${slug}`, value: { region: US, organization: "acme", project: PROJECTS.get(slug) ?? "0", slug } };
  const view = await sentry.page.render({ account, sends_to, get }, at).catch((error) => error);
  return { view, asked, all: view.children ?? [view] };
}

const texts = ({ all }) => all.flatMap(({ text, title }) => text ?? title ?? []);
const under = ({ all }, title) => {
  const next = all[all.findIndex(({ text }) => text === title) + 1];
  return all.some(({ text }) => text === title) ? next?.rows : undefined;
};
const rowsOf = (page) => under(page, "What changed");
const picks = ({ all }, label) => all.find((it) => it.label === label);

test("the page says what got slower, where time goes and which models worked, in few requests", async () => {
  const page = await draws("calculator");
  const titles = rowsOf(page).map(({ title }) => title);
  assert.deepEqual(titles.toSorted(), ["cargo clippy takes longer", "claude-opus-5-5 got slower"], "failed and stopped runs don't count");
  for (const { detail, trend, open } of rowsOf(page)) {
    assert.match(detail, /^\S+( s)? to \S+( s)? .*, since about \w+ \d+$/);
    assert.equal(trend.length, DAYS);
    assert.ok(open);
  }
  assert.deepEqual(texts(page).filter((text) => !text.includes(".")), ["What changed", "Projects", "Where the time goes", "Commands that fail most", "Threads that cost most", "Models on your work", "Blocked by safeguards", "Threads blocked most"]);
  const { shares } = page.all.find(({ view }) => view === "shares");
  assert.ok(shares.length <= 8 && shares.at(-1).label === "Everything else");
  const { rows } = page.all.find(({ view }) => view === "table");
  assert.deepEqual(rows.map(([model]) => model), ["claude-opus-5-5", "gpt-6.3-astra", "claude-haiku-5-5"], "nobody else's work");
  const cost = (model) => rows.find(([its]) => its === model).at(-1);
  assert.equal(cost("gpt-6.3-astra"), "–", "nobody said what it cost");
  const opus = Number(cost("claude-opus-5-5").replace(/[$,]/g, ""));
  assert.ok(opus > 100 && opus < 200, `$${opus}: what a turn cost is on the turn too, and counts once`);
  assert.ok(page.asked.length <= 15, `${page.asked.length} requests, of 20 at most`);
  assert.ok(page.asked.every((params) => params.get("query").startsWith('(user.id:"1" OR tags[user.id,string]:"1")')));
});

test("a change opens the threads where it shows most, from the day it began", async () => {
  const changes = rowsOf(await draws("calculator"));
  for (const { title, open } of changes) {
    const opened = await draws("calculator", { at: open });
    const [its, threads] = opened.all.filter(({ view }) => view === "rows").map(({ rows }) => rows);
    assert.deepEqual([its[0].title, its[0].open, opened.view.up], [title, undefined, { range: "month" }]);
    assert.ok(threads.length > 1 && threads.every(({ thread, open, title }) => thread && !open && title !== "A thread"));
    const most = threads.map(({ detail }) => parseFloat(detail) * (detail.includes(" min") ? 60 : 1));
    assert.ok(most[0] >= most.at(-1), most.join());
    assert.ok(Date.parse(`${opened.asked[0].get("start")}Z`) > Date.now() - 16 * 86_400_000);
  }
});

test("three months are a sample, and never say what changed", async () => {
  const page = await draws("calculator", { at: { range: "sample" } });
  const range = picks(page, "Time");
  assert.deepEqual(range.chosen, { range: "sample" });
  assert.match(range.detail, /sample/);
  assert.ok(!texts(page).includes("What changed") && !page.asked.some((params) => params.has("yAxis")));
  assert.equal(picks(await draws("ios-app"), "Time"), undefined, "nothing older, so no choice");
});

test("a project is picked on top or in the list, and is all the page is about", async () => {
  const page = await draws("calculator");
  const project = picks(page, "Project");
  assert.deepEqual(project.choices.map(({ label }) => label), ["All projects", "calc", "website"]);
  assert.deepEqual(page.all.slice(0, 2).map(({ view }) => view), ["pick", "pick"], "so meh puts them beside the title");
  const listed = under(page, "Projects");
  assert.deepEqual(listed.map(({ title }) => title).toSorted(), ["calc", "website"]);
  const values = project.choices.map(({ value }) => value);
  for (const { detail, says, open } of listed) {
    assert.ok(/^[\d,]+ turns, \d+ \w+$/.test(detail) && says.startsWith("$"), `${detail} ${says}`);
    assert.ok(values.some((value) => JSON.stringify(value) === JSON.stringify(open)), "the same as picking it");
  }

  const its = await draws("calculator", { at: listed.find(({ title }) => title === "website").open });
  assert.deepEqual(picks(its, "Project").chosen, { range: "month", project: "website" });
  assert.deepEqual(picks(its, "Project").choices.length, 3, "the others can still be picked");
  assert.deepEqual(picks(its, "Time").choices.map(({ value }) => value.project), ["website", "website"]);
  assert.equal(under(its, "Projects"), undefined);
  const about = its.asked.filter((params) => !params.getAll("field").includes("meh.project") && params.get("query").includes("has:gen_ai.response.model"));
  assert.ok(about.filter((params) => !params.get("query").includes('meh.project:"website"')).length <= 1, "only whether there's a sample is asked of all");
  const labels = its.all.find(({ view }) => view === "shares").shares.map(({ label }) => label);
  assert.ok(labels.includes("npm test") && !labels.includes("cargo clippy"), labels.join());
  const change = rowsOf(await draws("calculator", { at: { range: "month", project: "calc" } })).find(({ title }) => title.startsWith("cargo clippy"));
  assert.ok(!change.detail.includes(" in calc"));
  const opened = await draws("calculator", { at: change.open });
  assert.deepEqual(opened.view.up, { range: "month", project: "calc" });
  assert.ok(!under(opened, "Slowest in").some(({ title }) => title === "A thread"), "also one that worked in two projects");
});

test("it says which commands fail most, and a stopped one didn't fail", async () => {
  const failing = under(await draws("calculator"), "Commands that fail most");
  assert.deepEqual(failing.map(({ title, detail }) => [title, detail]), [["npm test", "website"], ["cargo test", "calc"]]);
  const [bad, runs] = failing[1].says.match(/[\d,]+/g).map((it) => Number(it.replace(",", "")));
  assert.ok(bad / runs > 0.08 && bad / runs < 0.2, failing[1].says);
  assert.equal(under(await draws("calculator", { at: { range: "month", project: "calc" } }), "Commands that fail most")[0].detail, undefined);
});

test("it says how often a safeguard blocked a turn, why, and what came of it", async () => {
  const page = await draws("calculator");
  const [, blocked, all, share] = texts(page).join(" ").match(/([\d,]+) of ([\d,]+) turns, ([\d.]+)%/).map((it) => Number(it.replace(",", "")));
  assert.ok(Math.abs((100 * blocked) / all - share) < 0.1, `${blocked} of ${all}`);
  const kinds = page.all.find((_, at) => page.all[at - 2]?.text === "Blocked by safeguards").rows;
  assert.deepEqual(kinds.map(({ title }) => title), ["Cybersecurity", "Biology"]);
  assert.match(kinds[0].detail, /^claude-opus-5-5, gpt-6.3-astra: \d+ stopped, \d+ went on with another model$/);
  assert.match(kinds[1].detail, /^claude-haiku-5-5: \d+ went on without a helper$/);
  assert.equal(kinds.map(({ says }) => parseInt(says)).reduce((one, other) => one + other), blocked);
  const threads = under(page, "Threads blocked most");
  assert.ok(threads.length > 1 && threads.every(({ thread, title }) => thread && title !== "A thread"));
  assert.equal(under(await draws("emails"), "Blocked by safeguards"), undefined, "nothing was, so it says nothing");
});

test("the threads that cost most come first, and each opens", async () => {
  const costly = under(await draws("calculator"), "Threads that cost most");
  const cost = costly.map(({ says }) => Number(says.replace(/[$,]/g, "")));
  assert.ok(cost.length === 4 && cost.every((it, at) => it > 0 && it <= (cost[at - 1] ?? Infinity)), cost.join());
  assert.ok(costly.every(({ thread, open, title }) => thread && !open && title !== "A thread"));
});

test("a model that takes longer to start is a line of its own", async () => {
  const its = rowsOf(await draws("ios-app")).find(({ title }) => title === "claude-haiku-5-5 takes longer to start");
  assert.match(its.detail, /^\d+ ms to \S+ m?s until it starts to answer, since about /);
});

test("what was only read in part isn't compared, and the rest is", async () => {
  const says = async (slug, isPartial) => {
    const page = await draws(slug, { isPartial });
    return { lines: rowsOf(page)?.map(({ title }) => title), isAll: !texts(page).includes("Couldn't compare everything.") };
  };
  const ofModels = (query) => query.includes("gen_ai.operation.name:chat");
  assert.deepEqual(await says("calculator", ofModels), { lines: ["cargo clippy takes longer"], isAll: false });
  assert.deepEqual(await says("calculator", () => true), { lines: undefined, isAll: false });
  assert.deepEqual(await says("warehouse", ofModels), { lines: undefined, isAll: false });
});

test("each state says what it is", async () => {
  const says = async (...of) => texts(await draws(...of));
  assert.ok((await says("warehouse")).includes("No clear change in the last 7 days."));
  assert.ok((await says("emails")).includes("Too little to compare yet."));
  assert.ok((await says("search")).includes("Couldn't compare everything."));
  assert.deepEqual(await says("landing-page"), ["It counts threads sent since you signed in."], "a test and a colleague's work don't count");
  assert.equal((await draws("gateway")).view.message, "Sentry had too many questions at once. Wait a minute");
  assert.equal((await draws("payments")).view.message, "us.sentry.io answered 503");
  assert.equal((await draws("not-there")).view.message, "Your sign-in can't see acme/not-there");
});

test("it asks nothing until it knows whose work to show", async () => {
  const states = [
    ["Not signed in", "calculator", { account: { signed_in: false } }],
    ["Your threads don't go to Sentry", undefined, {}],
    ["Sign in again", "calculator", { account: { signed_in: true } }],
  ];
  for (const [title, slug, more] of states) {
    const { view, asked } = await draws(slug, more);
    assert.deepEqual([view.view, view.title, asked.length], ["nothing", title, 0]);
  }
});
