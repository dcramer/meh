// What happened, in sentences (V5, V8).

import type { Names } from "./bridge.ts";
import type { Answer, Entry, PlacedStep } from "./entries.ts";
import type { Action, Event, ModelChoice, PullRequest, Step, Summary } from "./proto.ts";
import { clockOn, count, duration } from "./time.ts";

export type Part =
  | string
  | { code: string }
  | { strong: string }
  | { added: number }
  | { removed: number }
  /** Text of someone else's, which may have `code` in it. */
  | { said: string };

export const agentName = (names: Names, profile: string) => names.profiles[profile]?.agent ?? "The agent";
export const profileName = (names: Names, profile: string) => names.profiles[profile]?.name ?? "The agent";

const basename = (path: string) => path.replace(/[/\\]+$/, "").split(/[/\\]/).pop() || path;

/** One line of a command, short enough for a sentence. */
function short(command: string): string {
  const line = command.trim().split("\n")[0]!;
  return line.length > 80 || line !== command.trim() ? `${line.slice(0, 80).trimEnd()}…` : line;
}

const VERBS: Record<Action, [now: string, past: string]> = {
  read: ["reading", "read"],
  search: ["searching", "searched"],
  edit: ["editing", "edited"],
  run: ["running", "ran"],
  other: ["using", "used"],
};

/** "Read 1 file, searched for `refresh`, edited `refresh.rs` +18 −6." */
export function stepsSentence(entry: Extract<Entry, { is: "steps" }>): Part[] {
  const { steps, helper, active } = entry;
  const running = active ? steps.filter((step) => step.status === "running") : [];
  const settled = steps.filter((step) => !running.includes(step));

  const clauses: Part[][] = [];
  for (const [group, tense] of [[settled, 1], [running, 0]] as const) {
    const actions = new Set(group.map((step) => step.action));
    for (const action of actions) {
      const same = group.filter((step) => step.action === action);
      clauses.push([VERBS[action][tense], " ", ...objects(action, same)]);
    }
  }

  const parts = clauses.flatMap((clause, i): Part[] => (i ? [", ", ...clause] : clause));
  parts.push(".", ...ending(steps, active));
  if (helper) parts.unshift("A helper, ", { said: helper }, ", ");
  return capitalised(parts);
}

function objects(action: Action, steps: Step[]): Part[] {
  const subjects = [...new Set(steps.map((step) => step.subject))];
  const only = subjects.length === 1 ? subjects[0]! : null;
  switch (action) {
    case "read":
      return [count(subjects.length, "file")];
    case "search":
      return only ? ["for ", { code: short(only) }] : [count(steps.length, "time")];
    case "edit": {
      const files = steps.flatMap((step) => step.files ?? []);
      const paths = new Set(files.map((file) => file.path));
      // Until an edit is done, only its subject says which file.
      const target = paths.size ? [...paths] : subjects;
      return [
        ...(target.length === 1 ? [{ code: basename(target[0]!) }] : [count(target.length, "file")]),
        ...lines(files),
      ];
    }
    case "run":
      return steps.length === 1 && only ? [{ code: short(only) }] : [count(steps.length, "command")];
    case "other":
      return steps.length === 1 ? [tool(steps[0]!.subject)] : [count(steps.length, "tool")];
  }
}

function lines(files: { added: number; removed: number }[]): Part[] {
  const added = files.reduce((sum, file) => sum + file.added, 0);
  const removed = files.reduce((sum, file) => sum + file.removed, 0);
  return added || removed ? [" ", { added }, " ", { removed }] : [];
}

/** A tool's name is code. A description, which has spaces, is prose. */
function tool(subject: string): Part {
  if (!subject) return "a tool";
  return /\s/.test(subject) ? { said: `“${subject}”` } : { code: subject };
}

/** What a command that ran ended with, when that wasn't 0. */
export function exitCode(step: Step): number | null {
  if (step.action !== "run" || step.status !== "failed") return null;
  const said = /^Exit code (\d+)/.exec(output(step));
  return said ? Number(said[1]) : null;
}

/** An exit code is an answer, often an expected one. Only the agent knows if it's bad. */
function failure(step: Step): string {
  const code = exitCode(step);
  return code === null ? "It failed." : `It ended with exit code ${code}.`;
}

function ending(steps: PlacedStep[], active: boolean): Part[] {
  const codes = steps.flatMap((step) => exitCode(step) ?? []);
  const failed = steps.filter((step) => step.status === "failed").length - codes.length;
  const cut = active ? 0 : steps.filter((step) => step.status === "running").length;
  const last = steps.findLast((step) => step.action === "run");
  const tests = last && last.status !== "running" ? testResult(output(last)) : null;
  if (tests) return [" ", tests];
  if (steps.length === 1) return failed || codes.length ? [` ${failure(steps[0]!)}`] : cut ? [" It didn't finish."] : [];
  const ended = codes.length > 1 ? `${codes.length} commands ended with an exit code.` : `1 command ended with exit code ${codes[0]}.`;
  return [codes.length ? ` ${ended}` : "", failed ? ` ${count(failed, "step")} failed.` : "", cut ? ` ${count(cut, "step")} didn't finish.` : ""];
}

export function output(step: Step): string {
  return (step.result ?? []).flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n");
}

/** Reads the summary lines of cargo, pytest, jest, vitest and node --test. */
export function testResult(text: string): string | null {
  let passed = 0;
  let failed = 0;
  for (const line of text.split("\n")) {
    if (line.length > 200 || !/test result:|^\s*Tests?:?\s+\d|^=.* in [\d.]+s|^[#ℹ] (?:pass|fail) \d/.test(line)) continue;
    passed += Number(/(\d+) passed/.exec(line)?.[1] ?? /[#ℹ] pass (\d+)/.exec(line)?.[1] ?? 0);
    failed += Number(/(\d+) failed/.exec(line)?.[1] ?? /[#ℹ] fail (\d+)/.exec(line)?.[1] ?? 0);
  }
  if (failed) return `${failed} of ${count(passed + failed, "test")} failed.`;
  if (passed) return passed === 1 ? "The test passes." : `All ${passed} tests pass.`;
  return null;
}

/** One step on its own line, under "Show steps". */
export function stepLine(step: Step, active: boolean): Part[] {
  const now = active && step.status === "running";
  const verb = VERBS[step.action][now ? 0 : 1];
  const subject = step.action === "other" ? tool(step.subject) : { code: step.subject };
  return capitalised([
    verb,
    step.action === "search" ? " for " : " ",
    subject,
    ...lines(step.files ?? []),
    step.status === "failed" ? `. ${failure(step)}` : step.status === "running" && !now ? ". It didn't finish." : "",
  ]);
}

/** "From `cargo bench`", under an attachment. */
export function madeBy(by: Step | string): Part[] {
  if (typeof by === "string") return by ? ["From ", tool(by)] : [];
  if (by.action === "other") return ["From ", tool(by.subject)];
  // The end of a long path says more than its start.
  const subject = by.action === "read" ? by.subject.replace(/^.+(?=(?:[/\\][^/\\]+){2}$)/, (start) => (start.length > 20 ? "…" : start)) : by.subject;
  return ["From ", { code: short(subject) }];
}

/** "Claude asked, “…” You chose **…**, from your phone, at 13:15." (NY5) */
export function answered(entry: Extract<Entry, { is: "answered" }>, agent: string, names: Names, now: number): Part[] {
  const asked: Part[] = [`${agent} asked, “`, { said: entry.question }, "” "];
  if (!entry.answer) return [...asked, "It stopped before you answered."];
  const { text, device, at }: Answer = entry.answer;
  const chose = entry.choices.includes(text);
  const from = names.devices[device];
  return [
    ...asked,
    chose ? "You chose " : "You said ",
    { strong: chose ? text : `“${text}”` },
    from ? `, from ${from}, at ${clockOn(at, now)}.` : ` at ${clockOn(at, now)}.`,
  ];
}

/** "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It picks up by itself at 14:30." (NY4) */
export function paused(entry: Extract<Entry, { is: "pause" }>, profile: string, now: number): string {
  const limit = entry.window ? `its ${entry.window} limit` : "its limit";
  const what = `${profile} hit ${limit}, so the thread paused at ${clockOn(entry.at, now)}.`;
  if (entry.resumed !== null) return `${what} It picked up again at ${clockOn(entry.resumed, now)}.`;
  if (!entry.auto) return `${what} It won't pick up by itself.`;
  return `${what} It picks up by itself at ${clockOn(entry.until, now)}.`;
}

/** "Switched to Sonnet, medium effort." (MS4) */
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

/** The line under the title. The order is `Summary::mark` in meh-proto. */
export function stateLine(summary: Summary, events: readonly Event[], now: number): string {
  if (summary.question && summary.waiting_since_ms !== null) {
    return `Waiting for you for ${duration(now - summary.waiting_since_ms)}.`;
  }
  if (summary.running) {
    const started = events.findLast((event) => event.kind === "turn_started");
    return started ? `Running for ${duration(now - started.at_ms)}.` : "Running.";
  }
  if (summary.paused_until_ms !== null) {
    return summary.auto_resume ? `Paused until ${clockOn(summary.paused_until_ms, now)}.` : "Paused.";
  }
  const said = summary.pr ? [pullRequest(summary.pr)] : [];
  if (summary.failed && summary.pr?.state !== "merged") said.unshift("The last turn failed.");
  if (events[0]) said.push(`Started ${duration(now - events[0].at_ms)} ago.`);
  return said.join(" ");
}

export function needsFix(pr: PullRequest): boolean {
  const open = pr.state === "draft" || pr.state === "open";
  return open && (pr.checks === "failing" || pr.changes_requested);
}

function capitalised(parts: Part[]): Part[] {
  const [first, ...rest] = parts;
  return typeof first === "string" ? [first.charAt(0).toUpperCase() + first.slice(1), ...rest] : parts;
}
