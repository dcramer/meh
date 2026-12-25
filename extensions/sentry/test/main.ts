import type { Json } from "meh";
import { assert, render, test, type MockResponse, type Samples, type Rendered } from "meh/test";
import { compare, RESPONSES, RUNS, type Day, type Rules } from "../tools.meh/main.ts";

export type Span = { at: number; n?: number; [attribute: string]: string | number | undefined };
export type Params = { get(name: string): string | null; getAll(name: string): string[]; keys(): Iterable<string> };
type Attribute = { name: string; kind: string };
type Fits = (span: Span) => boolean;
type Word = "(" | ")" | "OR" | { is: (value: string | number | undefined) => boolean; of: Attribute; not: boolean };
type Group = { of: (string | number | null)[]; spans: Span[] };

const DAY = 86_400_000;
const BUILT_IN: Record<string, string> = { "span.duration": "number", "gen_ai.usage.input_tokens": "number", "gen_ai.usage.output_tokens": "number" };
const TAKES: Record<string, string[]> = {
  events: ["dataset", "project", "query", "start", "end", "field", "sort", "per_page"],
  "events-timeseries": ["dataset", "project", "query", "start", "end", "yAxis", "groupBy", "topEvents", "excludeOther", "interval", "sort"],
};

class Refuses extends Error {}
const refuse = (why: string): never => {
  throw new Refuses(why);
};

const attribute = (name: string): Attribute => {
  const [, tag, kind] = name.match(/^tags\[([^,\]]+),(number|string)\]$/) ?? [];
  if (tag) return { name: tag, kind: kind! };
  return /^[\w.]+$/.test(name) ? { name, kind: BUILT_IN[name] ?? "string" } : refuse(`${name} isn't an attribute`);
};

const read = ({ name, kind }: Attribute) => (span: Span) => (typeof span[name] === kind ? span[name] : undefined);

const bare = (value: string) => value.replace(/^"([\s\S]*)"$/, "$1").replace(/\\(.)/g, "$1");

const matches = (value: string) => {
  const all = value.startsWith("[") ? value.slice(1, -1).split(",").map((one) => bare(one.trim())) : [bare(value)];
  return (one: string | number | undefined) => one !== undefined && (all.length === 1 ? String(one) === all[0] : all.includes(String(one)));
};

const lexed = (query: string) => {
  const words: Word[] = [];
  const each = /\s*(?:(\(|\)|OR(?=\s))|(!?)has:((?:tags\[[^\]]+\]|[\w.])+)|(!?)((?:tags\[[^\]]+\]|[\w.])+):(\[[^\]]*\]|"(?:\\.|[^"\\])*"|[^\s()]+))/y;
  while (query.slice(each.lastIndex).trim()) {
    const from = each.lastIndex;
    const [, mark, hasnt, had, isnt, key, value] = each.exec(query) ?? refuse(`Invalid query near ${query.slice(from)}`);
    if (mark) words.push(mark as "(");
    else if (had) words.push({ is: (one) => one !== undefined, of: attribute(had), not: Boolean(hasnt) });
    else words.push({ is: matches(value!), of: attribute(key!), not: Boolean(isnt) });
  }
  return words;
};

const filter = (query: string): Fits => {
  const words = lexed(query);
  const every = (): Fits => {
    const parts: Fits[] = [];
    for (let word = words[0]; word && word !== ")" && word !== "OR"; word = words[0]) {
      words.shift();
      if (word === "(") {
        parts.push(some());
        if (words.shift() !== ")") refuse("Invalid query: a parenthesis is open");
      } else {
        const { is, of, not } = word;
        const value = read(of);
        parts.push((span) => not !== is(value(span)));
      }
    }
    return parts.length ? parts.reduce((one, other) => (span) => one(span) && other(span)) : () => true;
  };
  const some = (): Fits => {
    const parts = [every()];
    while (words[0] === "OR") {
      words.shift();
      parts.push(every());
    }
    return parts.reduce((one, other) => (span) => one(span) || other(span));
  };
  const all = some();
  return words.length ? refuse("Invalid query: a parenthesis too many") : all;
};

const sum = (all: number[]) => all.reduce((one, other) => one + other, 0);
const times = ({ n = 1 }: Span) => n;

const middle = (all: [value: number, n: number][]) => {
  const sorted = [...all].sort(([a], [b]) => a - b);
  let left = Math.floor((sum(sorted.map(([, n]) => n)) - 1) / 2);
  return sorted.find(([, n]) => (left -= n) < 0)![0];
};

const unique = (all: [value: string | number, n: number][]) => {
  const each = new Map<string | number, number>();
  for (const [value, n] of all) each.set(value, Math.max(n, each.get(value) ?? 0));
  return sum([...each.values()]);
};

const measured = (field: string): ((spans: Span[]) => number | null) => {
  if (field === "count()") return (spans) => sum(spans.map(times));
  const [, how, what] = field.match(/^(p50|sum|count_unique)\((.+)\)$/) ?? refuse(`${field} isn't a function`);
  const its = attribute(what!);
  if (how !== "count_unique" && its.kind !== "number") refuse(`${what} is invalid for parameter 1 in ${how}. It's a string type field`);
  const value = read(its);
  return (spans) => {
    const all = spans.flatMap((span): [any, number][] => (value(span) === undefined ? [] : [[value(span), times(span)]]));
    if (!all.length) return how === "p50" ? null : 0;
    return how === "p50" ? middle(all) : how === "sum" ? sum(all.map(([value, n]) => value * n)) : unique(all);
  };
};

const isAFunction = (field: string) => field.endsWith(")");

const grouped = (spans: Span[], names: string[]) => {
  const reads = names.map((name) => read(attribute(name)));
  const groups = new Map<string, Group>();
  for (const span of spans) {
    const of = reads.map((its) => its(span) ?? null);
    const key = JSON.stringify(of);
    if (!groups.has(key)) groups.set(key, { of, spans: [] });
    groups.get(key)!.spans.push(span);
  }
  return [...groups.values()];
};

const sorted = (groups: Group[], sort: string, names: string[]) => {
  const [, down, by] = sort.match(/^(-?)(.+)$/)!;
  const at = names.indexOf(by!);
  const value = at < 0 ? measured(by!) : undefined;
  const ranked = groups.map((group) => [value ? value(group.spans) : group.of[at], group] as [number, Group]);
  return ranked.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0) * (down ? -1 : 1)).map(([, group]) => group);
};

const rows = (spans: Span[], params: Params) => {
  const fields = params.getAll("field");
  const [per, sort] = [Number(params.get("per_page") ?? 50), params.get("sort")];
  if (!fields.length || fields.length > 20) refuse("A table has 1 to 20 fields");
  if (!(per > 0 && per <= 100)) refuse("Invalid per_page value. Must be between 1 and 100.");
  if (sort && !fields.includes(sort.replace(/^-/, ""))) refuse("orderby must also be in the selected columns or groupby");
  const names = fields.filter((field) => !isAFunction(field));
  const groups = grouped(spans, names);
  if (!names.length && !groups.length) groups.push({ of: [], spans: [] });
  const value = ({ of, spans }: Group, field: string) => (isAFunction(field) ? measured(field)(spans) : of[names.indexOf(field)]);
  const data = (sort ? sorted(groups, sort, names) : groups).slice(0, per).map((group) => Object.fromEntries(fields.map((field) => [field, value(group, field)])));
  return { data, meta: { fields: Object.fromEntries(fields.map((field) => [field, isAFunction(field) ? "number" : "string"])), dataset: "spans", dataScanned: "full" } };
};

const lines = (spans: Span[], params: Params, from: number, to: number, dataScanned: string) => {
  const [axes, names, sort, top] = [params.getAll("yAxis"), params.getAll("groupBy"), params.get("sort") ?? "", Number(params.get("topEvents"))];
  if (params.get("interval") !== "1d") refuse("This only knows days");
  if (!names.length || !sort || !(top > 0 && top <= 10)) refuse("topEvents needs groupBy, sort, and 1 to 10 of them");
  const days: number[] = [];
  for (let day = Math.floor(from / DAY) * DAY; day < to; day += DAY) days.push(day);
  const timeSeries = sorted(grouped(spans, names), sort, names).slice(0, top).flatMap(({ of, spans }, order) => {
    const byDay = new Map<number, Span[]>();
    for (const span of spans) {
      const day = Math.floor(span.at / DAY) * DAY;
      if (!byDay.has(day)) byDay.set(day, []);
      byDay.get(day)!.push(span);
    }
    const groupBy = names.map((key, at) => ({ key, value: of[at] }));
    return axes.map((yAxis) => {
      const value = measured(yAxis);
      const values = days.map((timestamp) => ({ timestamp, value: value(byDay.get(timestamp) ?? []) ?? 0 }));
      return { yAxis, groupBy, meta: { interval: DAY, isOther: false, order, dataScanned }, values };
    });
  });
  return { timeSeries, meta: { dataset: "spans", start: from, end: to } };
};

export const explores = (what: string, spans: Span[], params: Params, isPartly = false) => {
  try {
    const odd = [...params.keys()].find((name) => !TAKES[what]!.includes(name));
    if (odd) refuse(`This doesn't know ${odd}`);
    if (params.get("dataset") !== "spans") refuse("This only knows spans");
    const [from, to] = ["start", "end"].map((name) => Date.parse(`${params.get(name)}Z`)) as [number, number];
    if (!(from < to)) refuse("start must be before end");
    const fits = filter(params.get("query") ?? "");
    const its = spans.filter((span) => span.at >= from && span.at < to && fits(span));
    return { status: 200, body: what === "events" ? rows(its, params) : lines(its, params, from, to, isPartly ? "partial" : "full") };
  } catch (error) {
    if (error instanceof Refuses) return { status: 400, body: { detail: error.message } };
    throw error;
  }
};

const US = "https://us.sentry.io";
const TITLES = ["Round the total to cents", "Speed up the search", "Fix the flaky login test", "Move the emails to a queue", "Read prices from the warehouse", "Clean up the build"];
const now = Date.now();
const wave = (day: number, by = 0.08) => 1 + by * Math.sin(day * 2.4 + 1);

type Model = { model: string; effort?: string; turns: number; takes: (ago: number) => number; starts?: (ago: number) => number; cost?: number; blocked?: [every: number, category: string, outcome: string] };
type Command = { command: string; project: string; takes: (ago: number) => number; failed?: number; stopped?: (ago: number) => number };
type History = { days?: number; user?: string; models?: Model[]; commands?: Command[] };

const HAIKU: Model = { model: "claude-haiku-5-5", turns: 6, takes: () => 1900, starts: () => 0.6, cost: 0.02, blocked: [9, "bio", "went_on"] };
const MODELS: Model[] = [
  { model: "claude-opus-5-5", effort: "high", turns: 14, takes: (ago) => (ago > 12 ? 3700 : 5200), cost: 0.4, blocked: [4, "cyber", "switched"] },
  { model: "gpt-6.3-astra", effort: "medium", turns: 7, takes: () => 6800, blocked: [7, "cyber", "stopped"] },
  HAIKU,
];
const COMMANDS: Command[] = [
  { command: "cargo clippy", project: "calc", takes: (ago) => (ago > 9 ? 62_000 : 108_000) },
  { command: "cargo test", project: "calc", takes: () => 95_000, failed: 3, stopped: (ago) => (ago > 9 ? 0 : 12) },
  { command: "npm test", project: "website", takes: () => 21_000, failed: 6 },
  { command: "git status", project: "calc", takes: () => 40 },
];
const FILES: [tool: string, takes: number, times: number][] = [["Read", 90, 150], ["Edit", 160, 75], ["Grep", 700, 75], ["WebFetch", 4200, 10], ["mcp__linear__get_issue", 900, 12]];

const lately = Array.from({ length: 31 }, (_, ago) => ago);
const before = [45, 60, 75];

const SOMETIMES = 3;
const WEEK = 7;

const history = ({ days = 90, user = "1", models = MODELS, commands = COMMANDS }: History = {}): Span[] =>
  [...lately, ...before].filter((ago) => ago <= days).flatMap((ago) => {
    const at = ago ? Math.floor(now / DAY) * DAY - ago * DAY + DAY / 2 : now - 1;
    const span = (more: Record<string, string | number | undefined>): Span => ({ at, "user.id": user, ...more });
    const about = (value: number, by = 0) => value * wave(ago + by);
    const worked = models.flatMap(({ model, effort, turns, takes, starts = () => 1.5, cost, blocked }, order) => {
      const place = (ago + order) % TITLES.length;
      const shared = { "gen_ai.conversation.id": `01B2C3D400700000000000000${place}`, "meh.project": place % 3 ? "calc" : "website" };
      const turn = (n: number, trace: string, more: object) => span({ ...shared, n, trace: `${user}-${ago}-${order}-${trace}`, "gen_ai.operation.name": "invoke_agent", "meh.thread.title": TITLES[place], "meh.cost_usd": cost, "span.duration": 300_000, ...more });
      const chat = { ...shared, trace: `${user}-${ago}-${order}-fine`, "gen_ai.operation.name": "chat", "gen_ai.response.model": model, "gen_ai.request.reasoning.level": effort };
      const [every, category, outcome] = blocked ?? [0];
      const isBlocked = every > 0 && ago % every === 0;
      const many = turns * (ago < TITLES.length ? 1 : SOMETIMES);
      return [
        ...(many === turns || ago % SOMETIMES === 0 ? [turn(many, "fine", {}), span({ ...chat, n: many, "meh.usage.of": "rest", "meh.cost_usd": cost, "span.duration": 300_000 })] : []),
        ...(isBlocked ? [turn(1, "blocked", { "meh.blocked.category": category, "meh.blocked.outcome": outcome, "meh.blocked.model": model, "meh.cost_usd": undefined })] : []),
        span({ ...chat, n: 5 * turns, "meh.usage.of": "response", "meh.cost_usd": cost && 0, "span.duration": about(takes(ago)), "gen_ai.response.time_to_first_chunk": about(starts(ago), 1), "gen_ai.usage.input_tokens": about(42_000, 2), "gen_ai.usage.output_tokens": about(480, 3) }),
      ];
    });
    const tool = (name: string, more: object) => span({ "gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": name, "gen_ai.conversation.id": `01B2C3D400700000000000000${ago % TITLES.length}`, "meh.project": "calc", ...more });
    const ran = commands.flatMap(({ command, project, takes, failed, stopped }) => {
      const its = { "meh.project": project, "meh.command": command, "meh.commands.count": 1, "span.duration": about(takes(ago)) };
      return [
        tool("Bash", { ...its, n: 25 }),
        tool("Bash", { ...its, n: failed ?? 0, "error.type": "tool_failed" }),
        tool("Bash", { ...its, n: stopped?.(ago) ?? 0, "error.type": "interrupted", "span.duration": 9000 }),
      ].filter(({ n }) => n);
    });
    if (ago % WEEK) return [...worked, ...ran];
    const both = tool("Bash", { n: 25 * WEEK, "meh.command": "cargo fmt", "meh.commands.count": 2, "span.duration": 90_000 + (90 - ago) * 1000 });
    return [...worked, ...ran, both, ...FILES.map(([name, takes, n]) => tool(name, { n: n * WEEK, "span.duration": takes }))];
  });

const colleague = () => history({ user: "2", days: 30, commands: [], models: [{ model: "somebody-elses", effort: "high", turns: 40, takes: (ago) => (ago > 9 ? 1000 : 90_000), cost: 9 }] });
const aTest = ["invoke_agent", "chat"].map((operation): Span => ({ at: now - DAY / 2, trace: "a-test", "user.id": "1", "gen_ai.operation.name": operation, "gen_ai.request.model": "test", "span.duration": 1000 }));
const few = { models: MODELS.slice(0, 1), commands: COMMANDS.slice(0, 1) };
const steady = { models: few.models.map((its) => ({ ...its, takes: () => its.takes(90) })), commands: few.commands.map((its) => ({ ...its, takes: () => its.takes(90) })) };

const HISTORIES: Record<string, () => Span[]> = {
  calculator: () => [...history(), ...colleague()],
  search: () => [...history(few), ...colleague()],
  website: () => history({ ...few, commands: COMMANDS }),
  warehouse: () => history(steady),
  emails: () => history({ days: 3, models: MODELS.map(({ blocked, ...its }) => its) }),
  "ios-app": () => history({ days: 28, commands: [], models: [{ ...HAIKU, starts: (ago) => (ago > 8 ? 0.6 : 1.4) }] }),
  "landing-page": () => [...aTest, ...colleague()],
};
const FAILS: Record<string, number> = { gateway: 429, payments: 503, "not-there": 404 };

const paramsOf = (url: string): Params => {
  const all = url.slice(url.indexOf("?") + 1).split("&").map((pair) => pair.split("=").map(decodeURIComponent) as [string, string]);
  const getAll = (name: string) => all.filter(([its]) => its === name).map(([, value]) => value);
  return { getAll, get: (name) => getAll(name)[0] ?? null, keys: () => all.map(([name]) => name) };
};

const explored = (slug: string, isPartly: (query: string) => boolean = () => false) => {
  const known = new Map<string, MockResponse>();
  let spans: Span[] | undefined;
  const answers = (url: string): MockResponse => {
    if (FAILS[slug]) return { status: FAILS[slug] };
    const params = paramsOf(url);
    const [, what] = url.match(/^https:\/\/us\.sentry\.io\/api\/0\/organizations\/acme\/(events|events-timeseries)\/\?/)!;
    assert.equal(params.get("project"), "101");
    spans ??= HISTORIES[slug]!();
    const { status, body } = explores(what!, spans, params, isPartly(params.get("query")!));
    assert.equal(status, 200, JSON.stringify(body));
    return { json: body };
  };
  return (url: string) => known.get(url) ?? known.set(url, answers(url)).get(url)!;
};

const sendsTo = (slug: string) => ({ label: `acme/${slug}`, value: { region: US, organization: "acme", project: "101", slug } });
const at = (slug: string, isPartly?: (query: string) => boolean) => ({ account: { user_id: "1", sends_to: sendsTo(slug), responses: explored(slug, isPartly) } });

export const samples: Samples = {
  page: at("calculator"),
  settings: {
    account: {
      responses: {
        "https://sentry.io/api/0/organizations/": { json: [{ slug: "acme", links: { regionUrl: US } }] },
        [`${US}/api/0/organizations/acme/projects/?collapse=latestDeploys&collapse=unusedFeatures`]: { json: [{ id: "7", slug: "website" }] },
      },
    },
  },
};

const DAYS = 29;
const LATELY = 22;
const month = (each: (day: number) => Partial<Day>): Day[] => Array.from({ length: DAYS }, (_, day) => ({ count: 60, read: 40_000, wrote: 500, value: null, ...each(day) }));
const responses = (value: (day: number) => number, more: (day: number) => Partial<Day> = () => ({})) => month((day) => ({ value: value(day) * wave(day), ...more(day) }));
const says = (days: Day[], rules: Rules = RESPONSES) => {
  const said = compare(days, rules);
  return typeof said === "string" ? said : { ...said, from: Math.round(said.from / 100) / 10, to: Math.round(said.to / 100) / 10 };
};
const since = (days: Day[], rules?: Rules) => (says(days, rules) as { since?: number }).since;

test("a model that got slower and stayed there is a line, with the day it began", () => {
  const slower = says(responses((day) => (day < 20 ? 3600 : 4900))) as { from: number; to: number; since: number };
  assert.equal(slower.since, 20);
  assert.ok(slower.from > 3.4 && slower.from < 3.8 && slower.to > 4.6 && slower.to < 5.2, JSON.stringify(slower));
  assert.equal(says(responses((day) => (day < 24 ? 5000 : 3000))), "same", "only 5 of the last 7 days");
  assert.equal(since(responses((day) => (day < 23 ? 5000 : 3000))), 23, "faster counts too");
});

test("too little data is never a line", () => {
  const slower = (day: number) => (day < LATELY ? 3000 : 6000);
  assert.equal(says([]), "too little");
  assert.equal(says(responses(slower, () => ({ count: 19 }))), "too little");
  assert.equal(says(responses(slower, (day) => ({ count: day < 18 ? 0 : 60 }))), "too little", "4 days before");
  assert.equal(says(responses(slower, (day) => ({ count: day > 25 ? 3 : 60 }))), "too little", "4 days lately");
  const runs = (count: number) => month((day) => ({ value: slower(day) * wave(day), count }));
  assert.equal(says(runs(4), RUNS), "too little");
  assert.equal(since(runs(5), RUNS), LATELY, "a command needs fewer");
});

test("odd days change nothing, neither their number nor when it began", () => {
  for (const odd of [5, 22, 25, 28]) assert.equal(says(responses((day) => (day === odd ? 20_000 : 3000))), "same", `day ${odd}`);
  assert.equal(says(responses((day) => ([22, 24, 26].includes(day) ? 9000 : 3000))), "same");
  const step = (day: number) => (day < LATELY ? 3000 : 4500);
  assert.equal(since(responses((day) => (day === 9 ? 12_000 : step(day)))), LATELY);
  assert.equal(since(responses((day) => (day === 25 ? 3000 : step(day)))), LATELY);
});

test("a slow drift has no day it began", () => {
  const drift = says(responses((day) => 3000 + day * 100)) as { from: number; to: number; since?: number };
  assert.equal(drift.since, undefined);
  assert.ok(drift.to > drift.from * 1.2);
  assert.equal(says(responses((day) => 3000 + day * 15)), "same");
});

test("a switch of effort is two short histories, not a slower model", () => {
  const isHigh = (day: number) => day >= LATELY;
  const at = (high: boolean) => responses(() => (high ? 7000 : 3000), (day) => ({ count: isHigh(day) === high ? 60 : 0 }));
  assert.deepEqual([at(true), at(false)].map((days) => says(days)), ["too little", "too little"]);
});

test("longer answers and more to read explain a slower model, so it's no line", () => {
  const slower = (day: number) => (day < LATELY ? 3000 : 4500);
  const from = (one: number, other: number) => (day: number) => (day < LATELY ? one : other);
  assert.equal(says(responses(slower, (day) => ({ wrote: from(500, 800)(day) }))), "same");
  assert.equal(says(responses(slower, (day) => ({ read: from(40_000, 90_000)(day) }))), "same");
  assert.equal(says(responses(slower, (day) => ({ wrote: from(800, 500)(day) }))), "same", "shorter ones are other work");
  assert.equal(says(responses(slower, () => ({ wrote: null }))), "same", "nobody knows how much");
  assert.equal(since(responses(slower, (day) => ({ wrote: from(500, 520)(day) }))), LATELY);
});

test("a new model has nothing to compare with", () => {
  assert.equal(says(responses(() => 6000, (day) => ({ count: day < 19 ? 0 : 90 }))), "too little");
});

test("a week off changes nothing", () => {
  const isOff = (first: number, day: number) => day >= first && day < first + 7;
  const off = (first: number) => month((day) => ({ count: isOff(first, day) ? 0 : 60, value: isOff(first, day) ? null : 3000 * wave(day) }));
  assert.equal(says(off(10)), "same");
  assert.equal(says(off(15)), "same", "just before");
  assert.equal(says(off(22)), "too little", "all of the last days");
  const back = responses((day) => (day < 20 ? 3000 : 4500), (day) => ({ count: isOff(13, day) ? 0 : 60 }));
  assert.equal(since(back), 20, "it began on the first day back");
});

test("a command has to move by something you'd notice", () => {
  const from = (one: number, other: number) => month((day) => ({ value: (day < LATELY ? one : other) * wave(day) }));
  assert.equal(says(from(40, 80), RUNS), "same");
  assert.equal(since(from(40_000, 60_000), RUNS), LATELY);
});

test("what only goes up and down is next to never a line, however wildly", () => {
  let seed = 7;
  const random = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
  const noise = (wide: number) => month(() => ({ value: 3000 * Math.exp(wide * (random() + random() + random() - 1.5)) }));
  const lines = (wide: number) => Array.from({ length: 60 }, () => says(noise(wide))).filter((it) => typeof it !== "string").length;
  assert.equal(lines(0.2), 0);
  for (const wide of [0.5, 1]) assert.ok(lines(wide) < 2, `${lines(wide)} of 60`);
});

const children = ({ data }: Rendered): any[] => data.children ?? [data];
const texts = (page: Rendered): string[] => children(page).flatMap(({ text, title }) => text ?? title ?? []);
const under = (page: Rendered, title: string): any[] | undefined => {
  const all = children(page);
  const at = all.findIndex(({ text }) => text === title);
  return at < 0 ? undefined : all[at + 1]?.rows;
};
const part = (page: Rendered, view: string) => children(page).find((it) => it.view === view);
const picks = (page: Rendered, label: string) => children(page).find((it) => it.label === label);
const labels = (pick: any) => pick.choices.map(({ label }: any) => label);
const titles = (rows: any[] | undefined) => rows?.map(({ title }) => title);

const saysWhatFails = (page: Rendered) => {
  const failing = under(page, "Commands that fail most")!;
  assert.deepEqual(failing.map(({ title, detail }) => [title, detail]), [["npm test", "website"], ["cargo test", "calc"]]);
  const [bad, runs] = failing[1].says.match(/[\d,]+/g).map((it: string) => Number(it.replace(",", "")));
  assert.equal(bad / runs, 3 / 28);
};

const saysWhatWasBlocked = (page: Rendered) => {
  const [, blocked, all, share] = texts(page).join(" ").match(/([\d,]+) of ([\d,]+) turns, ([\d.]+)%/)!.map((it) => Number(it.replace(",", ""))) as [number, number, number, number];
  assert.ok(Math.abs((100 * blocked) / all - share) < 0.1, `${blocked} of ${all}`);
  const kinds = children(page).find((_, at) => children(page)[at - 2]?.text === "Blocked by safeguards").rows;
  assert.deepEqual(titles(kinds), ["Cybersecurity", "Biology"]);
  assert.match(kinds[0].detail, /^claude-opus-5-5, gpt-6.3-astra: \d+ stopped, \d+ went on with another model$/);
  assert.match(kinds[1].detail, /^claude-haiku-5-5: \d+ went on without a helper$/);
  assert.equal(sum(kinds.map(({ says }: any) => parseInt(says))), blocked);
  const threads = under(page, "Threads blocked most")!;
  assert.ok(threads.length > 1 && threads.every(({ thread, title }) => thread && title !== "A thread"));
};

const saysWhatCostMost = (page: Rendered) => {
  const costly = under(page, "Threads that cost most")!;
  const cost = costly.map(({ says }) => Number(says.replace(/[$,]/g, "")));
  assert.ok(cost.length === 4 && cost.every((it, at) => it > 0 && it <= (cost[at - 1] ?? Infinity)), cost.join());
  assert.ok(costly.every(({ thread, open, title }) => thread && !open && title !== "A thread"));
};

test("the page says what got slower, where time goes and which models worked, in few requests", async () => {
  const page = await render.page(at("calculator"));
  const changes = under(page, "What changed")!;
  assert.deepEqual(titles(changes)!.toSorted(), ["cargo clippy takes longer", "claude-opus-5-5 got slower"], "failed and stopped runs don't count");
  for (const { detail, trend, open } of changes) {
    assert.match(detail, /^\S+( s)? to \S+( s)? .*, since about \w+ \d+$/);
    assert.equal(trend.length, DAYS);
    assert.ok(open);
  }
  const headings = ["What changed", "Projects", "Where the time goes", "Commands that fail most", "Threads that cost most", "Models on your work", "Blocked by safeguards", "Threads blocked most"];
  assert.deepEqual(texts(page).filter((text) => !text.includes(".")), headings);
  const { shares } = part(page, "shares");
  assert.ok(shares.length <= 8 && shares.at(-1).label === "Everything else");
  const { rows } = part(page, "table");
  assert.deepEqual(rows.map(([model]: string[]) => model), ["claude-opus-5-5", "gpt-6.3-astra", "claude-haiku-5-5"], "nobody else's work");
  const cost = (model: string) => rows.find(([its]: string[]) => its === model).at(-1);
  assert.equal(cost("gpt-6.3-astra"), "–", "nobody said what it cost");
  const opus = Number(cost("claude-opus-5-5").replace(/[$,]/g, ""));
  assert.ok(Math.abs(opus - DAYS * 14 * 0.4) < SOMETIMES * 14 * 0.4, `$${opus}: what a turn cost is on the turn too, and counts once`);
  assert.ok(page.requests.length <= 15, `${page.requests.length} requests, of 20 at most`);
  assert.ok(page.requests.every((url) => paramsOf(url).get("query")!.startsWith('(user.id:"1" OR tags[user.id,string]:"1")')));
  saysWhatFails(page);
  saysWhatWasBlocked(page);
  saysWhatCostMost(page);
});

test("a change opens the threads where it shows most, from the day it began", async () => {
  const page = await render.page(at("search"));
  for (const { title } of under(page, "What changed")!) {
    const opened = await page.open(title);
    const [its, threads] = children(opened).filter(({ view }) => view === "rows").map(({ rows }) => rows);
    assert.deepEqual([its[0].title, its[0].open, opened.data.up], [title, undefined, { range: "month" }]);
    assert.ok(threads.length > 1 && threads.every(({ thread, open, title }: any) => thread && !open && title !== "A thread"));
    const most = threads.map(({ detail }: any) => parseFloat(detail) * (detail.includes(" min") ? 60 : 1));
    assert.ok(most[0] >= most.at(-1), most.join());
    assert.ok(Date.parse(`${paramsOf(opened.requests[0]!).get("start")}Z`) > now - 16 * DAY);
  }
});

const muchOf = (url: string): MockResponse => {
  const params = paramsOf(url);
  const what = (field: string, at: number) => (isAFunction(field) ? 1000 + at : `${field} ${at}`);
  const count = (length: number) => Array.from({ length }, (_, at) => at);
  const fields = params.getAll("field");
  if (fields.length) return { json: { data: count(100).map((at) => Object.fromEntries(fields.map((field) => [field, what(field, at)]))) } };
  const today = Math.floor(now / DAY) * DAY;
  const values = (axis: string) => count(30).map((ago) => ({ timestamp: today - (29 - ago) * DAY, value: 29 - ago > 7 || axis.includes("tokens") ? 20_000 : 40_000 }));
  const groupBy = (at: number) => params.getAll("groupBy").map((key) => ({ key, value: what(key, at) }));
  const timeSeries = count(10).flatMap((at) => params.getAll("yAxis").map((yAxis) => ({ yAxis, groupBy: groupBy(at), meta: { dataScanned: "full" }, values: values(yAxis) })));
  return { json: { timeSeries } };
};

test("it fits in its steps and requests however much there is", async () => {
  const page = await render.page({ account: { ...at("calculator").account, responses: muchOf } });
  assert.equal(under(page, "What changed")!.length, 3);
  assert.ok(page.requests.length <= 15, `${page.requests.length} requests, of 20 at most`);
});

test("three months are a sample, and never say what changed", async () => {
  const page = await (await render.page(at("search"))).pick("Time", "Last 3 months");
  const range = picks(page, "Time");
  assert.deepEqual(range.chosen, { range: "sample" });
  assert.match(range.detail, /sample/);
  assert.ok(!texts(page).includes("What changed") && !page.requests.some((url) => paramsOf(url).get("yAxis")));
  assert.equal(picks(await render.page(at("ios-app")), "Time"), undefined, "nothing older, so no choice");
});

test("a project is picked on top or in the list, and is all the page is about", async () => {
  const page = await render.page(at("website"));
  assert.deepEqual(labels(picks(page, "Project")), ["All projects", "calc", "website"]);
  assert.deepEqual(children(page).slice(0, 2).map(({ view }) => view), ["pick", "pick"], "so meh puts them beside the title");
  const listed = under(page, "Projects")!;
  assert.deepEqual(titles(listed)!.toSorted(), ["calc", "website"]);
  for (const { detail, says } of listed) assert.ok(/^[\d,]+ turns, \d+ \w+$/.test(detail) && says.startsWith("$"), `${detail} ${says}`);

  const its = await page.pick("Project", "website");
  assert.deepEqual(listed.find(({ title }) => title === "website").open, picks(page, "Project").choices[2].value);
  assert.deepEqual(picks(its, "Project").chosen, { range: "month", project: "website" });
  assert.equal(labels(picks(its, "Project")).length, 3, "the others can still be picked");
  assert.deepEqual(picks(its, "Time").choices.map(({ value }: any) => value.project), ["website", "website"]);
  assert.equal(under(its, "Projects"), undefined);
  const about = its.requests.map(paramsOf).filter((params) => !params.getAll("field").includes("meh.project") && params.get("query")!.includes("has:gen_ai.response.model"));
  assert.ok(about.filter((params) => !params.get("query")!.includes('meh.project:"website"')).length <= 1, "only whether there's a sample is asked of all");
  const shares = part(its, "shares").shares.map(({ label }: any) => label);
  assert.ok(shares.includes("npm test") && !shares.includes("cargo clippy"), shares.join());

  const calc = await page.open("calc");
  assert.equal(under(calc, "Commands that fail most")![0].detail, undefined);
  assert.ok(!calc.row("cargo clippy takes longer").text.includes(" in calc"));
  const opened = await calc.open("cargo clippy takes longer");
  assert.deepEqual(opened.data.up, { range: "month", project: "calc" });
  assert.ok(!titles(under(opened, "Slowest in"))!.includes("A thread"), "also one that worked in two projects");
});

test("a model that takes longer to start is a line of its own", async () => {
  const page = await render.page(at("ios-app"));
  assert.match(page.row("claude-haiku-5-5 takes longer to start").data.rows[0].detail, /^\d+ ms to \S+ m?s until it starts to answer, since about /);
});

test("what was only read in part isn't compared, and the rest is", async () => {
  const says = async (slug: string, isPartly: (query: string) => boolean) => {
    const page = await render.page(at(slug, isPartly));
    return { lines: titles(under(page, "What changed")), isAll: !texts(page).includes("Couldn't compare everything.") };
  };
  const ofModels = (query: string) => query.includes("gen_ai.operation.name:chat");
  assert.deepEqual(await says("search", ofModels), { lines: ["cargo clippy takes longer"], isAll: false });
  assert.deepEqual(await says("search", () => true), { lines: undefined, isAll: false });
});

test("each state says what it is", async () => {
  assert.ok(texts(await render.page(at("warehouse"))).includes("No clear change in the last 7 days."));
  const emails = await render.page(at("emails"));
  assert.ok(texts(emails).includes("Too little to compare yet."));
  assert.equal(under(emails, "Blocked by safeguards"), undefined, "nothing was, so it says nothing");
  assert.equal((await render.page(at("landing-page"))).text, "Nothing yet\nIt counts threads sent since you signed in.", "a test and a colleague's work don't count");
  await assert.rejects(render.page(at("gateway")), /Sentry had too many questions at once. Wait a minute/);
  await assert.rejects(render.page(at("payments")), /us.sentry.io answered 503/);
  assert.equal((await render.page(at("not-there"))).text, "Nothing to show\nYour sign-in can't see acme/not-there");
  const { account } = at("calculator");
  for (const draws of [render.page, render.settings]) {
    const odd = await draws({ account: { ...account, responses: () => ({ json: {} }) } });
    assert.match(odd.text, /Sentry answered with something meh doesn't know/);
  }
  const refused = await render.settings({ account: { responses: () => ({ status: 403 }) } });
  assert.equal(refused.text, "Your sign-in can't see your organizations. Sign out and in again.");
});

test("it asks nothing until it knows whose work to show", async () => {
  const sends_to = sendsTo("calculator");
  const states = [
    ["Not signed in", { signed_in: false, sends_to }],
    ["Your threads don't go to Sentry", { user_id: "1" }],
    ["Sign in again", { sends_to }],
  ] as const;
  for (const [title, account] of states) {
    const { data, requests } = await render.page({ account });
    assert.deepEqual([data.view, data.title, requests.length], ["nothing", title, 0]);
  }
});

type Organization = { region: string; projects?: Json; teams?: Json; status?: number };
const team = (slug: string, isMember: boolean, access: string[] = []) => ({ slug, isMember, access });
const ORGANIZATIONS: Record<string, Organization> = {
  acme: { region: "us", projects: [{ id: "7", slug: "website" }, { id: "8", slug: "worker" }], teams: [team("platform", true, ["project:read"]), team("theirs", false, ["project:read"]), team("run-by-me", false, ["project:read", "project:write"])] },
  berlin: { region: "de", projects: [{ id: "7", slug: "api" }], teams: [team("api", true)] },
  closed: { region: "us", status: 401 },
  empty: { region: "us", projects: [], teams: [team("theirs", false)] },
  "a/b": { region: "us", status: 503 },
};
const answers = (made: MockResponse = {}) => (url: string): MockResponse | undefined => {
  if (url === "https://sentry.io/api/0/organizations/") return { json: Object.entries(ORGANIZATIONS).map(([slug, { region }]) => ({ slug, links: { regionUrl: `https://${region}.sentry.io` } })) };
  if (url === "https://de.sentry.io/api/0/teams/berlin/api/projects/") return made;
  if (url.endsWith("/keys/?status=active")) return { json: [{ dsn: { public: `https://key@o1.ingest.${new RegExp("//([^.]+)").exec(url)![1]}.sentry.io/7` } }] };
  for (const [slug, { region, projects, teams, status }] of Object.entries(ORGANIZATIONS)) {
    const its = `https://${region}.sentry.io/api/0/organizations/${encodeURIComponent(slug)}`;
    if (url === `${its}/projects/?collapse=latestDeploys&collapse=unusedFeatures`) return { status, json: projects };
    if (url === `${its}/teams/?detailed=0`) return { status, json: teams };
  }
  return undefined;
};
const WEBSITE = { region: US, organization: "acme", project: "7", slug: "website" };
const PROJECT = "Project for your threads";
const NEW = "New project for threads";
const WHO_READS = "Best one just for this. Whoever can open it can read your threads.";
const quiet = (page: Rendered) => children(page).filter(({ view }) => view === "quiet").map(({ text }) => text);
const set = (label?: string, value: Json = WEBSITE) => render.settings({ account: { responses: answers(), ...(label && { sends_to: { label, value } }) } });

test("the settings ask for a project and say where its DSN is", async () => {
  const start = await set();
  assert.equal(picks(start, "Organization").chosen, "acme");
  assert.deepEqual([labels(picks(start, PROJECT)), picks(start, PROJECT).chosen], [["website", "worker"], undefined]);
  const picked = await start.pick(PROJECT, "website");
  const url = "https://us.sentry.io/api/0/projects/acme/7/keys/?status=active";
  assert.deepEqual(picked.effects.sends_threads_to, [{ url, pointer: "/0/dsn/public", label: "acme/website", value: WEBSITE }]);
  assert.deepEqual(picks(picked, PROJECT).chosen, WEBSITE);
  assert.deepEqual((await picked.pick(PROJECT, "Off")).effects.sends_threads_to, [null]);
});

test("the settings show the project you picked wherever you look", async () => {
  const here = await set("acme/website");
  assert.deepEqual([labels(picks(here, PROJECT)), picks(here, PROJECT).chosen], [["website", "worker"], WEBSITE]);
  const states: [string, string[], string[]][] = [
    ["berlin", ["acme/website", "api"], []],
    ["closed", ["acme/website"], ["Your sign-in can't see closed's projects."]],
    ["empty", ["acme/website"], ["empty has no projects yet."]],
  ];
  for (const [organization, all, says] of states) {
    const there = await here.pick("Organization", organization);
    assert.deepEqual([labels(picks(there, PROJECT)), quiet(there), picks(there, PROJECT).chosen], [all, says, WEBSITE]);
    assert.deepEqual(quiet(await (await set()).pick("Organization", organization)), says);
  }
  const renamed = await set("acme/old-name", { ...WEBSITE, slug: "old-name" });
  assert.deepEqual([labels(picks(renamed, PROJECT)), picks(renamed, PROJECT).chosen], [["website", "worker"], WEBSITE]);
  const failed = await here.pick("Organization", "a/b");
  assert.deepEqual([labels(picks(failed, PROJECT)), quiet(failed)], [["acme/website"], ["Couldn't load a/b's projects. us.sentry.io answered 503."]]);
  assert.deepEqual((await failed.click("Try again")).data, failed.data);
  await assert.rejects(here.click("Try again"), /no button/);
});

test("the settings say where threads still go once the sign-in expired", async () => {
  assert.equal((await render.settings({ account: { signed_in: false } })).text, "Sign in to choose where your threads are sent.");
  const expired = await render.settings({ account: { signed_in: false, sends_to: { label: "acme/website", value: WEBSITE } } });
  assert.equal(expired.text, "Your threads still go to acme/website. Sign in to change that.");
});

test("the settings offer a new project, and say who can read it until one is picked", async () => {
  const start = await set();
  for (const organization of ["acme", "empty"]) {
    const { create, detail } = picks(await start.pick("Organization", organization), PROJECT);
    assert.deepEqual([create, detail], [{ label: NEW, value: { creates_in: organization } }, WHO_READS]);
  }
  const picked = await set("acme/website");
  assert.ok(picks(picked, PROJECT).create && !picks(picked, PROJECT).detail);
  const closed = await picked.pick("Organization", "closed");
  assert.equal(picks(closed, PROJECT).create, undefined, "nobody knows what's there");
});

test("the settings list the teams you can create in, and pick the only one", async () => {
  const several = await (await set()).pick(PROJECT, NEW);
  assert.deepEqual([picks(several, PROJECT).chosen, picks(several, PROJECT).detail], [{ creates_in: "acme" }, WHO_READS]);
  assert.deepEqual([labels(picks(several, "Team")), picks(several, "Team").chosen], [["platform", "run-by-me"], undefined]);
  assert.equal(part(several, "buttons"), undefined);
  const picked = await several.pick("Team", "run-by-me");
  assert.deepEqual(picks(picked, "Team").chosen, { creates_in: "acme", team: "run-by-me" });
  assert.equal(part(picked, "buttons").buttons[0].ask.initial, "meh-thread-transcripts");
  const none = await (await (await set()).pick("Organization", "empty")).pick(PROJECT, NEW);
  assert.deepEqual([picks(none, "Team"), part(none, "buttons"), quiet(none)], [undefined, undefined, ["No team in empty lets you create projects."]]);
});

const inBerlin = async (made: MockResponse) => {
  const start = await render.settings({ account: { responses: answers(made) } });
  return (await start.pick("Organization", "berlin")).pick(PROJECT, NEW);
};

test("threads go to the very project it made", async () => {
  const its = await inBerlin({ status: 201, json: { id: "42", slug: "uber-threads-2", name: "Über threads" } });
  const { effects } = await its.click("Create", { typed: "Über threads" });
  const body = { name: "Über threads", slug: "uber-threads", platform: "other", default_rules: false };
  assert.deepEqual(effects.posted, [{ url: "https://de.sentry.io/api/0/teams/berlin/api/projects/", body }]);
  const value = { region: "https://de.sentry.io", organization: "berlin", project: "42", slug: "uber-threads-2" };
  const url = "https://de.sentry.io/api/0/projects/berlin/42/keys/?status=active";
  assert.deepEqual(effects.sends_threads_to, [{ url, pointer: "/0/dsn/public", label: "berlin/uber-threads-2", value }]);
});

test("it picks nothing it didn't make, and says why", async () => {
  const disabled = "Your organization has disabled this feature for members.";
  const states: [MockResponse, RegExp][] = [
    [{ status: 409, json: { detail: "A project with this slug already exists." } }, /berlin already has a project called threads. Choose another name/],
    [{ status: 403, json: { detail: disabled } }, /disabled this feature for members. Create it in Sentry, then pick it here/],
    [{ status: 400, json: { name: ['The name "threads" is reserved.'] } }, /The name "threads" is reserved/],
    [{ status: 404 }, /de.sentry.io answered 404/],
    [{ status: 504 }, /de.sentry.io answered 504/],
  ];
  for (const [answer, why] of states) await assert.rejects((await inBerlin(answer)).click("Create", { typed: "threads" }), why);
  const its = await inBerlin({ status: 201 });
  await assert.rejects(its.click("Create", { typed: "123" }), /needs a letter/);
  await assert.rejects(its.click("Create", { typed: "a".repeat(51) }), /50 characters/);
});
