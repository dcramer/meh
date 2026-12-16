import type { Names } from "./bridge.ts";
import { type Answer, type ItemOf, type Picture, type PlacedStep, type Turn, elapsed, isRunning } from "./items.ts";
import type { Action, ModelChoice, PlanItem, PullRequest, Step, Summary, Wait } from "./proto.ts";
import { clockOn, count, duration, spent } from "./time.ts";

export type Part =
  | string
  | { code: string; title?: string }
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

const VERBS: Record<Action, [now: string, past: string]> = {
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
  parts.push(".", ...ending(steps));
  if (helper) parts.unshift("A helper, ", { said: helper }, ", ");
  return capitalised(parts);
}

export type Fact = { said: Part[]; opens?: "changes" | "pr" | "subthread"; about?: string };

export function facts(turn: Turn): Fact[] {
  const time = elapsed(turn, 0);
  const steps = turn.items.flatMap((item) => (item.is === "steps" ? item.steps : []));
  const subthreads = turn.items.filter((item) => item.is === "subthread");
  const failed = steps.filter(isTrouble).length;
  const files = [...turn.files.entries()].filter(([, { added, removed }]) => added || removed);
  const { pr } = turn;
  return [
    { said: [time < 1000 ? "under 1s" : spent(time)] },
    ...(files.length ? [{ said: [files.length === 1 ? file(files[0]![0]) : count(files.length, "file"), ...lines(files.map(([, change]) => change))], opens: "changes" as const, about: "Open everything that changed" }] : []),
    ...(failed ? [{ said: [`${count(failed, "step")} failed`] }] : []),
    ...(pr ? standing(pr).map((said) => ({ said: [said] })) : []),
    ...(pr ? [{ said: [{ draft: "draft ", open: "", merged: "merged ", closed: "closed " }[pr.state] + `#${pr.number}`], opens: "pr" as const, about: pr.url }] : []),
    ...(subthreads.length ? [{ said: [count(subthreads.length, "subthread")], ...(subthreads.length === 1 && { opens: "subthread" as const, about: subthreads[0]!.title }) }] : []),
  ];
}

function standing(pr: PullRequest): string[] {
  if (pr.state === "merged" || pr.state === "closed") return [];
  const checks = { none: "", pending: "checks running", passing: "checks pass", failing: "checks fail" }[pr.checks];
  return [checks, pr.changes_requested ? "changes requested" : ""].filter(Boolean);
}

export function nothingForYou(turn: Turn): string {
  const news = turn.items.slice(0, turn.leadCount).findLast((item) => item.is === "pr" || item.is === "quiet");
  const said = news?.is === "pr" ? news.note || pullRequest(news.pr) : news?.is === "quiet" ? news.text : "";
  const since = turn.sinceLastMs ?? 0;
  if (since < 60_000) return `${said} Nothing needed you.`;
  const lower = /^[A-Z][a-z]/.test(said) ? said.charAt(0).toLowerCase() + said.slice(1) : said;
  return `${initial(duration(since))} later: ${lower} Nothing needed you.`;
}

export function latest(turn: Turn): Part[] | null {
  const since = turn.items.slice(turn.items.findLastIndex((item) => item.is === "reply") + 1);
  for (const item of since.toReversed()) {
    if (item.is !== "said") continue;
    const text = item.content.map(({ block }) => (block.type === "text" ? block.text : "")).join("\n\n");
    const sentence = lastSentence(text, item.live);
    if (sentence) return [{ said: sentence }];
  }
  const step = since.findLast((item) => item.is === "steps")?.steps.at(-1);
  return step ? stepLine(step) : null;
}

export function lastSentence(text: string, live: boolean): string | null {
  const paragraphs = prose(text);
  if (live) {
    const going = sentences(paragraphs.pop() ?? "");
    if (!/\s$/.test(text)) going.pop();
    if (going.length) return going.at(-1)!;
  }
  return sentences(paragraphs.findLast((said) => said.trim()) ?? "").at(-1) ?? null;
}

const sentences = (said: string): string[] =>
  (said.match(/.+?(?:[.!?…]["'”’)*_`]*(?=\s|$)|$)/g) ?? []).map((one) => one.trim()).filter(Boolean);

function prose(text: string): string[] {
  const out = [""];
  let code = false;
  for (const line of text.split("\n")) {
    const fence = /^\s*(?:```|~~~)/.test(line);
    if (fence) code = !code;
    if (fence || code || !line.trim() || /^\s*(?:\||[-*_]{3,}\s*$)/.test(line)) out.push("");
    else {
      const said = line.replace(/^\s*(?:#{1,6}\s+|>\s?|(?:[-*+]|\d{1,9}[.)])\s+(?:\[[ xX]\]\s+)?)/, "");
      if (said === line) out.push(`${out.pop()} ${line}`);
      else out.push(said);
    }
  }
  return out;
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

function objects(action: Action, steps: Step[]): Part[] {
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

function lines(files: { added: number; removed: number }[]): Part[] {
  const added = files.reduce((sum, file) => sum + file.added, 0);
  const removed = files.reduce((sum, file) => sum + file.removed, 0);
  return added || removed ? [" ", { added }, " ", { removed }] : [];
}

const plain = (name: string) => name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/[-_]+/g, " ").trim().toLowerCase();
const initial = (name: string) => name.charAt(0).toUpperCase() + name.slice(1);
const KNOWN: Record<string, string> = { github: "GitHub", gitlab: "GitLab" };

function server(subject: string): string | null {
  const dot = subject.indexOf(".");
  if (dot <= 0 || /\s/.test(subject)) return null;
  const name = subject.slice(0, dot).replace(/^claude_ai_/, "");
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
  if (step.action !== "run" || step.status !== "failed") return null;
  const said = /^Exit code (\d+)/.exec(output(step));
  return said ? Number(said[1]) : null;
}

export function isTrouble(step: Step): boolean {
  return step.status === "failed" && exitCode(step) === null;
}

function failure(step: Step): string {
  const code = exitCode(step);
  return code === null ? "It failed." : `It ended with exit code ${code}.`;
}

function ending(steps: PlacedStep[]): Part[] {
  const codes = steps.flatMap((step) => exitCode(step) ?? []);
  const failed = steps.filter((step) => step.status === "failed").length - codes.length;
  const cut = steps.filter((step) => step.cutOff).length;
  const last = steps.findLast((step) => step.action === "run");
  const tests = last && last.status !== "running" ? testResult(output(last)) : null;
  if (tests) return [` ${tests}`];
  if (steps.length === 1) return failed || codes.length ? [` ${failure(steps[0]!)}`] : cut ? [" It didn't finish."] : [];
  const ended = codes.length > 1 ? `${codes.length} commands ended with an exit code.` : `1 command ended with exit code ${codes[0]}.`;
  return [codes.length ? ` ${ended}` : "", failed ? ` ${count(failed, "step")} failed.` : "", cut ? ` ${count(cut, "step")} didn't finish.` : ""];
}

export function output(step: Step): string {
  return (step.result ?? []).flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n");
}

export function testResult(text: string): string | null {
  const end = text.slice(-20_000);
  let passed = 0;
  let failed = 0;
  for (const line of end.split("\n")) {
    if (line.length > 200 || !/test result:|^\s*Tests?:?\s+\d|^=.* in [\d.]+s|^[#ℹ] (?:pass|fail) \d/.test(line)) continue;
    passed += Number(/(\d+) passed/.exec(line)?.[1] ?? /[#ℹ] pass (\d+)/.exec(line)?.[1] ?? 0);
    failed += Number(/(\d+) failed/.exec(line)?.[1] ?? /[#ℹ] fail (\d+)/.exec(line)?.[1] ?? 0);
  }
  if (failed) return `${failed} of ${count(passed + failed, "test")} failed.`;
  if (passed) return passed === 1 ? "The test passes." : `All ${passed} tests pass.`;
  return null;
}

export function stepLine(step: Step & { cutOff?: boolean }): Part[] {
  const now = isRunning(step);
  const said = [...named(step, now ? 0 : 1)];
  const tests = step.action === "run" && !now ? testResult(output(step)) : null;
  if (tests) said.push(`. ${tests}`);
  else if (step.status === "failed") said.push(`. ${failure(step)}`);
  else if (step.cutOff) said.push(". It didn't finish.");
  return capitalised(said);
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
  return listed([...same.values()].map(({ noun, from, count: n }) => [count(n, noun), ...(from ? [" from ", from] : [])]));
}

export function answered(asked: { question: string; choices: string[]; answer: Answer | "dropped" }, agent: string, names: Names, now: number): Part[] {
  const start: Part[] = [`${agent} asked, “`, { said: asked.question }, "” "];
  if (asked.answer === "dropped") return [...start, "It stopped before you answered."];
  const { text, device, at } = asked.answer;
  const chose = asked.choices.includes(text);
  const from = names.devices[device];
  return [
    ...start,
    chose ? "You chose " : "You said ",
    { strong: chose ? text : `“${text}”` },
    from ? `, from ${from}, at ${clockOn(at, now)}.` : ` at ${clockOn(at, now)}.`,
  ];
}

export function paused(pause: Omit<ItemOf<"pause">, "is" | "key" | "rev">, profile: string, now: number): string {
  if (pause.signIn) {
    if (pause.resumed === null) return `${pause.signIn}, and it carries on where it stopped.`;
    return `${profile}'s sign-in stopped working. It picked up again at ${clockOn(pause.resumed, now)}.`;
  }
  const limit = pause.window ? `its ${pause.window} limit` : "its limit";
  const what = `${profile} hit ${limit}, so the thread paused at ${clockOn(pause.at, now)}.`;
  if (pause.resumed !== null) return `${what} It picked up again at ${clockOn(pause.resumed, now)}.`;
  if (!pause.auto) return `${what} It won't pick up by itself.`;
  return `${what} It picks up by itself at ${clockOn(pause.until, now)}.`;
}

export interface Mood {
  thinking: boolean;
  trouble: string;
}

export function status(turn: Turn, mood: Mood, now: number): string {
  if (turn.state === "paused") {
    const pause = turn.items.findLast((item) => item.is === "pause");
    if (!pause || pause.over) return "Starting again.";
    if (pause.signIn) return "Waiting for you to sign in.";
    return pause.auto ? `Waiting for a limit until ${clockOn(pause.until, now)}.` : "Paused by a limit.";
  }
  const facts = [turn.steps ? count(turn.steps, "step") : "", turn.plan ? progress(turn.plan.items) : ""].filter(Boolean);
  const what = turn.workingSince === null ? "Waiting for your answer" : `Working for ${spent(elapsed(turn, now))}`;
  const more = mood.trouble || (mood.thinking ? "Thinking." : "");
  return `${[what, ...facts].join(", ")}.${more ? ` ${more}` : ""}`;
}

export function progress(items: PlanItem[]): string {
  return `${items.filter((item) => item.status === "done").length} of ${items.length} done`;
}

export function waiting(wait: Wait, now: number): string {
  return `Waiting for ${wait.text}, until ${clockOn(wait.until_ms, now)}.`;
}

export function modelChanged(choice: ModelChoice, names: Names): string {
  const model = names.models[choice.model] ?? choice.model;
  return `Switched to ${model}${choice.effort ? `, ${choice.effort} effort` : ""}.`;
}

export function pullRequest(pr: PullRequest): string {
  const name = `ull request #${pr.number}`;
  if (pr.state === "merged") return `P${name} is merged.`;
  if (pr.state === "closed") return `P${name} is closed.`;
  const checks = { none: "", pending: ", checks are running", passing: ", checks pass", failing: ", checks fail" }[pr.checks];
  const changes = pr.changes_requested ? ", changes requested" : "";
  return `${pr.state === "draft" ? "Draft p" : "P"}${name}${checks}${changes}.`;
}

export function stateLine(summary: Summary, times: { created: number | null; started: number | null }, now: number): string {
  if (summary.question && summary.waiting_since_ms !== null) return `Waiting for you since ${clockOn(summary.waiting_since_ms, now)}.`;
  if (summary.sign_in) return "Waiting for you to sign in.";
  if (summary.running) return times.started === null ? "Running." : `Running for ${duration(now - times.started)}.`;
  if (summary.paused_until_ms !== null) {
    return summary.auto_resume ? `Paused until ${clockOn(summary.paused_until_ms, now)}.` : "Paused.";
  }
  const said = summary.pr ? [pullRequest(summary.pr)] : [];
  if (summary.failed && summary.pr?.state !== "merged") said.unshift("The last turn failed.");
  if (times.created !== null) said.push(`Started at ${clockOn(times.created, now)}.`);
  return said.join(" ");
}

export function took(steps: PlacedStep[]): number {
  let total = 0;
  let end = -Infinity;
  for (const { began, took } of steps) {
    if (began === null || took === null) continue;
    total += Math.max(0, began + took - Math.max(began, end));
    end = Math.max(end, began + took);
  }
  return total;
}

function capitalised(parts: Part[]): Part[] {
  const [first, ...rest] = parts;
  return typeof first === "string" ? [initial(first), ...rest] : parts;
}
