import { extension, ui, type Account, type Choice, type Json, type Page, type Point, type Refused, type Settings, type Typed, type View } from "meh";

type Organization = { slug: string; links: { regionUrl: string } };
type Project = { id: string; slug: string };
type Team = { slug: string; isMember: boolean; access: string[] };
type Sent = { region: string; organization: string; project: string; slug: string };
type New = { creates_in: string; team?: string };
type Place = { region: string; organization: string; team: string };

const LONGEST_NAME = 50;
const WHO_READS = "Best one just for this. Whoever can open it can read your threads.";

const part = encodeURIComponent;

const projectsOf = ({ slug, links }: Organization) =>
  `${links.regionUrl}/api/0/organizations/${part(slug)}/projects/?collapse=latestDeploys&collapse=unusedFeatures`;

const teamsOf = ({ slug, links }: Organization) => `${links.regionUrl}/api/0/organizations/${part(slug)}/teams/?detailed=0`;

const keysOf = ({ region, organization, project }: Sent) =>
  `${region}/api/0/projects/${part(organization)}/${part(project)}/keys/?status=active`;

const destinationOf = (value: Sent) => ({ url: keysOf(value), pointer: "/0/dsn/public", label: `${value.organization}/${value.slug}`, value });

const creates = ({ isMember, access }: Team) => isMember || access.includes("project:write");

const notListed = (slug: string, what: string, { status, message }: Refused) => {
  const isClosed = status === 401 || status === 403;
  return { all: [], why: isClosed ? `Your sign-in can't see ${slug}'s ${what}.` : `Couldn't load ${slug}'s ${what}. ${message}.`, failed: !isClosed };
};

const listed = async <T>(slug: string, what: string, all: Promise<T[]>): Promise<{ all: T[]; why: string; failed: boolean }> =>
  all.then(
    (all) => ({ all, why: "", failed: false }),
    (error) => notListed(slug, what, error),
  );

const slugOf = (name: string) =>
  name
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "");

const saidBy = (json: Json | undefined): string | undefined => {
  if (typeof json === "string") return json;
  if (!json || typeof json !== "object") return undefined;
  if (!Array.isArray(json) && typeof json.detail === "string") return json.detail;
  return Object.values(json).map(saidBy).find(Boolean);
};

const whyNotMade = (slug: string, { organization }: Place, error: Refused) => {
  if (error.status === 409) return new Error(`${organization} already has a project called ${slug}. Choose another name`);
  if (error.status === undefined || error.status === 401) return error;
  const why = (saidBy(error.json) ?? error.message).replace(/\.$/, "");
  return new Error(error.status === 403 ? `${why}. Create it in Sentry, then pick it here` : why);
};

export type Day = { count: number; value: number | null; read?: number | null; wrote?: number | null };
export type Rules = { least: number; hasMoved: (from: number, to: number) => boolean; reads?: true };
export type Compared = { from: number; to: number; since?: number } | "same" | "too little";

const NOT_YOURS = [401, 403, 404];
const SECOND = 1000;
const DAY = 86_400_000;
const DAYS = 29;
const LATELY = 7;
const DAYS_ENOUGH = 5;
const MOVED = 0.2;
const ABOUT_AS_MUCH = 0.15;
const STANDS_OUT = 0.95;

const sum = (values: number[]) => values.reduce((all, value) => all + value, 0);

const quantile = (values: number[], share: number) => {
  const all = [...values].sort((a, b) => a - b);
  const place = (all.length - 1) * share;
  const low = all[Math.floor(place)]!;
  return low + (all[Math.ceil(place)]! - low) * (place % 1);
};

const median = (values: number[]) => quantile(values, 0.5);

const movedBy = (from: number, to: number) => (from > 0 ? Math.abs(to - from) / from : to > 0 ? Infinity : 0);

const scatter = (values: number[]) => {
  const mean = sum(values) / values.length;
  return sum(values.map((value) => (value - mean) ** 2));
};

const isADrift = (values: number[]) => {
  const steps = values.slice(2, -1).map((_, at) => scatter(values.slice(0, at + 2)) + scatter(values.slice(at + 2)));
  const middle = (values.length - 1) / 2;
  const slope = sum(values.map((value, at) => (at - middle) * value)) / sum(values.map((_, at) => (at - middle) ** 2));
  return scatter(values.map((value, at) => value - slope * at)) < Math.min(...steps);
};

const isAsMuch = (before: Day[], lately: Day[], moved: number) => {
  const about = (what: "read" | "wrote", most: number) => {
    const [from, to] = [before, lately].map((days) => days.flatMap((day) => day[what] ?? [])) as [number[], number[]];
    return from.length > 0 && to.length > 0 && movedBy(median(from), median(to)) <= most;
  };
  return about("read", ABOUT_AS_MUCH) && about("wrote", Math.min(ABOUT_AS_MUCH, moved / 2));
};

export const compare = (days: Day[], { least, hasMoved, reads }: Rules): Compared => {
  const solid = days.flatMap(({ value, ...day }, at) => (day.count >= least && value !== null ? [{ ...day, value, at }] : []));
  const [before, lately] = [true, false].map((isBefore) => solid.filter(({ at }) => at < days.length - LATELY === isBefore)) as [typeof solid, typeof solid];
  if (before.length < DAYS_ENOUGH || lately.length < DAYS_ENOUGH) return "too little";
  const values = (some: typeof solid) => some.map(({ value }) => value);
  const [from, to] = [median(values(before)), median(values(lately))];
  const isUp = to > from;
  const edges = [quantile(values(before), isUp ? 0.75 : 0.25), from * (isUp ? 1 + MOVED / 2 : 1 - MOVED / 2)];
  const isBeyond = ({ value }: { value: number }) => (isUp ? value > Math.max(...edges) : value < Math.min(...edges));
  const hasStayed = lately.filter(isBeyond).length >= lately.length - 1;
  if (!hasStayed || !hasMoved(from, to)) return "same";
  if (reads && !isAsMuch(before, lately, movedBy(from, to))) return "same";
  const beyond = solid.map(isBeyond);
  const isOneOff = (at: number) => !beyond[at] && at > before.length && beyond[at - 1] && beyond[at + 1] !== false;
  const lastUsual = beyond.findLastIndex((it, at) => !it && !isOneOff(at));
  const [usual, after] = [values(solid.slice(0, lastUsual + 1)), values(solid.filter((_, at) => at > lastUsual && beyond[at]))];
  const further = sum(usual.map((one) => after.filter((other) => (isUp ? other > one : other < one)).length));
  if (further < STANDS_OUT * usual.length * after.length) return "same";
  return isADrift(values(solid)) ? { from, to } : { from, to, since: solid[lastUsual + 1]!.at };
};

const isLonger = (from: number, to: number) => movedBy(from, to) >= MOVED;

export const RESPONSES: Rules = { least: 20, hasMoved: isLonger, reads: true };
export const RUNS: Rules = { least: 5, hasMoved: (from, to) => isLonger(from, to) && Math.abs(to - from) >= SECOND / 2 };

type Param = [name: string, value: string];
type Series = { yAxis: string; groupBy: { key: string; value: string | null }[] | null; meta: { isOther?: boolean; dataScanned?: string }; values: { timestamp: number; value: number | null }[] };
type Answered = { timeSeries: Series[] };
type Table = { data: Record<string, string | number | null>[] };
type Row = Table["data"][number];
type Group = { of: (string | null)[]; days: Record<string, (number | null)[]> };
type Reads = { get: Account["get"]; sent: Sent; userId: string; project?: string; start: number; end: number };
type Counted = "response" | "run";
type Threads = { heading: string; asks: string; by: string; isMost: boolean; least: number; counts: Counted };
type Range = "month" | "sample";
type Shown = { range: Range; project?: string };
type Change = { title: string; detail: string; trend: Point[]; since: number; threads: Threads };
type Opened = Change & { from: Shown };
type Looked = { compared: Compared; opens: Change }[];
type Asked = { groups: Group[]; isWhole: boolean };

const WORKED = "!has:error.type";
const FAILED = "error.type:tool_failed";
const CHAT = "gen_ai.operation.name:chat has:gen_ai.response.model";
const RESPONSE = `${CHAT} meh.usage.of:response ${WORKED}`;
const COMMAND = "gen_ai.operation.name:execute_tool has:meh.command has:meh.project tags[meh.commands.count,number]:1";
const AT_WORK = `(gen_ai.operation.name:execute_tool OR (${CHAT} (meh.usage.of:response OR !has:meh.usage.of)))`;
const HAS_START = "has:tags[gen_ai.response.time_to_first_chunk,number]";
const OPERATION = "gen_ai.operation.name";
const MODEL = "gen_ai.response.model";
const EFFORT = "gen_ai.request.reasoning.level";
const THREAD = "gen_ai.conversation.id";
const TITLE = "meh.thread.title";
const TOOL = "gen_ai.tool.name";
const NAME = "meh.command";
const PROJECT = "meh.project";
const BLOCKED = "meh.blocked.outcome";
const BLOCKED_FOR = "meh.blocked.category";
const BLOCKED_ON = "meh.blocked.model";
const BY_MODEL = [MODEL, EFFORT];
const BY_COMMAND = [PROJECT, NAME];
const COUNT = "count()";
const TIME = "p50(span.duration)";
const TOTAL_TIME = "sum(span.duration)";
const TO_START = "p50(tags[gen_ai.response.time_to_first_chunk,number])";
const READ = "p50(gen_ai.usage.input_tokens)";
const WROTE = "p50(gen_ai.usage.output_tokens)";
const TURNS = "count_unique(trace)";
const COST = "sum(tags[meh.cost_usd,number])";

const KINDS: [kind: string, tools: string[]][] = [
  ["Reading files", ["read", "view", "notebookread"]],
  ["Editing files", ["edit", "write", "multiedit", "notebookedit", "apply_patch"]],
  ["Searching", ["search", "grep", "glob", "ls"]],
  ["The web", ["webfetch", "websearch", "web_search"]],
  ["Helpers", ["agent", "task"]],
  ["Other commands", ["bash", "run", "shell"]],
];
const SAFEGUARDS: Record<string, string> = { cyber: "Cybersecurity", bio: "Biology" };
const OTHER = "Everything else";
const NOT_SAID = "–";

const MOST_GROUPS = 10;
const MOST_CHANGES = 3;
const MOST_BARS = 8;
const MOST_MODELS = 8;
const MOST_THREADS = 8;
const MOST_FAILING = 3;
const LEAST_FAILED = 2;
const MOST_COSTLY = 4;
const MOST_BLOCKED = 4;
const MOST_SAFEGUARDS = 6;
const MOST_NAMED = 3;
const SAMPLE_DAYS = 90;
const MINUTE = 60 * SECOND;
const HOUR = 60 * MINUTE;
const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

const numberIn = (row: Row, field: string) => Number(row[field] ?? 0);
const scaled = (value: number | null | undefined, by: number) => (typeof value === "number" ? value * by : null);
const today = () => Math.floor(Date.now() / DAY) * DAY;
const dayAt = (day: number) => today() - (DAYS - day) * DAY;
const dayOf = (at: number) => `${MONTHS[new Date(at).getUTCMonth()]} ${new Date(at).getUTCDate()}`;
const grouped = (count: number) => String(Math.round(count)).replace(/\B(?=(\d{3})+$)/g, ",");
const turnsOf = (count: number) => `${grouped(count)} turn${count === 1 ? "" : "s"}`;
const dollars = (value: number) => (value < 0.01 ? "under $0.01" : value < 10 ? `$${value.toFixed(2)}` : `$${grouped(value)}`);

const time = (ms: number) => {
  if (ms < SECOND) return `${Math.round(ms)} ms`;
  if (ms < 10 * SECOND) return `${(ms / SECOND).toFixed(1)} s`;
  if (ms < 2 * MINUTE) return `${Math.round(ms / SECOND)} s`;
  if (ms < 2 * HOUR) return `${Math.round(ms / MINUTE)} min`;
  return `${grouped(ms / HOUR)} h`;
};

const quoted = (value: string) => `"${value.replace(/[\\*]/g, "\\$&").replace(/"/g, '\\"')}"`;
const is = (what: string, value: string | null) => (value === null || value === "" ? `!has:${what}` : `${what}:${quoted(value)}`);

class NothingToShow extends Error {}

const asked = async <T>(what: Promise<T>, isIt: (answer: T) => boolean): Promise<T> => {
  const answer = await what;
  if (!isIt(answer)) throw new NothingToShow("Sentry answered with something meh doesn't know");
  return answer;
};

const orWhyNot = (error: unknown, says: (why: string) => View): View => {
  if (error instanceof NothingToShow) return says(error.message);
  throw error;
};

const whyNot = (error: Refused, { organization, slug }: Sent): Error => {
  const { status } = error;
  if (status === 429) error.message = "Sentry had too many questions at once. Wait a minute";
  if (status && NOT_YOURS.includes(status)) return new NothingToShow(`Your sign-in can't see ${organization}/${slug}`);
  return error;
};

const asking =
  ({ get, sent, userId, project, start, end }: Reads) =>
  <T>(what: "events" | "events-timeseries", query: string, more: Param[]): Promise<T> => {
    const mine = `(${is("user.id", userId)} OR ${is("tags[user.id,string]", userId)})`;
    const all: Param[] = [
      ["dataset", "spans"],
      ["project", sent.project],
      ["query", `${mine} ${project ? `${is(PROJECT, project)} ` : ""}${query}`],
      ["start", new Date(start).toISOString().slice(0, 19)],
      ["end", new Date(end).toISOString().slice(0, 19)],
      ...more,
    ];
    const asked = all.map(([name, value]) => `${name}=${part(value)}`).join("&");
    return get<Json>(`${sent.region}/api/0/organizations/${part(sent.organization)}/${what}/?${asked}`).then(
      (answer) => answer as T,
      (error: Refused) => {
        throw whyNot(error, sent);
      },
    );
  };

const table = async (its: Reads, query: string, fields: string[], sort: string) => {
  const more: Param[] = [...fields.map((field): Param => ["field", field]), ["sort", sort], ["per_page", "100"]];
  return (await asked(asking(its)<Table>("events", query, more), ({ data }) => Array.isArray(data))).data;
};

const byDays = async (its: Reads, query: string, groupBy: string[], axes: string[], sort: string): Promise<Asked> => {
  const answer = asking(its)<Answered>("events-timeseries", query, [
    ...groupBy.map((name): Param => ["groupBy", name]),
    ...axes.map((axis): Param => ["yAxis", axis]),
    ["interval", "1d"],
    ["topEvents", String(MOST_GROUPS)],
    ["excludeOther", "1"],
    ["sort", sort],
  ]);
  const { timeSeries } = await asked(answer, ({ timeSeries }) => Array.isArray(timeSeries));
  const groups = new Map<string, Group>();
  for (const { yAxis, groupBy: known, meta, values } of timeSeries) {
    if (!known || meta.isOther) continue;
    const of = groupBy.map((name) => known.find(({ key }) => key === name)?.value || null);
    const key = JSON.stringify(of);
    const group = groups.get(key) ?? { of, days: {} };
    const at = new Map(values.map(({ timestamp, value }) => [timestamp, value]));
    group.days[yAxis] = Array.from({ length: DAYS }, (_, day) => at.get(dayAt(day)) ?? null);
    groups.set(key, group);
  }
  return { groups: [...groups.values()], isWhole: timeSeries.every(({ meta }) => meta.dataScanned !== "partial") };
};

const daysOf = (value: (day: number) => number | null, { days }: Group, count = days[COUNT]): Day[] =>
  Array.from({ length: DAYS }, (_, day) => ({ count: count?.[day] ?? 0, value: value(day), read: days[READ]?.[day], wrote: days[WROTE]?.[day] }));

const since = (compared: Compared) => {
  if (typeof compared === "string") return "";
  return compared.since === undefined ? ", little by little" : `, since about ${dayOf(dayAt(compared.since))}`;
};

const looked = (days: Day[], rules: Rules, says: (value: number) => string, tell: (from: string, to: string, isMore: boolean) => Pick<Change, "title" | "detail" | "threads">): Looked[number] => {
  const compared = compare(days, rules);
  const { from, to } = typeof compared === "string" ? { from: 0, to: 0 } : compared;
  const told = tell(says(from), says(to), to > from);
  const trend = days.map(({ count, value }, day): Point => {
    const isSolid = count >= rules.least && value !== null;
    return { value: isSolid ? value : null, says: `${isSolid ? says(value) : "Too little"} on ${dayOf(dayAt(day))}` };
  });
  const began = typeof compared === "string" ? undefined : compared.since;
  return { compared, opens: { ...told, detail: `${told.detail}${since(compared)}`, trend, since: dayAt(began ?? DAYS - LATELY) } };
};

const responses = ({ groups }: { groups: Group[] }, field: string, isStart: boolean): Looked =>
  groups.flatMap((group) => {
    const [model, effort = null] = group.of;
    if (!effort && groups.some(({ of }) => of[0] === model && of[1])) return [];
    const values = group.days[field];
    const inMs = isStart ? SECOND : 1;
    return looked(daysOf((day) => scaled(values?.[day], inMs), group), RESPONSES, time, (from, to, isMore) => {
      const verb = isStart ? (isMore ? "takes longer to start" : "starts sooner") : isMore ? "got slower" : "got faster";
      const of = `${isStart ? "until it starts to answer" : "a response"}${effort ? `, at ${effort} effort` : ""}`;
      const asks = `${RESPONSE} ${isStart ? HAS_START : ""} ${is(MODEL, model!)} ${is(EFFORT, effort)}`;
      const threads: Threads = { heading: isMore ? "Slowest in" : "Fastest in", asks, by: field, isMost: isMore, least: 5, counts: "response" };
      return { title: `${model} ${verb}`, detail: `${from} to ${to} ${of}`, threads };
    });
  });

const runs = ({ groups }: { groups: Group[] }, isInOne: boolean): Looked =>
  groups.map((group) => {
    const [project, name] = group.of as [string, string];
    return looked(daysOf((day) => group.days[TIME]?.[day] ?? null, group), RUNS, time, (from, to, isMore) => {
      const asks = `${COMMAND} ${WORKED} ${is(PROJECT, project)} ${is(NAME, name)}`;
      const threads: Threads = { heading: isMore ? "Slowest in" : "Fastest in", asks, by: TIME, isMost: isMore, least: 2, counts: "run" };
      return { title: `${name} ${isMore ? "takes longer" : "got faster"}`, detail: `${from} to ${to}${isInOne ? "" : ` in ${project}`}`, threads };
    });
  });

const sizeOf = ({ compared }: Looked[number]) => (typeof compared === "string" ? 0 : Math.abs(compared.to - compared.from) / Math.max(compared.to, compared.from));

const NOT_ALL = ui.quiet("Couldn't compare everything.");

const whatChanged = async (its: Reads, from: Shown): Promise<View[]> => {
  const [response, start, ran] = await Promise.all([
    byDays(its, RESPONSE, BY_MODEL, [COUNT, TIME, READ, WROTE], `-${COUNT}`),
    byDays(its, `${RESPONSE} ${HAS_START}`, BY_MODEL, [COUNT, TO_START, READ, WROTE], `-${COUNT}`),
    byDays(its, `${COMMAND} ${WORKED}`, BY_COMMAND, [COUNT, TIME, TOTAL_TIME], `-${TOTAL_TIME}`),
  ]);
  const every = [
    ...(response.isWhole ? responses(response, TIME, false) : []),
    ...(start.isWhole ? responses(start, TO_START, true) : []),
    ...(ran.isWhole ? runs(ran, its.project !== undefined) : []),
  ];
  const isWhole = response.isWhole && start.isWhole && ran.isWhole;
  const changes = every.filter((it) => sizeOf(it) > 0).sort((a, b) => sizeOf(b) - sizeOf(a));
  if (changes.length) {
    const rows = changes.slice(0, MOST_CHANGES).map(({ opens }) => ({ title: opens.title, detail: opens.detail, trend: opens.trend, open: { ...opens, from } }));
    return isWhole ? [ui.rows(rows)] : [ui.rows(rows), NOT_ALL];
  }
  if (!isWhole) return [NOT_ALL];
  const isTooLittle = every.every(({ compared }) => compared === "too little");
  return [ui.quiet(isTooLittle ? "Too little to compare yet." : "No clear change in the last 7 days.")];
};

const kindOf = (row: Row) => {
  if (row[OPERATION] === "chat") return "Model responses";
  if (row[NAME]) return String(row[NAME]);
  const tool = String(row[TOOL] ?? "").toLowerCase();
  return KINDS.find(([, names]) => names.includes(tool))?.[0] ?? OTHER;
};

const whereTimeGoes = async (its: Reads) => {
  const rows = await table(its, AT_WORK, [OPERATION, TOOL, NAME, TOTAL_TIME], `-${TOTAL_TIME}`);
  const each = new Map<string, number>();
  for (const row of rows) each.set(kindOf(row), (each.get(kindOf(row)) ?? 0) + numberIn(row, TOTAL_TIME));
  const all = [...each].filter(([label, value]) => label !== OTHER && value > 0).sort(([, a], [, b]) => b - a);
  const rest = (each.get(OTHER) ?? 0) + sum(all.splice(MOST_BARS - 1).map(([, value]) => value));
  if (rest > 0) all.push([OTHER, rest]);
  return all.map(([label, value]) => ({ label, value, says: time(value) }));
};

const modelsAtWork = async (its: Reads) => {
  const [all, typical] = await Promise.all([
    table(its, CHAT, [MODEL, TURNS, COST], `-${TURNS}`),
    table(its, RESPONSE, [MODEL, COUNT, TIME], `-${COUNT}`),
  ]);
  return all.slice(0, MOST_MODELS).map((row) => {
    const usual = typical.find((it) => it[MODEL] === row[MODEL]);
    const cost = numberIn(row, COST);
    return [String(row[MODEL]), grouped(numberIn(row, TURNS)), usual ? time(numberIn(usual, TIME)) : NOT_SAID, cost > 0 ? dollars(cost) : NOT_SAID];
  });
};

const hasASample = async (its: Reads) => {
  const [row] = await table({ ...its, start: today() - SAMPLE_DAYS * DAY, end: its.start }, CHAT, [COUNT], `-${COUNT}`);
  return numberIn(row ?? {}, COUNT) > 0;
};

const projectsAtWork = (its: Reads) => table({ ...its, project: undefined }, `${CHAT} has:${PROJECT}`, [PROJECT, TURNS, COST], `-${TURNS}`);

const eachProject = async (its: Reads, projects: Row[], range: Range) => {
  const times = await table(its, `${AT_WORK} has:${PROJECT}`, [PROJECT, TOTAL_TIME], `-${TOTAL_TIME}`);
  return projects.map((row) => {
    const [project, turns, cost] = [String(row[PROJECT]), numberIn(row, TURNS), numberIn(row, COST)];
    const spent = numberIn(times.find((it) => it[PROJECT] === project) ?? {}, TOTAL_TIME);
    const detail = `${turnsOf(turns)}, ${time(spent)}`;
    return { title: project, detail, says: cost > 0 ? dollars(cost) : undefined, open: { range, project } };
  });
};

const failMost = async (its: Reads) => {
  const count = (how: string) => table(its, `${COMMAND} ${how}`, [PROJECT, NAME, COUNT], `-${COUNT}`);
  const [failed, all] = await Promise.all([count(FAILED), count(`(${WORKED} OR ${FAILED})`)]);
  const ranked = failed.flatMap((row) => {
    const same = all.find((it) => it[PROJECT] === row[PROJECT] && it[NAME] === row[NAME]);
    const [bad, runs] = [numberIn(row, COUNT), numberIn(same ?? {}, COUNT)];
    return bad >= LEAST_FAILED && runs >= RUNS.least ? [{ row, bad, runs }] : [];
  });
  const most = ranked.sort((a, b) => b.bad / b.runs - a.bad / a.runs).slice(0, MOST_FAILING);
  return most.map(({ row, bad, runs }) => ({ title: String(row[NAME]), detail: its.project ? undefined : String(row[PROJECT]), says: `${grouped(bad)} of ${grouped(runs)} runs` }));
};

const titlesOf = async (its: Reads, ids: string[]) => {
  const rows = ids.length ? await table({ ...its, project: undefined }, `has:${TITLE} ${THREAD}:[${ids.join(", ")}]`, [THREAD, TITLE, COUNT], `-${COUNT}`) : [];
  return (id: string) => String(rows.find((it) => it[THREAD] === id)?.[TITLE] ?? "A thread");
};

const costMost = async (its: Reads) => {
  const all = await table(its, `${CHAT} has:${THREAD}`, [THREAD, PROJECT, COST], `-${COST}`);
  const most = all.filter((row) => numberIn(row, COST) > 0).slice(0, MOST_COSTLY);
  const titleOf = await titlesOf(its, most.map((row) => String(row[THREAD])));
  return most.map((row) => {
    const thread = String(row[THREAD]);
    return { title: titleOf(thread), thread, detail: its.project ? undefined : String(row[PROJECT] ?? ""), says: dollars(numberIn(row, COST)) };
  });
};

const safeguard = (category: string) => {
  const words = category.replace(/_/g, " ");
  return SAFEGUARDS[category] ?? (words ? words[0]!.toUpperCase() + words.slice(1) : "No reason given");
};

const howBlocked = (rows: Row[]) => {
  const count = (outcome: string) => sum(rows.filter((row) => row[BLOCKED] === outcome).map((row) => numberIn(row, COUNT)));
  const [stopped, switched, wentOn] = [count("stopped"), count("switched"), count("went_on")];
  return [stopped && `${grouped(stopped)} stopped`, switched && `${grouped(switched)} went on with another model`, wentOn && `${grouped(wentOn)} went on without a helper`].filter(Boolean).join(", ");
};

const namesOf = (all: string[]) => (all.length > MOST_NAMED ? `${all.slice(0, MOST_NAMED).join(", ")} and ${all.length - MOST_NAMED} more` : all.join(", "));

const whatWasBlocked = async (its: Reads): Promise<View[]> => {
  const [all, hit] = await Promise.all([
    table(its, `has:${TITLE}`, [BLOCKED_FOR, BLOCKED, BLOCKED_ON, COUNT], `-${COUNT}`),
    table(its, `has:${BLOCKED} has:${THREAD}`, [THREAD, TITLE, PROJECT, COUNT], `-${COUNT}`),
  ]);
  const turns = (some: Row[]) => sum(some.map((row) => numberIn(row, COUNT)));
  const most = (some: Row[], by: string, count: number) => {
    const each = new Map<string, Row[]>();
    for (const row of some) each.set(String(row[by] ?? ""), [...(each.get(String(row[by] ?? "")) ?? []), row]);
    return [...each].sort(([, a], [, b]) => turns(b) - turns(a)).slice(0, count);
  };
  const rows = all.filter((row) => row[BLOCKED]);
  if (!rows.length) return [];
  const kinds = most(rows, BLOCKED_FOR, MOST_SAFEGUARDS).map(([category, some]) => {
    const models = [...new Set(some.flatMap((row) => (row[BLOCKED_ON] ? [String(row[BLOCKED_ON])] : [])))];
    return { title: safeguard(category), detail: [namesOf(models), howBlocked(some)].filter(Boolean).join(": "), says: turnsOf(turns(some)) };
  });
  const threads = most(hit, THREAD, MOST_BLOCKED).map(([thread, some]) => {
    const { [TITLE]: title, [PROJECT]: project } = some[0]!;
    return { title: String(title ?? "A thread"), thread, detail: its.project ? undefined : String(project ?? ""), says: turnsOf(turns(some)) };
  });
  const share = (100 * turns(rows)) / turns(all);
  return [
    ui.heading("Blocked by safeguards"),
    ui.quiet(`${grouped(turns(rows))} of ${turnsOf(turns(all))}, ${share < 0.1 ? "under 0.1" : share.toFixed(1)}%.`),
    ui.rows(kinds),
    ...section("Threads blocked most", threads),
  ];
};

const section = (title: string, rows: Parameters<typeof ui.rows>[0]) => (rows.length > 0 ? [ui.heading(title), ui.rows(rows)] : []);

const overTime = async (its: Reads, shown: Shown) => {
  const { range, project } = shown;
  const isSample = range === "sample";
  const from = isSample ? { ...its, start: today() - SAMPLE_DAYS * DAY } : its;
  const [sample, projects, changed, shares, models] = await Promise.all([
    hasASample({ ...its, project: undefined }),
    projectsAtWork(from),
    isSample ? [] : whatChanged(its, shown),
    whereTimeGoes(from),
    modelsAtWork(from),
  ]);
  if (!project && !sample && !shares.length && !models.length) return ui.nothing("Nothing yet", "It counts threads sent since you signed in.");
  const names = [...new Set([...projects.map((row) => String(row[PROJECT])), ...(project ? [project] : [])])].sort();
  const hasSeveral = names.length > 1;
  const [each, failing, blocked, costly] = await Promise.all([hasSeveral && !project ? eachProject(from, projects, range) : [], failMost(from), whatWasBlocked(from), costMost(from)]);
  const inOne = (project?: string): Shown => (project ? { range, project } : { range });
  const during = (range: Range): Shown => ({ ...shown, range });
  const ranges = [
    { label: "Last 30 days", value: during("month") },
    { label: "Last 3 months", value: during("sample") },
  ];
  return ui.column(
    hasSeveral && ui.pick("Project", [{ label: "All projects", value: inOne() }, ...names.map((name) => ({ label: name, value: inOne(name) }))], { chosen: inOne(project) }),
    sample ? ui.pick("Time", ranges, { chosen: during(range), detail: isSample ? "From a sample that Sentry keeps, so these are estimates." : undefined }) : ui.quiet("Last 30 days"),
    !isSample && ui.heading("What changed"),
    ...changed,
    ...section("Projects", each),
    ui.heading("Where the time goes"),
    shares.length > 0 ? ui.shares(shares) : ui.quiet("Nothing."),
    shares.length > 0 && ui.quiet("What ran at once counts for each. Several commands in one call count for the first."),
    ...section("Commands that fail most", failing),
    ...section("Threads that cost most", costly),
    ui.heading("Models on your work"),
    models.length > 0 ? ui.table(["Model", "Turns", "Typical response", "Cost"], models) : ui.quiet("None."),
    ...blocked,
  );
};

const opened = async (its: Reads, { title, detail, trend, since, threads, from }: Opened) => {
  const { heading, asks, by, isMost, least, counts } = threads;
  const rows = await table({ ...its, start: since }, `${asks} has:${THREAD}`, [THREAD, COUNT, by], `-${COUNT}`);
  const enough = rows.filter((row) => numberIn(row, COUNT) >= least);
  const those = (enough.length ? enough : rows).sort((a, b) => (numberIn(b, by) - numberIn(a, by)) * (isMost ? 1 : -1)).slice(0, MOST_THREADS);
  const ids = those.map((row) => String(row[THREAD]));
  const titleOf = await titlesOf(its, ids);
  const says = (row: Row) => {
    const [count, value] = [numberIn(row, COUNT), numberIn(row, by) * (by === TO_START ? SECOND : 1)];
    return `${time(value)}, ${grouped(count)} ${counts}${count === 1 ? "" : "s"}`;
  };
  const list = those.map((row) => {
    const thread = String(row[THREAD]);
    return { title: titleOf(thread), thread, detail: says(row) };
  });
  return ui.under(from, ui.column(ui.rows([{ title, detail, trend }]), ui.heading(heading), list.length > 0 ? ui.rows(list) : ui.quiet("None.")));
};

const page: Page<Shown | Opened, Account> = {
  async render({ account, sends_to, get }, at) {
    if (!account.signed_in) return ui.nothing("Not signed in", "Sign in to Sentry under Settings > Extensions.");
    if (!sends_to) return ui.nothing("Your threads don't go to Sentry", "Pick a project for them under Settings > Extensions.");
    if (!account.user_id) return ui.nothing("Sign in again", "Sentry hasn't said who you are. Sign out and in under Settings > Extensions.");
    const isOpened = at !== undefined && "threads" in at;
    const shown = isOpened ? at.from : (at ?? { range: "month" });
    const its = { get, sent: sends_to.value as Sent, userId: account.user_id, project: shown.project, start: dayAt(0), end: Date.now() };
    const draws = isOpened ? opened(its, at) : overTime(its, shown);
    return draws.catch((error) => orWhyNot(error, (why) => ui.nothing("Nothing to show", why)));
  },
};

const organizationsOf = (get: Account["get"]) =>
  asked(get<Organization[]>("https://sentry.io/api/0/organizations/"), Array.isArray).catch((error) => {
    throw NOT_YOURS.includes(error.status) ? new NothingToShow("Your sign-in can't see your organizations. Sign out and in again.") : error;
  });

const settings: Settings<string | New> = {
  async render({ account, sends_to, get }, at) {
    if (!account.signed_in) {
      return ui.quiet(sends_to ? `Your threads still go to ${sends_to.label}. Sign in to change that.` : "Sign in to choose where your threads are sent.");
    }
    const organizations = await organizationsOf(get).catch((error) => orWhyNot(error, ui.quiet));
    if (!Array.isArray(organizations)) return organizations;
    const sent = sends_to?.value as Sent | undefined;
    const isNew = typeof at === "object";
    const wanted = isNew ? at.creates_in : (at ?? sent?.organization);
    const organization = organizations.find(({ slug }) => slug === wanted) ?? organizations[0];
    if (!organization) return ui.quiet("You're in no organization.");

    const { slug, links } = organization;
    const [projects, teams] = await Promise.all([
      listed(slug, "projects", get<Project[]>(projectsOf(organization))),
      isNew ? listed(slug, "teams", get<Team[]>(teamsOf(organization))) : undefined,
    ]);
    const all = projects.all.map((it): Sent => ({ region: links.regionUrl, organization: slug, project: it.id, slug: it.slug }));
    const now = all.find((it) => it.organization === sent?.organization && it.project === sent?.project);
    const choices: Choice[] = all.map((value) => ({ label: value.slug, value }));
    if (sends_to && !now) choices.unshift(sends_to);
    const create = projects.why ? undefined : { label: "New project for threads", value: { creates_in: slug } };
    const chosen = isNew ? create?.value : (now ?? sends_to?.value);

    const usable = teams?.all.filter(creates).map((it) => it.slug) ?? [];
    const team = usable.length === 1 ? usable[0] : usable.find((it) => isNew && it === at.team);
    const isIn = (team: string): New => ({ creates_in: slug, team });
    const about: Place | undefined = team ? { region: links.regionUrl, organization: slug, team } : undefined;
    const none = isNew ? !usable.length && `No team in ${slug} lets you create projects.` : !all.length && `${slug} has no projects yet.`;
    const why = projects.why || teams?.why || none;
    return ui.column(
      ui.pick("Organization", organizations.map(({ slug }) => ({ label: slug, value: slug })), { chosen: slug }),
      (choices.length > 0 || create) &&
        ui.pick("Project for your threads", choices, { chosen, does: "send", none: "Off", create, detail: isNew || !sends_to ? WHO_READS : undefined }),
      create &&
        usable.length > 0 &&
        ui.pick("Team", usable.map((it) => ({ label: it, value: isIn(it) })), { chosen: team && isIn(team), detail: "It gets the project." }),
      create && about && ui.buttons(ui.button("Create", "create", { about, ask: { label: "Name", initial: "meh-thread-transcripts" } })),
      why && ui.quiet(why),
      (projects.failed || teams?.failed) && ui.buttons(ui.button("Try again", "again")),
    );
  },

  actions: {
    again() {},
    async send({ send_threads_to }, picked?: Choice<Sent>) {
      return send_threads_to(picked && destinationOf(picked.value));
    },
    async create({ post, send_threads_to }, { text: name, about }: Typed<Place>) {
      const { region, organization, team } = about!;
      if (name.length > LONGEST_NAME) throw new Error(`A project's name has ${LONGEST_NAME} characters at most`);
      const slug = slugOf(name);
      if (!/[a-z]/.test(slug)) throw new Error("A project's name needs a letter from a to z");
      const made = await post<Project>(`${region}/api/0/teams/${part(organization)}/${part(team)}/projects/`, {
        name,
        slug,
        platform: "other",
        default_rules: false,
      }).catch((error: Refused) => {
        throw whyNotMade(slug, about!, error);
      });
      await send_threads_to(destinationOf({ region, organization, project: made.id, slug: made.slug })).catch((error: Error) => {
        throw new Error(`${made.slug} was created, but your threads don't go there. ${error.message}`);
      });
    },
  },
};

export default extension({ page, settings });
