import type { Held, ModelChoice, Names, PlanItem, Printed, PullRequest, Sender, Step, StepKind, SubthreadNow, Wait, WakeUp } from "./proto.ts";
import { type ItemOf, type Picture, type PlacedStep, type Stretch, type Turn, isRunning, isTimer, wokenBy } from "./items.ts";
import { PR } from "./pr-status.ts";
import { brief, clockOn, count, duration, spent } from "./time.ts";

export type Part =
  | string
  | { code: string; title?: string; end?: string }
  | { strong: string }
  | { added: number }
  | { removed: number }
  | { said: string };

export const agentName = (names: Names, profile: string) => names.profiles[profile]?.agent ?? "The agent";
export const profileName = (names: Names, profile: string) => names.profiles[profile]?.name ?? "The agent";

const basename = (path: string) => path.replace(/[/\\]+$/, "").split(/[/\\]/).pop() || path;

function file(path: string): Part {
  const address = /^https?:\/\/(?:www\.)?(.+?)\/?$/i.exec(path);
  const name = address ? short(address[1]!) : basename(path);
  return name === path ? { code: name } : { code: name, title: path };
}

function short(command: string): string {
  const line = command.trim().split("\n")[0]!;
  return line.length > 80 || line !== command.trim() ? `${line.slice(0, 80).trimEnd()}…` : line;
}

function command(text: string, isBrief = false): Part {
  const code = isBrief ? program(text) : short(text);
  return code === text ? { code } : { code, title: text };
}

const BEFORE_THE_PROGRAM = /^(?:cd\s+\S+\s*(?:&&|;)\s*|env\s+(?:-u\s+\S+\s+)*|[A-Za-z_]\w*=\S*\s+)+/;
const AFTER_ITS_NAME = /\s+-{1,2}[A-Za-z0-9]|\s*(?:[&|;<>]|\d>)/;
const AND_ANOTHER = /&&|[|;\n]/;

function program(text: string): string {
  const line = short(text);
  const from = text.trim().replace(BEFORE_THE_PROGRAM, "");
  const name = short(from.split(AFTER_ITS_NAME)[0]!.trim());
  if (!name) return line;
  return AND_ANOTHER.test(from) && !name.endsWith("…") ? `${name}…` : name;
}

const VERBS: Record<StepKind, [now: string, past: string]> = {
  read: ["reading", "read"],
  search: ["searching", "searched"],
  edit: ["editing", "edited"],
  run: ["running", "ran"],
  other: ["using", "used"],
};

const DOING: Record<StepKind, string> = {
  read: "reading a file",
  search: "searching",
  edit: "editing a file",
  run: "running a command",
  other: "using a tool",
};

export function stepsSentence(steps: PlacedStep[], helper: string | null): Part[] {
  const running = steps.filter(isRunning);
  const settled = steps.filter((step) => !isRunning(step));
  if (helper && !steps.length) return ["A helper, ", { said: helper }, "."];
  const parts = listed([...clauses(settled, 1, true), ...clauses(running, 0, true)]);
  const end = ending(steps).filter(Boolean);
  const all = end.length ? [...ended(parts), ...end] : parts;
  if (helper) all.unshift("A helper, ", { said: helper }, ", ");
  return capitalised(all);
}

function ended(parts: Part[]): Part[] {
  const last = parts.at(-1);
  if (typeof last !== "object" || !("code" in last)) return [...parts, "."];
  return last.code.endsWith("…") ? parts : [...parts.slice(0, -1), { ...last, end: "." }];
}

export function worked(stretch: Stretch, { workingSince }: Turn, now: number): string {
  const { settled, workedMs } = stretch;
  const isGoing = !settled && workingSince !== null;
  const time = Math.max(0, workedMs + (isGoing ? now - workingSince : 0));
  return isGoing ? `Working for ${spent(time)}` : `Worked for ${time < 1000 ? "less than 1s" : spent(time)}`;
}

export type Made = { said: Part[]; opens: "changes" | "pr"; about: string; verb?: string };

export function made(turn: Turn): Made[] {
  const files = [...turn.files.entries()].filter(([, { added, removed }]) => added || removed);
  const { card, passedPrOn } = turn;
  const pr = card ? null : turn.pr;
  return [
    ...(files.length ? [{ said: [files.length === 1 ? file(files[0]![0]) : count(files.length, "file"), ...lines(files.map(([, change]) => change))], opens: "changes" as const, about: "Open everything that changed", verb: "Open changes" }] : []),
    ...(pr ? [{ said: [passedPrOn ? `#${pr.number}` : `#${pr.number}, ${prStatus(pr)}`], opens: "pr" as const, about: pr.url }] : []),
  ];
}

export function repository(url: string): string {
  return /^https?:\/\/[^/]+\/([^/]+\/[^/]+)\/pull\//.exec(url)?.[1] ?? "";
}

export function nothingForYou(turn: Turn): string {
  const news = wokenBy(turn);
  const said = news?.is === "pr" ? news.note || pullRequest(news.pr) : news?.text ?? "";
  if (!said) return "Nothing needed you.";
  const since = turn.sinceLastMs ?? 0;
  if (since < 60_000 || isTimer(news)) return `${said} Nothing needed you.`;
  const lower = /^[A-Z][a-z]/.test(said) ? said.charAt(0).toLowerCase() + said.slice(1) : said;
  return `${initial(duration(since))} later: ${lower} Nothing needed you.`;
}

function clauses(steps: Step[], tense: 0 | 1, isBrief = false): Part[][] {
  const out: Part[][] = [];
  let files = false;
  for (const action of new Set(steps.map((step) => step.action))) {
    const same = steps.filter((step) => step.action === action);
    if (!same.length) continue;
    const said = objects(action, same, isBrief);
    const counts = typeof said[0] === "string" && said[0].endsWith(" files");
    if (counts && files) said[0] = (said[0] as string).replace(" files", "");
    files = counts;
    out.push([`${VERBS[action][tense]} `, ...said]);
  }
  return out;
}

const listed = (all: Part[][]): Part[] => all.flatMap((clause, i) => (i ? [", ", ...clause] : clause));

function objects(action: StepKind, steps: Step[], isBrief: boolean): Part[] {
  const subjects = [...new Set(steps.map((step) => step.subject))];
  const only = subjects.length === 1 ? subjects[0]! : null;
  switch (action) {
    case "read": {
      const paths = new Set(subjects.flatMap((subject) => subject.split(", ")));
      return [paths.size === 1 ? file(only!) : count(paths.size, "file")];
    }
    case "search":
      return only ? ["for ", command(only)] : [count(steps.length, "time")];
    case "edit": {
      const files = steps.flatMap((step) => step.files ?? []);
      const paths = new Set(files.map((file) => file.path));
      const target = paths.size ? [...paths] : subjects;
      return [target.length === 1 ? file(target[0]!) : count(target.length, "file")];
    }
    case "run":
      return steps.length === 1 && only ? [command(only, isBrief)] : [count(steps.length, "command")];
    case "other": {
      if (steps.length === 1) return [tool(only!)];
      const servers = new Set(subjects.map((subject) => server(subject) ?? subject));
      return [servers.size === 1 ? `${tool(only ?? subjects[0]!, true) as string} ${count(steps.length, "time")}` : count(steps.length, "tool")];
    }
  }
}

export function lines(files: { added: number; removed: number }[]): Part[] {
  const added = files.reduce((sum, file) => sum + file.added, 0);
  const removed = files.reduce((sum, file) => sum + file.removed, 0);
  return [...(added ? [" ", { added }] : []), ...(removed ? [" ", { removed }] : [])];
}

const plain = (name: string) => name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/[-_]+/g, " ").trim().toLowerCase();
export const initial = (name: string) => name.charAt(0).toUpperCase() + name.slice(1);
const KNOWN: Record<string, string> = { github: "GitHub", gitlab: "GitLab" };

function server(subject: string): string | null {
  const dot = subject.indexOf(".");
  if (dot <= 0 || /\s/.test(subject)) return null;
  const name = subject.slice(0, dot);
  return KNOWN[name.toLowerCase()] ?? initial(name.replace(/[-_]+/g, " ").trim());
}

function tool(subject: string, bare = false): Part {
  if (!subject) return "a tool";
  const from = server(subject);
  if (from) return from;
  if (!/\s/.test(subject)) return initial(plain(subject));
  return bare ? `“${short(subject)}”` : { said: `“${short(subject)}”` };
}

export function exitCode(step: Step): number | null {
  return step.brief?.exit_code ?? null;
}

export const withCode = (code: number) => `exit code\u00a0${code}`;

function failure(step: Step): string {
  const code = exitCode(step);
  return code === null ? "It failed." : `It ended with ${withCode(code)}.`;
}

function ending(steps: PlacedStep[]): Part[] {
  const codes = steps.flatMap((step) => exitCode(step) ?? []);
  const failed = steps.filter((step) => step.status === "failed").length - codes.length;
  const cut = steps.filter((step) => step.cutOff).length;
  const last = steps.findLast((step) => step.action === "run");
  const tests = last ? testResult(last) : null;
  if (tests) return [` ${tests}`];
  if (steps.length === 1) return failed || codes.length ? [` ${failure(steps[0]!)}`] : cut ? [" It didn't finish."] : [];
  const ended = codes.length > 1 ? `${codes.length} commands ended with an exit code.` : `1 command ended with ${withCode(codes[0]!)}.`;
  return [codes.length ? ` ${ended}` : "", failed ? ` ${count(failed, "step")} failed.` : "", cut ? ` ${count(cut, "step")} didn't finish.` : ""];
}

export function output(step: Step): string {
  return (step.result ?? []).flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n");
}

export function missing(step: Step): string | null {
  const { is_gone: isGone, is_cut: isCut } = step.brief ?? {};
  const printed = step.result?.some((block) => block.type === "text" || block.type === "structured");
  if (isGone && isCut) return printed ? "The rest and its output were cleared" : "The rest was cleared";
  if (isGone) return "Output cleared";
  const isOver = step.action === "run" && step.status !== "running";
  return isOver && !withoutColours(output(step)).trim() && !step.result?.some((block) => block.type !== "text") ? "No output" : null;
}

export function testResult(step: Step): string | null {
  const { passed = 0, failed = 0 } = step.brief?.tests ?? {};
  if (failed) return `${failed} of ${count(passed + failed, "test")} failed.`;
  if (passed) return passed === 1 ? "The test passes." : `All ${passed} tests pass.`;
  return null;
}

type SomeStep = Step & { cutOff?: boolean };

const endOf = (step: SomeStep): string => testResult(step) ?? (step.status === "failed" ? failure(step) : step.cutOff ? "It didn't finish." : "");

export function stepCells(step: SomeStep): { verb: string; what: Part[]; end: string } {
  const { action, subject } = step;
  const what = action === "search" ? [command(subject)] : action === "other" ? [usedTool(subject) ?? tool(subject)] : objects(action, [step], false);
  return { verb: initial(VERBS[action][isRunning(step) ? 0 : 1]), what, end: endOf(step) };
}

export function stepLine(step: SomeStep): Part[] {
  const said = named(step, isRunning(step) ? 0 : 1);
  const end = endOf(step);
  return capitalised(end ? [...ended(said), ` ${end}`] : said);
}

function usedTool(subject: string): string | null {
  const from = server(subject);
  return from && `${from}: ${plain(subject.slice(subject.indexOf(".") + 1))}`;
}

function named(step: Step, tense: 0 | 1): Part[] {
  if (step.action !== "other") return clauses([step], tense)[0]!;
  const used = usedTool(step.subject);
  if (used) return [used];
  const said = tool(step.subject);
  return typeof said === "string" ? [`${VERBS.other[tense]} `, said] : [{ said: short(step.subject) }];
}

export function source(by: Step | string): Part | null {
  if (typeof by === "string") return !by || by === "show" ? null : tool(by);
  if (by.action === "other") return tool(by.subject);
  if (by.action !== "read") return command(by.subject);
  const path = by.subject.replace(/^.+(?=(?:[/\\][^/\\]+){2}$)/, (start) => (start.length > 20 ? "…" : start));
  return path === by.subject ? { code: path } : { code: path, title: by.subject };
}

export const address = (url: string): string => url.replace(/^https?:\/\//, "").replace(/\/+$/, "");

export function madeBy(by: Step | string): Part[] {
  const from = source(by);
  return from ? ["From ", from] : [];
}

const isScreenshot = ({ by, block }: Picture) =>
  by === "preview" || /screen ?shot/i.test(plain(`${typeof by === "string" ? by : by.subject} ${("name" in block && block.name) || ""}`));

export function gallery(pictures: Picture[]): Part[] {
  const same = new Map<string, { noun: string; from: Part | null; count: number }>();
  for (const picture of pictures) {
    const { by } = picture;
    const noun = isScreenshot(picture) ? "screenshot" : "image";
    const from = typeof by !== "string" && by.action === "read" && pictures.length > 1 ? null : source(by);
    const key = `${noun} ${JSON.stringify(from)}`;
    const known = same.get(key);
    if (known) known.count++;
    else same.set(key, { noun, from, count: 1 });
  }
  const all = [...same.values()];
  if (all.every(({ from }) => !from)) return [];
  return listed(all.map(({ noun, from, count: n }) => [count(n, noun), ...(from ? [" from ", from] : [])]));
}

export function pictures(all: Picture[], name: string): string {
  const isSent = all.some(({ by }) => by === "");
  if (all.length === 1 && !isSent && name) return name;
  const isEach = !isSent && all.every(isScreenshot);
  if (all.length > 1) return count(all.length, isEach ? "screenshot" : "image");
  return isEach ? "Screenshot" : "Image";
}

export const unanswered = (question: string, agent: string): Part[] => [`${agent} asked, “`, { said: question }, "” It stopped before you answered."];

export const withdrawn = (question: string, agent: string): Part[] => [`${agent} asked, “`, { said: asks(question) }, "” before it read your message."];

export const dismissed = (question: string): Part[] => ["You dismissed “", { said: asks(question) }, "”"];

export const wholeQuestion = ({ question, choices }: ItemOf<"question">) => [question, choices.map((choice, i) => `${i + 1}. ${choice}`).join("\n")].filter(Boolean).join("\n\n");

export function secret({ name, state }: ItemOf<"secret">, agent: string): Part[] {
  const who = agent === "The agent" ? "the agent" : agent;
  switch (state) {
    case "given":
      return [`You gave ${who} `, { code: name }];
    case "declined":
      return [`You didn't give ${who} `, { code: name }];
    case "withdrawn":
      return [`${agent} asked for `, { code: name }, " before it read your message"];
    default:
      return [`${agent} asked for `, { code: name }, ", and you didn't give it"];
  }
}

export function whereaboutsOf({ state, device, toldAt, until, gone }: ItemOf<"secret">, where: string, from: string | undefined, isKept: boolean, time: (at: number) => string): string {
  if (device === null) return "";
  const told = `${time(toldAt)}${from ? `, from ${from}` : ""}.`;
  if (state !== "given") return `Answered at ${told}`;
  const over = { archived: "Deleted when this thread was archived.", replaced: "Replaced by the one you gave later." };
  const kept = isKept ? `${where[0]!.toUpperCase()}${where.slice(1)} until ${time(until!)}, or until this thread is archived.` : gone ? over[gone] : `Expired at ${time(until!)}.`;
  return `${kept} Given at ${told}`;
}

type Paused = Omit<ItemOf<"pause">, "is" | "key" | "rev" | "workedMs">;

export function paused(pause: Paused, profile: string, now: number, hasKey = false): string {
  if (pause.signIn && !pause.over) return `${pause.signIn}, and it carries on.`;
  const next = pause.resumed !== null ? `It picked up again at ${clockOn(pause.resumed, now)}.` : pause.over ? "" : picksUp(pause, now);
  return [whyPaused(pause, profile, now, hasKey), next].filter(Boolean).join(" ");
}

function whyPaused({ signIn, cutOff, window, at }: Paused, profile: string, now: number, hasKey: boolean): string {
  if (signIn) return `${profile}'s ${hasKey ? "key" : "sign-in"} stopped working.`;
  if (cutOff) return `${cutOff === "agent" ? "The agent stopped unexpectedly at" : "meh restarted while this was running, at"} ${clockOn(at, now)}.`;
  return `${profile} hit ${window ? `its ${window} limit` : "its limit"}, so the thread paused at ${clockOn(at, now)}.`;
}

function picksUp({ auto, tries, cutOff, until }: Paused, now: number): string {
  if (!auto) return "It won't pick up until you send something.";
  if (tries) return `OpenAI doesn't say when it resets, so meh tries again at ${clockOn(until, now)}, or when you send something.`;
  return cutOff ? "It'll pick up on its own." : `It'll pick up on its own at ${clockOn(until, now)}.`;
}

export interface Mood {
  trouble: string;
  isAway: boolean;
}

export function status({ state, workingSince, items }: Turn, { trouble, isAway }: Mood, running?: Step, helper: string | null = null): string {
  if (state === "paused") return "Starting again.";
  if (workingSince === null) return "Waiting for your answer.";
  if (isAway) return "Offline.";
  if (trouble) return trouble;
  if (running) return `${initial(`${helper ? "a helper is " : ""}${DOING[running.action]}`)}.`;
  const last = items.at(-1);
  return last?.is === "said" && last.live ? "Writing." : "Thinking.";
}

const BETWEEN_SENTENCES = /(?<!\b(?:vs|cf|e\.g|i\.e)\.)(?<=[.?!][)"”*_`]*)\s+/;
const ENDS_IN_A_QUESTION = /\?[)"”*_`]*$/;
const LONGEST_HEADLINE = 160;

export type Span = { from: number; to: number; next: number };

export function isShort(paragraph: string): boolean {
  return paragraph.trim().length <= LONGEST_HEADLINE;
}

export function headline(paragraph: string): Span | null {
  const said = paragraph.trimEnd();
  const all = sentences(said);
  const last = all.findLastIndex(({ from, to }) => ENDS_IN_A_QUESTION.test(said.slice(from, to)));
  if (last < 0) return null;
  const { to, next } = all[last]!;
  let first = last;
  const goesWithIt = ({ from, to: end }: Span) => to - from <= LONGEST_HEADLINE && ENDS_IN_A_QUESTION.test(said.slice(from, end));
  while (first > 0 && goesWithIt(all[first - 1]!)) first--;
  const { from } = all[first]!;
  return to - from <= LONGEST_HEADLINE ? { from, to, next } : null;
}

function sentences(said: string): Span[] {
  const spans: Span[] = [];
  let from = 0;
  for (const { index, 0: space } of said.matchAll(new RegExp(BETWEEN_SENTENCES, "g"))) {
    spans.push({ from, to: index, next: index + space.length });
    from = index + space.length;
  }
  return [...spans, { from, to: said.length, next: said.length }];
}

export function asks(question: string): string {
  const all = question.split(/\n+/).flatMap((line) => line.split(BETWEEN_SENTENCES)).map((one) => one.replace(/^\s*(?:[#>*-]+|\d+\.)\s+/, "").trim()).filter(Boolean);
  return all.findLast((one) => ENDS_IN_A_QUESTION.test(one)) ?? all[0] ?? "";
}

export function introduction({ title }: Sender): string {
  return `From the thread "${title}", not the person:\n\n`;
}

const MOST_QUOTED = 120;

export function quoted(message: string): string {
  const line = message.split("\n").map((one) => one.trim()).find(Boolean) ?? "";
  if (line.length <= MOST_QUOTED) return `“${line}”`;
  return `“${line.slice(0, MOST_QUOTED).replace(/\s+\S*$/, "")}…”`;
}

export function waiting(wait: Wait, now: number): string {
  return `Waiting for ${wait.text}, until ${clockOn(wait.until_ms, now)}.`;
}

export function goesOn({ text, at_ms }: WakeUp, now: number): string {
  const when = at_ms === undefined ? "later" : `at ${clockOn(at_ms, now)}`;
  return `Carries on ${when}${text ? `: ${text}` : "."}`;
}

export function held(held: Held): { what: string; next: string } {
  switch (held.by) {
    case "agent_off":
      return { what: held.words, next: "" };
    case "away":
      return { what: `${held.device} is offline`, next: "This starts when it's back." };
    case "limit":
      return { what: `${held.device} is at its limit of ${count(held.most, "agent")}`, next: turnInLine(held.ahead) };
  }
}

function turnInLine(ahead: number): string {
  return ahead ? `This starts after ${count(ahead, "other thread")}.` : "This starts next.";
}

export function withoutColours(output: string): string {
  return output.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "");
}

export function nextInPlan(items: PlanItem[], most: number): PlanItem[] {
  const are = (status: PlanItem["status"]) => items.filter((item) => item.status === status);
  const near = [...are("doing"), ...are("pending"), ...are("done").reverse()].slice(0, most);
  return items.filter((item) => near.includes(item));
}

export function restOfPlan(items: PlanItem[], shown: PlanItem[]): string {
  const rest = items.filter((item) => !shown.includes(item));
  const done = rest.filter(({ status }) => status === "done").length;
  return [done && `${done} done`, rest.length - done && `${rest.length - done} more`].filter(Boolean).join(", ");
}

export const running = (ms: number) => (ms >= 60_000 ? brief(ms) : "");

export const took = (ms: number | null) => (ms === null ? "" : running(ms) || spent(ms));

export function beside(now: SubthreadNow | null, time: string): string {
  return [now?.pr?.words, time].filter(Boolean).join(", ");
}

export const isSilent = (printed: Printed | null, now: number) => now >= (printed?.silent_from_ms ?? Infinity);

export function latest(printed: Printed | null, now: number): string | null {
  return isSilent(printed, now) ? `No output for ${brief(now - printed!.last_ms!)}` : (printed?.line ?? null);
}

const ago = (what: string, at: number, now: number) => (now - at < 60_000 ? `Last ${what} just now` : `Last ${what} ${duration(now - at)} ago`);

export function lastOutput(printed: Printed | null, now: number): string {
  const at = printed?.last_ms ?? null;
  return at === null ? "No output yet" : ago("output", at, now);
}

export function lastStep(steps: readonly PlacedStep[], now: number): string {
  const times = steps.flatMap(({ began, took }) => (began === null ? [] : [began + (took ?? 0)]));
  return times.length ? ago("step", Math.max(...times), now) : "Working";
}

export function bytes(count: number): string {
  let [size, unit] = [count, "bytes"];
  for (const next of ["KB", "MB", "GB", "TB"]) {
    if (size < 1000) break;
    [size, unit] = [size / 1000, next];
  }
  return `${size.toFixed(size < 10 && unit !== "bytes" ? 1 : 0)} ${unit}`;
}

export function modelName(id: string, profile: string, names: Names): string {
  const named = names.models[profile]?.[id];
  if (named) return named;
  if (!id || id === "default") return "Default model";
  return /^\p{L}+$/u.test(id) ? id[0]!.toUpperCase() + id.slice(1) : id;
}

function effortName(effort: string): string {
  return effort === "xhigh" ? "extra high" : effort.replaceAll("_", " ").toLowerCase();
}

export function modelChanged(choice: ModelChoice, profile: string, names: Names): string {
  const effort = choice.effort ? `, ${effortName(choice.effort)} effort` : "";
  return `Switched to ${modelName(choice.model, profile, names)}${effort}.`;
}

export function prStatus(pr: Pick<PullRequest, "state" | "status">): string {
  const said = PR[pr.status].says;
  const isDraftToo = pr.state === "draft" && pr.status !== "draft";
  return `${isDraftToo ? "draft, " : ""}${said.charAt(0).toLowerCase()}${said.slice(1)}`;
}

export function pullRequest(pr: PullRequest): string {
  return `Pull request #${pr.number}, ${prStatus(pr)}.`;
}

function capitalised(parts: Part[]): Part[] {
  const [first, ...rest] = parts;
  return typeof first === "string" ? [initial(first), ...rest] : parts;
}
