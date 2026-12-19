import type { Held, ModelChoice, Names, Pause, PullRequest, Sender, Step, StepKind, Summary, Wait, WakeUp } from "./proto.ts";
import { type ItemOf, type Picture, type PlacedStep, type Stretch, type Subthread, type Turn, canFold, elapsed, isRunning, stateOf } from "./items.ts";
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

function command(text: string): Part {
  const code = short(text);
  return code === text ? { code } : { code, title: text };
}

const VERBS: Record<StepKind, [now: string, past: string]> = {
  read: ["reading", "read"],
  search: ["searching", "searched"],
  edit: ["editing", "edited"],
  run: ["running", "ran"],
  other: ["using", "used"],
};

export function stepsSentence(steps: PlacedStep[], helper: string | null): Part[] {
  const running = steps.filter(isRunning);
  const settled = steps.filter((step) => !isRunning(step));
  if (helper && !steps.length) return ["A helper, ", { said: helper }, "."];
  const parts = listed([...clauses(settled, 1), ...clauses(running, 0)]);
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

export function worked({ items, workedMs, steps }: Stretch): string {
  const failed = items.reduce((sum, item) => sum + (item.is === "steps" ? item.steps.filter(isTrouble).length : item.is === "away" ? item.failed : 0), 0);
  const time = workedMs < 1000 ? "less than 1s" : spent(workedMs);
  return [`Worked for ${time}`, steps ? count(steps, "step") : "", failed ? `${failed} failed` : ""].filter(Boolean).join(", ");
}

export type Made = { said: Part[]; opens: "changes" | "pr" | "subthread"; about: string; verb?: string };

export function folded(turn: Turn): Subthread[] {
  const groups = turn.items.slice(turn.leadCount).flatMap((item) => (item.is === "subthreads" && canFold(item) ? [item.threads] : []));
  return [...new Set(groups.flat())];
}

export function made(turn: Turn): Made[] {
  const subthreads = folded(turn);
  const files = [...turn.files.entries()].filter(([, { added, removed }]) => added || removed);
  const { card, passedPrOn } = turn;
  const pr = card ? null : turn.pr;
  const state = pr && `${{ draft: "draft ", open: "", merged: "merged ", closed: "closed " }[pr.state]}#${pr.number}`;
  const name = pr && passedPrOn ? `#${pr.number}` : state;
  return [
    ...(files.length ? [{ said: [files.length === 1 ? file(files[0]![0]) : count(files.length, "file"), ...lines(files.map(([, change]) => change))], opens: "changes" as const, about: "Open everything that changed", verb: "Open changes" }] : []),
    ...(pr && name ? [{ said: [[initial(name), ...(passedPrOn ? [] : standing(pr))].join(", ")], opens: "pr" as const, about: pr.url }] : []),
    ...(subthreads.length ? [{ said: [count(subthreads.length, "subthread")], opens: "subthread" as const, about: subthreads.map(({ title }) => title).join(", ") }] : []),
  ];
}

function standing(pr: PullRequest): string[] {
  if (pr.state === "merged" || pr.state === "closed") return [];
  const checks = { none: "", pending: "checks running", passing: "checks pass", failing: "checks fail" }[pr.checks];
  return [checks, pr.changes_requested ? "changes requested" : ""].filter(Boolean);
}

export function repository(url: string): string {
  return /^https?:\/\/[^/]+\/([^/]+\/[^/]+)\/pull\//.exec(url)?.[1] ?? "";
}

export function nothingForYou(turn: Turn): string {
  const news = turn.items.slice(0, turn.leadCount).findLast((item) => item.is === "pr" || item.is === "quiet");
  const said = news?.is === "pr" ? news.note || pullRequest(news.pr) : news?.is === "quiet" ? news.text : "";
  if (!said) return "Nothing needed you.";
  const since = turn.sinceLastMs ?? 0;
  if (since < 60_000) return `${said} Nothing needed you.`;
  const lower = /^[A-Z][a-z]/.test(said) ? said.charAt(0).toLowerCase() + said.slice(1) : said;
  return `${initial(duration(since))} later: ${lower} Nothing needed you.`;
}

function clauses(steps: Step[], tense: 0 | 1): Part[][] {
  const out: Part[][] = [];
  let files = false;
  for (const action of new Set(steps.map((step) => step.action))) {
    const same = steps.filter((step) => step.action === action);
    if (!same.length) continue;
    const said = objects(action, same);
    const counts = typeof said[0] === "string" && said[0].endsWith(" files");
    if (counts && files) said[0] = (said[0] as string).replace(" files", "");
    files = counts;
    out.push([`${VERBS[action][tense]} `, ...said]);
  }
  return out;
}

const listed = (all: Part[][]): Part[] => all.flatMap((clause, i) => (i ? [", ", ...clause] : clause));

function objects(action: StepKind, steps: Step[]): Part[] {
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
      return [target.length === 1 ? file(target[0]!) : count(target.length, "file"), ...lines(files)];
    }
    case "run":
      return steps.length === 1 && only ? [command(only)] : [count(steps.length, "command")];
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

export function isTrouble(step: Step): boolean {
  return step.status === "failed" && exitCode(step) === null;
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

export function testResult(step: Step): string | null {
  const { passed = 0, failed = 0 } = step.brief?.tests ?? {};
  if (failed) return `${failed} of ${count(passed + failed, "test")} failed.`;
  if (passed) return passed === 1 ? "The test passes." : `All ${passed} tests pass.`;
  return null;
}

export function stepLine(step: Step & { cutOff?: boolean }): Part[] {
  const now = isRunning(step);
  const said = named(step, now ? 0 : 1);
  const tests = testResult(step);
  const end = tests ?? (step.status === "failed" ? failure(step) : step.cutOff ? "It didn't finish." : "");
  return capitalised(end ? [...ended(said), ` ${end}`] : said);
}

function named(step: Step, tense: 0 | 1): Part[] {
  if (step.action !== "other") return clauses([step], tense)[0]!;
  const from = server(step.subject);
  if (from) return [`${from}: ${plain(step.subject.slice(step.subject.indexOf(".") + 1))}`];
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

export const unanswered = (question: string, agent: string): Part[] => [`${agent} asked, “`, { said: question }, "” It stopped before you answered."];

export function paused(pause: Omit<ItemOf<"pause">, "is" | "key" | "rev">, profile: string, now: number): string {
  if (pause.signIn) {
    if (pause.resumed === null) return `${pause.signIn}, and it carries on.`;
    return `${profile}'s sign-in stopped working. It picked up again at ${clockOn(pause.resumed, now)}.`;
  }
  if (pause.tries && pause.resumed === null && pause.auto) {
    return `${profile} hit its limit, so the thread paused at ${clockOn(pause.at, now)}. OpenAI doesn't say when it resets, so meh tries again at ${clockOn(pause.until, now)}, or when you send something.`;
  }
  if (pause.cutOff) {
    const why = pause.cutOff === "agent" ? "The agent stopped unexpectedly at" : "meh restarted while this was running, at";
    const what = `${why} ${clockOn(pause.at, now)}.`;
    if (pause.resumed !== null) return `${what} It picked up again at ${clockOn(pause.resumed, now)}.`;
    return `${what} ${pause.auto ? "It'll pick up on its own." : "It won't pick up until you send something."}`;
  }
  const limit = pause.window ? `its ${pause.window} limit` : "its limit";
  const what = `${profile} hit ${limit}, so the thread paused at ${clockOn(pause.at, now)}.`;
  if (pause.resumed !== null) return `${what} It picked up again at ${clockOn(pause.resumed, now)}.`;
  if (!pause.auto) return `${what} It won't pick up until you send something.`;
  return `${what} It'll pick up on its own at ${clockOn(pause.until, now)}.`;
}

export interface Mood {
  thinking: boolean;
  trouble: string;
}

export function status(turn: Turn, mood: Mood, now: number): string {
  if (turn.state === "paused") return "Starting again.";
  const what = turn.workingSince === null ? "Waiting for your answer" : `Working for ${spent(elapsed(turn, now))}`;
  const more = mood.trouble || (mood.thinking ? "Thinking." : "");
  return `${what}.${more ? ` ${more}` : ""}`;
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
  const { device } = held;
  switch (held.by) {
    case "update":
      return {
        what: `Queued until ${device} updates`,
        next: `Waiting for ${count(held.left, "running thread")}.`,
      };
    case "updating":
      return { what: `Updating ${device}`, next: "This starts right after." };
    case "away":
      return { what: `${device} is offline`, next: "This starts when it's back." };
    case "limit":
      return { what: `${device} is at its limit of ${count(held.most, "agent")}`, next: turnInLine(held.ahead) };
  }
}

function turnInLine(ahead: number): string {
  return ahead ? `This starts after ${count(ahead, "other thread")}.` : "This starts next.";
}

export function withoutColours(output: string): string {
  return output.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "");
}

export function took({ began, ended }: Subthread, now: number): string {
  const ms = Math.max(0, (ended ?? now) - began);
  if (ms >= 60_000) return brief(ms);
  return ended === null ? "" : spent(ms);
}

export function facts(subthread: Subthread, now: number): string {
  const { device, pr } = subthread.now ?? {};
  const time = stateOf(subthread) === "needs-you" ? "" : took(subthread, now);
  return [device, pr && `#${pr}`, time].filter(Boolean).join(", ");
}

const SILENT_MS = 5 * 60_000;

export function silence(since: number, now: number): string {
  return now - since < SILENT_MS ? "" : `no output for ${brief(now - since)}`;
}

export function latestLine(output: string): string {
  return withoutColours(output).split("\n").findLast((line) => line.trim())?.trim() ?? "";
}

export function lastOutput(at: number | null, now: number): string {
  if (at === null) return "No output yet";
  return now - at < 60_000 ? "Last output just now" : `Last output ${duration(now - at)} ago`;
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

export function pullRequest(pr: PullRequest): string {
  const name = `ull request #${pr.number}`;
  if (pr.state === "merged") return `P${name} is merged.`;
  if (pr.state === "closed") return `P${name} is closed.`;
  const checks = { none: "", pending: ", checks are running", passing: ", checks pass", failing: ", checks fail" }[pr.checks];
  const changes = pr.changes_requested ? ", changes requested" : "";
  return `${pr.state === "draft" ? "Draft p" : "P"}${name}${checks}${changes}.`;
}

export function stateLine(summary: Summary, times: { created: number | null; started: number | null; background: number | null }, now: number): string {
  const { needs, doing, failed } = summary.now;
  if (needs === "sign_in") return "Waiting for you to sign in.";
  if (needs === "answer") return summary.waiting_since_ms === null ? "Waiting for you." : `Waiting for you since ${clockOn(summary.waiting_since_ms, now)}.`;
  const said = summary.pr ? [pullRequest(summary.pr)] : [];
  const isMerged = doing.is !== "later" && summary.pr?.state === "merged";
  switch (doing.is) {
    case "working":
      if (doing.how !== "background") return times.started === null ? "Running." : `Running for ${duration(now - times.started)}.`;
      return `Running ${summary.background === 1 ? "something" : `${summary.background} things`} in the background${times.background === null ? "" : ` for ${duration(now - times.background)}`}.`;
    case "starting":
      return "About to start.";
    case "later":
      if (doing.how === "after_you") return "Waiting for you.";
      if ("held" in doing.how) return doing.how.held === "update" ? "Queued until its device updates." : "Queued behind another thread.";
      if ("paused" in doing.how) return pauseLine(doing.how.paused, now);
      said.unshift(later("waiting" in doing.how ? doing.how.waiting.first_ms : doing.how.wake_up.first_ms, now));
  }
  if (failed && !isMerged) said.unshift("The last turn failed.");
  if (times.created !== null) said.push(`Started at ${clockOn(times.created, now)}.`);
  return said.join(" ");
}

function later(at: number | null, now: number): string {
  return at === null ? "It goes on later." : `Waiting until ${clockOn(at, now)}.`;
}

function pauseLine({ until_ms, why, goes_on }: Pause, now: number): string {
  if (!goes_on) return "Paused.";
  if (why === "cut_off") return "Cut off. It'll pick up on its own.";
  return why === "limit" ? `Paused until ${clockOn(until_ms, now)}.` : `Paused. It tries again at ${clockOn(until_ms, now)}.`;
}

function capitalised(parts: Part[]): Part[] {
  const [first, ...rest] = parts;
  return typeof first === "string" ? [initial(first), ...rest] : parts;
}
