import type { Absent, AgentActivity, Goal, Held, ModelChoice, Names, PlanItem, Printed, PullRequest, Sender, Sending, Step, StepKind, SubthreadNow, WaitingItem } from "./proto.ts";
import { type ItemOf, type Picture, type PlacedStep, type Stretch, type Turn, isRunning, isTimer, withItsOwn, wokenBy } from "./items.ts";
import { PR } from "./pr-status.ts";
import { brief, clockOn, count, duration, spent } from "./time.ts";

export type Part =
  | string
  | { code: string; title?: string; end?: string; isTyped?: true }
  | { added: number }
  | { removed: number }
  | { said: string; isTyped?: true };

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

const BEFORE_THE_PROGRAM = /^(?:cd\s+\S+\s*(?:&&|;)\s*|env\s+(?:-u\s+\S+\s+)*|[A-Za-z_]\w*=[^\s$"'`(]*\s+)+/;

function command(text: string): Part {
  const code = short(text.trim().replace(BEFORE_THE_PROGRAM, "") || text);
  return code === text ? { code, isTyped: true } : { code, title: text, isTyped: true };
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

export const isOutsidePath = (path: string) => /^(?:\/|~(?:\/|\\|$)|\.\.(?:\/|\\|$)|[A-Za-z]:[\\/]|\\\\)/.test(path);

export type Line =
  | { said: Part[]; opens: "changes"; about: string; verb?: string }
  | { said: Part[]; opens: "file"; path: string; about: string; verb?: string }
  | { said: Part[]; opens: "pr"; about: string; verb?: string };

export function made(turn: Turn): Line[] {
  const files = [...turn.files.entries()].filter(([, { added, removed }]) => added || removed);
  const inside = files.filter(([path]) => !isOutsidePath(path));
  const outside = files.filter(([path]) => isOutsidePath(path));
  const { card, passedPrOn } = turn;
  const pr = card ? null : turn.pr;
  return [
    ...(inside.length ? [{ said: [inside.length === 1 ? file(inside[0]![0]) : count(inside.length, "file"), ...lines(inside.map(([, change]) => change))], opens: "changes" as const, about: "Open everything that changed", verb: "Open changes" }] : []),
    ...outside.map(([path, change]) => ({ said: [file(path), ...lines([change])], opens: "file" as const, path, about: path, verb: "Open file" })),
    ...(pr ? [{ said: [passedPrOn ? `#${pr.number}` : `#${pr.number}, ${prStatus(pr)}`], opens: "pr" as const, about: pr.url }] : []),
  ];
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

function objects({ action, subject, files }: Step): Part[] {
  switch (action) {
    case "read": {
      const paths = new Set(subject.split(", "));
      return [paths.size === 1 ? file(subject) : count(paths.size, "file")];
    }
    case "edit": {
      const paths = new Set(files?.map(({ path }) => path));
      return [paths.size > 1 ? count(paths.size, "file") : file([...paths][0] ?? subject)];
    }
    case "search":
    case "run":
      return [command(subject)];
    case "other":
      return [usedTool(subject) ?? tool(subject)];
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

function tool(subject: string): Part {
  if (!subject) return "a tool";
  const from = server(subject);
  if (from) return from;
  return /\s/.test(subject) ? { said: `“${short(subject)}”` } : initial(plain(subject));
}

export function exitCode(step: Step): number | null {
  return step.brief?.exit_code ?? null;
}

export const withCode = (code: number) => `exit code\u00a0${code}`;

function failure(step: Step): string {
  const code = exitCode(step);
  return code === null ? "It failed." : `It ended with ${withCode(code)}.`;
}

export function output(step: Step): string {
  return (step.result ?? []).flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n");
}

export function missing(step: Step): string | null {
  const { is_gone: isGone, is_cut: isCut } = step.brief ?? {};
  const printed = step.result?.some((block) => block.type === "text" || block.type === "structured");
  if (isGone && isCut) return printed ? "The rest and its output expired" : "The rest expired";
  if (isGone) return "Output expired";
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

function endOfHelper({ its }: PlacedStep): string {
  const all = withItsOwn(its);
  const failed = all.filter(({ status }) => status === "failed").length;
  return failed ? `${failed} of ${count(all.length, "step")} failed.` : "";
}

export function stepCells(step: SomeStep): { verb: string; what: Part[]; end: string } {
  return { verb: initial(VERBS[step.action][isRunning(step) ? 0 : 1]), what: objects(step), end: endOf(step) };
}

export function stepParts(step: PlacedStep): { what: Part[]; end: string } {
  if (!step.its.length) return { what: named(step), end: endOf(step) };
  return { what: step.subject ? ["Helper: ", { said: short(step.subject) }] : ["Helper"], end: endOf(step) || endOfHelper(step) };
}

export function stepLine(step: PlacedStep): Part[] {
  const { what, end } = stepParts(step);
  return end ? [...ended(what), ` ${end}`] : what;
}

export function agentActivity({ kind, subject }: AgentActivity): Part[] {
  return subject ? named({ id: "", action: kind, subject, status: "running" }) : [initial(DOING[kind])];
}

function usedTool(subject: string): string | null {
  const from = server(subject);
  return from && `${from}: ${plain(subject.slice(subject.indexOf(".") + 1))}`;
}

const isProse = (text: string) => /\s/.test(text) && !/[\\|()[\]{}^$*+]/.test(text);

function named(step: SomeStep): Part[] {
  const { action, subject, about, files = [] } = step;
  const verb = initial(VERBS[action][isRunning(step) ? 0 : 1]);
  switch (action) {
    case "run":
      return about?.trim() ? [{ said: short(about) }] : [`${verb} `, ...objects(step)];
    case "search":
      return isProse(subject) ? [`${verb} for `, { said: `“${short(subject)}”`, isTyped: true }] : [`${verb} for `, ...objects(step)];
    case "edit":
      return [`${verb} `, ...objects(step), ...lines(files)];
    case "other": {
      const used = usedTool(subject);
      if (used) return [{ said: used }];
      return /\s/.test(subject) ? [{ said: short(subject) }] : [`${verb} `, ...objects(step)];
    }
    default:
      return [`${verb} `, ...objects(step)];
  }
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

const listed = (all: Part[][]): Part[] => all.flatMap((clause, i) => (i ? [", ", ...clause] : clause));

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
  const kept = isKept ? `${initial(where)} until ${time(until!)}, or until this thread is archived.` : gone ? over[gone] : `Expired at ${time(until!)}.`;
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
  thought?: string;
  isAway: boolean;
  cutOff: string | null;
}

function singleFile(step: Step): Part | null {
  if (step.action !== "read" && step.action !== "edit") return null;
  const path = step.action === "edit"
    ? step.files?.length === 1 ? step.files[0]!.path : !step.files?.length ? step.subject : ""
    : step.subject;
  const trimmed = path.trim();
  if (!trimmed || trimmed.includes(", ") || /^https?:\/\//i.test(trimmed)) return null;
  return file(trimmed);
}

export function statusParts({ state, workingSince, items }: Turn, { trouble, isAway, cutOff }: Mood, running?: Step, isHelper = false, count = 1): Part[] {
  if (state === "paused") return ["Starting again."];
  if (workingSince === null) return ["Waiting for your answer."];
  if (cutOff) return [`${cutOff}.`];
  if (isAway) return ["Offline."];
  if (trouble) return [trouble];
  if (running) {
    const target = !isHelper && count === 1 ? singleFile(running) : null;
    if (target) return ended([`${initial(VERBS[running.action][0])} `, target]);
    return [`${initial(`${isHelper ? "a helper is " : ""}${DOING[running.action]}`)}.`];
  }
  const last = items.at(-1);
  if (last?.is === "said" && last.live) return ["Writing."];
  return ["Thinking."];
}

export function status(turn: Turn, mood: Mood, running?: Step, isHelper = false, count = 1): string {
  return statusParts(turn, mood, running, isHelper, count).map((part) => (typeof part === "string" ? part : "code" in part ? `${part.code}${part.end ?? ""}` : "said" in part ? part.said : "")).join("");
}

export function inlineStatusParts(turn: Turn, mood: Mood, running?: Step, isHelper = false, count = 1): Part[] {
  if (running) {
    const target = !isHelper && count === 1 ? singleFile(running) : null;
    if (target) return [`${initial(VERBS[running.action][0])} `, target];
    return [initial(`${isHelper ? "a helper is " : ""}${DOING[running.action]}`)];
  }
  const last = turn.items.at(-1);
  if (last?.is === "said" && last.live) return ["Writing"];
  return liveThought(turn, mood) ? [] : ["Thinking"];
}

export function liveThought({ state, workingSince, items }: Turn, { trouble, thought, isAway, cutOff }: Mood): string {
  if (state === "paused" || workingSince === null || cutOff || isAway || trouble) return "";
  const last = items.at(-1);
  if (last?.is === "said" && last.live) return "";
  return thought?.trim() ?? "";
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

export function introduction({ title }: Sender, text: string): string {
  const from = `From the thread "${title}"`;
  const here = `${from}, not the person:\n\n`;
  if (text.startsWith(here)) return here;
  return text.startsWith(`${from} in `) ? text.slice(0, text.indexOf("\n\n") + 2) : "";
}

const MOST_QUOTED = 120;

export function quoted(message: string): string {
  const line = message.split("\n").map((one) => one.trim()).find(Boolean) ?? "";
  if (line.length <= MOST_QUOTED) return `“${line}”`;
  return `“${line.slice(0, MOST_QUOTED).replace(/\s+\S*$/, "")}…”`;
}

export function waitingTime(item: WaitingItem, now: number): string {
  if (!item.show_time || item.at_ms === undefined) return "";
  const at = clockOn(item.at_ms, now);
  return item.is_timer ? at : `until ${at}`;
}

export function waitingTooltip(item: WaitingItem, now: number): string {
  if (item.show_time || item.at_ms === undefined) return "";
  return `Until ${clockOn(item.at_ms, now)}`;
}

export function waitingLine(item: WaitingItem, now: number): { before: string; link: string | null; after: string } {
  if (item.is_timer) {
    if (item.at_ms !== undefined) {
      const at = clockOn(item.at_ms, now);
      return { before: item.text ? `At ${at}: ${item.text}.` : `Carries on at ${at}.`, link: null, after: "" };
    }
    return { before: item.text ? `Carries on later: ${item.text}.` : "Carries on later.", link: null, after: "" };
  }
  const until = item.show_time && item.at_ms !== undefined ? `, until ${clockOn(item.at_ms, now)}.` : ".";
  if (!item.target) return { before: `Waiting for ${item.text}${until}`, link: null, after: "" };
  if (item.target.is === "thread" && item.text === `"${item.label}"`) {
    return { before: 'Waiting for "', link: item.label, after: `"${until}` };
  }
  return { before: "Waiting for ", link: item.text, after: until };
}

export function waitingSummary(total: number): string {
  return `Waiting on ${total} things`;
}

export function setAgo({ since_ms, turns }: Pick<Goal, "since_ms" | "turns">, now: number): string {
  const set = `Set ${duration(now - since_ms)} ago.`;
  return turns ? `${set} ${count(turns, "turn")} so far` : set;
}

const GOAL = /^\s*\/goal\s+(?!(?:clear|stop|off|reset|none|cancel|pause|resume)\s*$)(?=\S)/i;

export const setsGoal = (text: string) => GOAL.test(text);

export const withoutCommand = (text: string) => text.replace(GOAL, "");

export const waitingFor = (name: string) => `Waiting for ${name}`;

export interface Reason {
  who: string;
  what: string;
  next: string;
  isTrying?: boolean;
}

export function whyNotGoing(absent: Absent | null, silent: string | null, going: readonly Pick<Sending, "is_only_here">[], now: number): Reason | null {
  if (!absent) return silent === null ? null : { who: silent, what: `${silent} isn't answering`, next: "Still trying. Your message is saved.", isTrying: true };
  const { name, why, since_ms: since } = absent;
  const here = going.filter((message) => message.is_only_here).length;
  const goes = going.length === 0 ? "What you send goes out" : going.length === 1 ? "This goes out" : "These go out";
  const canClose = going.length && !here ? " You can close the app." : "";
  switch (why) {
    case "cant_reach_gateway":
      if (!here) return null;
      return { who: name, what: `Can't reach ${name}`, next: here === 1 ? "Your message is only on this device until you're connected." : "Your messages are only on this device until you're connected." };
    case "offline":
      return { who: name, what: since === null ? `${name} is offline` : `${name} has been offline since ${clockOn(since, now)}`, next: `${goes} when it's back.${canClose}` };
    case "updating":
      return { who: name, what: `${name} is updating`, next: `${goes} once it's done.${canClose}` };
    case "suspended":
      return { who: name, what: `${name} is blocked`, next: `${goes} once you unblock it.${canClose}` };
  }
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
  if (!printed) return "";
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
  return /^\p{L}+$/u.test(id) ? initial(id) : id;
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

const MAX_TAB_LABEL = 28;
const MAX_DISAMBIGUATED_LABEL = 36;

function clipLabel(text: string, max: number): string {
  const trimmed = text.trim();
  if (trimmed.length <= max) return trimmed;
  return `${trimmed.slice(0, max - 1).trimEnd()}…`;
}

function shortWidgetTitle(title?: string): string {
  const trimmed = (title ?? "").trim();
  if (!trimmed) return "Widget";
  const sep = trimmed.indexOf(" · ");
  return clipLabel(sep > 0 ? trimmed.slice(0, sep) : trimmed, MAX_TAB_LABEL);
}

export function widgetTabLabels(entries: readonly { widget: { title?: string } }[]): string[] {
  const shorts = entries.map(({ widget }) => shortWidgetTitle(widget.title));
  const counts = new Map<string, number>();
  for (const label of shorts) counts.set(label, (counts.get(label) ?? 0) + 1);
  const refined = entries.map(({ widget }, i) => {
    const short = shorts[i]!;
    if ((counts.get(short) ?? 0) <= 1) return short;
    const full = (widget.title ?? "").trim();
    return full ? clipLabel(full, MAX_DISAMBIGUATED_LABEL) : short;
  });
  const refinedCounts = new Map<string, number>();
  for (const label of refined) refinedCounts.set(label, (refinedCounts.get(label) ?? 0) + 1);
  const seen = new Map<string, number>();
  return refined.map((label) => {
    if ((refinedCounts.get(label) ?? 0) <= 1) return label;
    const next = (seen.get(label) ?? 0) + 1;
    seen.set(label, next);
    return `${label} (${next})`;
  });
}
