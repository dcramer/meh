/// <reference lib="dom" />
/// <reference lib="dom.iterable" />
import type { Change, Details, HelperDetails, Meh, PartDetails, Work, WorkedHelper, WorkedPart, WorkedStep } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

type Kind = "thread" | "edits" | "runs" | "reads" | "uses" | "helper";
type Is = "going" | "asks" | "failed" | "waits" | "news" | "done" | "stopped";
type Doing = NonNullable<WorkedPart["now"]>;
type StepKind = Doing["kind"];
type Pr = Work["pull_requests"][number];
type Place = { left: number; top: number; width: number; height: number };
type Point = { x: number; y: number };
type View = Point & { zoom: number };
type Keeps = "runs" | "all" | "still";
type Kept = { view: View; keeps: Keeps; picked?: string; only?: true; at?: number };
type Box = {
  id: string;
  above: number;
  thread: string;
  kind: Kind;
  is: Is;
  leads: number;
  title: string;
  detail: string;
  body: string;
  files: Change[];
  question?: NonNullable<Work["question"]>;
  plan?: NonNullable<Work["plan"]>;
  prs: Pr[];
  pr: string;
  from: number;
  to?: number;
};
type Card = { of: string; element: HTMLElement; width: number; height: number };
type Line = { from: number; x: number; y: number; leads: number };
type Family = { width: number; height: number; middle: number; cards: [number, Place][]; groups: Place[]; lines: Line[] };

const [NOWHERE, TO_WORK, TO_A_FAILURE, TO_YOU] = [0, 1, 2, 3];
const [BESIDE, BETWEEN, BETWEEN_FAMILIES, AROUND, A_GROUP, WIDER_THAN_TALL] = [62, 14, 40, 12, 3, 1.5];
const [NEAREST, FARTHEST, READABLE, STEP, NUDGE, WHEEL, PINCH] = [1.5, 0.02, 0.8, 1.3, 80, 300, 100];
const [EDGE, ABOVE, BELOW, GLIDE_MS] = [16, 44, 44, 260];
const [DOTS, DOTS_AT_LEAST, NEAR, DRAGS_AFTER, TWICE_MS] = [22, 14, 160, 6, 400];
const [TIGHT, DETAILS] = [460, 308];
const [LANE, LANES, APART, HANDLE, NOW_FROM] = [3.6, 8, 120, 10, 0.993];
const [MINUTE, HOUR, DAY] = [60_000, 3_600_000, 86_400_000];

const ICONS = {
  thread: "M12 5v14M18.065 8.496l-12.125 7M5.94 8.504l12.125 7",
  edits: "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4",
  runs: "M12 19h8M4 17l6-6-6-6",
  reads: "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2zM14 2v5a1 1 0 0 0 1 1h5M10 9H8M16 13H8M16 17H8",
  helper: "M12 8V4H8M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2zM2 14h2M20 14h2M15 13v2M9 13v2",
  uses: "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z",
  going: "M1.6 12a10.4 10.4 0 1 0 20.8 0a10.4 10.4 0 1 0-20.8 0",
  waits: "M8.786 2.109A10.4 10.4 0 0 1 15.214 2.109M18.959 4.271A10.4 10.4 0 0 1 22.173 9.838M22.173 14.162A10.4 10.4 0 0 1 18.959 19.729M15.214 21.891A10.4 10.4 0 0 1 8.786 21.891M5.041 19.729A10.4 10.4 0 0 1 1.827 14.162M1.827 9.838A10.4 10.4 0 0 1 5.041 4.271",
  done: "M20 6 9 17l-5-5",
  stopped: "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M10 9h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z",
  open: "M7 7h10v10M7 17 17 7",
  close: "M18 6 6 18M6 6l12 12",
  only: "M2 5h20M6 12h12M9 19h6",
  find: "M2 12h3M19 12h3M12 2v3M12 19v3M5 12a7 7 0 1 0 14 0a7 7 0 1 0-14 0M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
  whole: "M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3",
  pr: "M15 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0M13 6h3a2 2 0 0 1 2 2v7M6 9v12",
  pr_draft: "M15 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0M18 6V5M18 11v-1M6 9v12",
  pr_merged: "M15 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0M6 21V9a9 9 0 0 0 9 9",
  pr_closed: "M15 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0M15.5 3.5l5 5M15.5 8.5l5-5M18 11.62V15M6 9v12",
  pr_conflicts: "M15 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0M12 6h4a2 2 0 0 1 2 2v7M6 12v9M8.5 3.5l-5 5M8.5 8.5l-5-5",
  pr_queued: "M2 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0M5 9v12M16 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0M15 9l-3-3 3-3M12 6h5a2 2 0 0 1 2 2v7",
};
const SAYS: Record<Is, string> = { going: "running", asks: "needs you", failed: "failed", waits: "waiting", news: "unread", done: "done", stopped: "stopped" };
const NEEDS_A_FIX: Pr["status"][] = ["conflicts", "checks_fail", "changes_requested", "dropped"];
const OF_A_STEP: Record<StepKind, Kind> = { read: "reads", search: "reads", edit: "edits", run: "runs", other: "uses" };

const part = <Of extends HTMLElement>(id: string) => document.getElementById(id) as Of;
const [graph, world, tools, details, time] = [part("graph"), part("world"), part("tools"), part("details"), part("time")];
const lines = part<HTMLCanvasElement>("lines");
const strip = time.querySelector("canvas")!;
const label = time.querySelector("span")!;

const make = (name: string, look: string, ...inside: (Node | string)[]) => {
  const it = document.createElement(name);
  it.className = look;
  it.append(...inside);
  return it;
};
const icon = (name: keyof typeof ICONS) => {
  const space = "http://www.w3.org/2000/svg";
  const it = document.createElementNS(space, "svg");
  const path = document.createElementNS(space, "path");
  it.setAttribute("viewBox", "0 0 24 24");
  it.setAttribute("aria-hidden", "true");
  path.setAttribute("d", ICONS[name]);
  it.append(path);
  return it;
};
const button = (look: string, name: string, does: () => void, ...inside: (Node | string)[]) => {
  const it = make("button", look, ...inside);
  it.title = name;
  it.setAttribute("aria-label", name);
  it.addEventListener("click", does);
  return it;
};

const count = (many: number, what: string) => `${many} ${what}${many === 1 ? "" : "s"}`;
const listed = (all: string[]) => (all.length < 2 ? (all[0] ?? "") : `${all.slice(0, -1).join(", ")} and ${all.at(-1)}`);
const upper = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
const nameOf = (path: string) => path.split(/[/\\]/).at(-1) || path;
const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const span = (ms: number) => {
  if (ms < 90 * MINUTE) return count(Math.max(1, Math.floor(ms / MINUTE)), "minute");
  return ms < 2 * DAY ? count(Math.round(ms / HOUR), "hour") : count(Math.round(ms / DAY), "day");
};
const long = ({ from_ms, to_ms }: WorkedStep) => {
  if (to_ms === undefined) return "now";
  const ms = to_ms - from_ms;
  if (ms < 1000) return "";
  return ms < MINUTE ? `${Math.floor(ms / 1000)}s` : `${Math.floor(ms / MINUTE)}m`;
};

const doing = ({ kind, what, about }: Doing) => {
  if (about) return about;
  if (kind === "run") return "Running a command";
  if (kind === "other") return what;
  return kind === "search" ? `Searching for ${what}` : `${kind === "read" ? "Reading" : "Editing"} ${nameOf(what)}`;
};
const filesOf = (it: WorkedPart) => it.files.length + (it.omitted_files ?? 0);
const namesAPart = (it: WorkedPart) => {
  const of = (kind: StepKind) => it.did.find((did) => did.kind === kind);
  const some = (verb: string, many: number, one: string, what: string) => {
    if (it.omitted_steps) return `${verb} ${what}s`;
    return many === 1 ? `${verb} ${one}` : `${verb} ${count(many, what)}`;
  };
  const [ran, read, searched, used] = [of("run"), of("read"), of("search"), of("other")];
  const last = it.files.at(-1);
  if (last) return some("Changed", filesOf(it), nameOf(last.path), "file");
  if (ran) return ran.last?.about ?? "Ran commands";
  if (read) return some("Read", read.many, nameOf(read.last?.what ?? ""), "file");
  if (searched) return some("Searched for", searched.many, searched.last?.what ?? "", "thing");
  return used?.last?.what ?? "";
};
const didWhat = (it: WorkedPart, isOver: boolean) => {
  const of = (kind: StepKind) => it.did.find((did) => did.kind === kind)?.many ?? 0;
  const files = filesOf(it);
  const changed = files === 0 ? Math.min(of("edit"), 1) : files <= 3 && !isOver ? 0 : files;
  const some = (verb: string, many: number, what: string) => (many ? [`${verb} ${it.omitted_steps ? `${what}s` : count(many, what)}`] : []);
  const all = [some("read", of("read"), "file"), of("search") ? ["searched"] : [], some("changed", changed, "file"), some("ran", of("run"), "command"), some("used", of("other"), "tool")];
  return upper(listed(all.flat()));
};

const stands = (work: Work): Is => {
  switch (work.state) {
    case "needs_you":
      return "asks";
    case "failed":
      return "failed";
    case "working":
      return "going";
    case "later":
      return "waits";
    case "unread":
      return work.failed ? "failed" : "news";
    case "quiet":
      return work.failed ? "failed" : work.stopped ? "stopped" : "done";
  }
};
const isOpen = (is: Is) => is === "going" || is === "asks" || is === "waits" || is === "failed";
const isBusy = (is: Is) => is === "going" || is === "asks";
const isQuiet = (is: Is) => is === "done" || is === "stopped" || is === "news";

let items: Work[] = [];
let known = new Map<string, Work>();
let boxes: Box[] = [];
let places: Place[] = [];
let groups: Place[] = [];
let leading: Line[] = [];
let cards = new Map<string, Card>();
let room = { width: 0, height: 0 };
const START: View = { x: EDGE, y: ABOVE, zoom: 1 };
const kept = meh.kept as Kept | undefined;
let view = kept?.view ?? START;
let keeps = kept?.keeps ?? "runs";
let picked = kept?.picked;
let only = kept?.only ?? false;
let at = kept?.at;
let glide: { from: View; to: View; began: number } | undefined;

const isThen = (from: number) => at === undefined || from <= at;
const isOverBy = (to: number | undefined) => to !== undefined && (at === undefined || to <= at);

const isAt = (work: Work): Is => {
  const now = stands(work);
  if (at === undefined) return now;
  if (!work.spans.length) return isOverBy(work.to_ms) ? now : "going";
  const then = work.spans.find((it) => it.from_ms <= at! && (it.to_ms === undefined || at! < it.to_ms));
  if (then) return then.is === "asking" ? "asks" : "going";
  return work.spans.some((it) => it.from_ms > at!) ? "waits" : now;
};

const waitsFor = ({ waits, until_ms }: Work) => {
  for (const it of waits) {
    if (it.for === "checks") return "Waits for its checks";
    if (it.for === "review") return "Waits for a review";
    if (it.for === "other") return `Waits for ${it.text}`;
    if (it.for !== "threads") continue;
    const titles = it.threads.map((thread) => known.get(thread)?.title ?? "another thread");
    if (!titles.length) return "Waits for other threads";
    return `Waits for ${titles.length <= 3 ? listed(titles) : `${titles.slice(0, 2).join(", ")} and ${titles.length - 2} more`}`;
  }
  if (until_ms !== undefined) return `Until ${clock(until_ms)}`;
  return waits[0]?.for === "place" ? "Queued" : waits.length ? "Paused" : "";
};
const says = (work: Work, is: Is) => {
  if (at !== undefined) return "";
  if (work.away) return "Offline";
  if (is === "asks") return work.sign_in_to ? `Sign in to ${work.sign_in_to}` : "";
  if (is === "failed") return work.problem ?? "";
  if (is === "waits") return waitsFor(work);
  return is === "going" ? (work.parts.at(-1)?.title ?? "") : "";
};
const linkOf = (prs: Pr[], more = 0) => (prs.length + more > 1 ? `${prs.length + more}` : "");

const ofAThread = (work: Work, above: number): Box => {
  const is = isAt(work);
  const isNow = at === undefined;
  return {
    id: work.thread,
    above,
    thread: work.thread,
    kind: "thread",
    is,
    leads: NOWHERE!,
    title: work.title,
    detail: says(work, is),
    body: isNow && (is === "done" || is === "news") ? (work.answer ?? "") : "",
    files: [],
    prs: isNow ? work.pull_requests : [],
    pr: linkOf(work.pull_requests, work.omitted_pull_requests),
    from: work.from_ms,
    ...(isNow && work.needs === "answer" && work.question && { question: work.question }),
    ...(isNow && isOpen(is) && work.plan && { plan: work.plan }),
    ...(work.to_ms !== undefined && { to: work.to_ms }),
  };
};
const ofAPart = (work: Work, its: WorkedPart, above: number, thread: Is): Box => {
  const has = (kind: StepKind) => its.did.some((did) => did.kind === kind);
  const goes = its.state === "going" || !isOverBy(its.to_ms);
  const is: Is = goes ? (thread === "asks" ? "waits" : thread === "going" ? "going" : "stopped") : thread === "failed" && its.state === "failed" ? "failed" : "done";
  const kind: Kind = its.files.length || has("edit") ? "edits" : has("run") ? "runs" : has("read") || has("search") || its.helpers.length ? "reads" : "uses";
  const now = is === "going" && at === undefined && its.now ? doing(its.now) : "";
  const did = is === "going" && at !== undefined ? "" : didWhat(its, isQuiet(is));
  const name = its.title ?? namesAPart(its);
  const title = name || now || "Started a helper";
  return {
    id: `${work.thread}/${its.id}`,
    above,
    thread: work.thread,
    kind,
    is,
    leads: NOWHERE!,
    title,
    detail: now && now !== title ? now : did,
    body: its.result ?? "",
    files: its.files,
    prs: [],
    pr: "",
    from: its.from_ms,
    ...(its.to_ms !== undefined && { to: its.to_ms }),
  };
};
const ofAHelper = (work: Work, its: WorkedHelper, above: number, part: Is): Box => {
  const goes = its.state === "going" || !isOverBy(its.to_ms);
  const is: Is = goes ? (part === "going" || part === "waits" ? "going" : "stopped") : its.state === "failed" ? "failed" : "done";
  return {
    id: `${work.thread}/${its.id}`,
    above,
    thread: work.thread,
    kind: "helper",
    is,
    leads: NOWHERE!,
    title: its.title || "Helper",
    detail: is === "going" && its.now ? doing(its.now) : "Helper",
    body: its.result ?? "",
    files: [],
    prs: [],
    pr: "",
    from: its.from_ms,
    ...(its.to_ms !== undefined && { to: its.to_ms }),
  };
};

const grown = () => {
  const all: Box[] = [];
  const below = new Map<string, Work[]>();
  const tops: Work[] = [];
  const above = (it: Work) => known.get(it.below ?? "");
  const isInACircle = (it: Work) => {
    let up = above(it);
    for (let left = items.length; up && left; left -= 1, up = above(up)) if (up === it) return true;
    return false;
  };
  for (const it of items) {
    const its = above(it);
    if (its && !isInACircle(it)) below.set(its.thread, [...(below.get(its.thread) ?? []), it]);
    else tops.push(it);
  }
  const takesIn = (work: Work, above: number) => {
    if (!isThen(work.from_ms)) return;
    const own = all.length;
    const box = ofAThread(work, above);
    all.push(box);
    const steps = work.parts
      .filter((it) => isThen(it.from_ms))
      .flatMap((it) => {
        const its = ofAPart(work, it, own, box.is);
        return [its, ...it.helpers.filter((it) => isThen(it.from_ms)).map((it) => ofAHelper(work, it, own, its.is))];
      })
      .sort((one, other) => one.from - other.from);
    const threads = (below.get(work.thread) ?? []).toSorted((one, other) => one.from_ms - other.from_ms);
    for (const it of threads) {
      while (steps[0] && steps[0].from <= it.from_ms) all.push(steps.shift()!);
      takesIn(it, own);
    }
    all.push(...steps);
  };
  for (const it of tops) takesIn(it, -1);
  return all;
};

const shown = (all: Box[]) => {
  const busy = all.map((it) => isBusy(it.is));
  for (let index = all.length - 1; index >= 0; index -= 1) {
    const it = all[index]!;
    const own = it.is === "asks" ? TO_YOU! : it.is === "failed" ? TO_A_FAILURE! : it.is === "going" ? TO_WORK! : NOWHERE!;
    it.leads = Math.max(it.leads, own);
    const above = all[it.above];
    if (!above) continue;
    above.leads = Math.max(above.leads, it.leads);
    if (busy[index]) busy[it.above] = true;
  }
  if (!only) return all;
  const places = new Map<number, number>();
  const those = all.filter((_, index) => busy[index] && places.set(index, places.size));
  for (const it of those) it.above = places.get(it.above) ?? -1;
  return those;
};

const family = (width = 0, height = 0): Family => ({ width, height, middle: 0, cards: [], groups: [], lines: [] });
const takesIn = (all: Family, other: Family, left: number, top: number) => {
  const moved = (it: Place) => ({ ...it, left: it.left + left, top: it.top + top });
  for (const [index, place] of other.cards) all.cards.push([index, moved(place)]);
  for (const group of other.groups) all.groups.push(moved(group));
  for (const line of other.lines) all.lines.push({ ...line, x: line.x + left, y: line.y + top });
  all.width = Math.max(all.width, left + other.width);
  all.height = Math.max(all.height, top + other.height);
};
const sideBySide = (all: Family[]) => {
  const wide = Math.max(...all.map((it) => it.width)) + BETWEEN!;
  const taken = all.reduce((sum, it) => sum + wide * (it.height + BETWEEN!), 0);
  const columns = Math.min(all.length, Math.max(1, Math.round(Math.sqrt(taken * WIDER_THAN_TALL!) / wide)));
  const bottoms = Array<number>(columns).fill(AROUND!);
  const group = family();
  for (const it of all) {
    const column = bottoms.indexOf(Math.min(...bottoms));
    const top = bottoms[column]!;
    takesIn(group, it, AROUND! + column * wide, top);
    bottoms[column] = top + it.height + BETWEEN!;
  }
  group.width += AROUND!;
  group.height += AROUND!;
  group.middle = group.height / 2;
  group.groups.unshift({ left: 0, top: 0, width: group.width, height: group.height });
  return group;
};
const arrange = () => {
  const below: number[][] = boxes.map(() => []);
  const tops: number[] = [];
  boxes.forEach(({ above }, index) => (below[above] ?? tops).push(index));
  const isAside = (index: number) => boxes[index]!.leads === NOWHERE;
  const familyOf = (index: number): Family => {
    const { width, height } = cards.get(boxes[index]!.id)!;
    const putsTogether = boxes[index]!.above < 0 || !isAside(index);
    const runs: number[][] = [];
    for (const it of below[index]!) {
      const last = runs.at(-1);
      if (last && isAside(last[0]!) && isAside(it)) last.push(it);
      else runs.push([it]);
    }
    const beside = family();
    const ends: [number, number][] = [];
    let top = 0;
    for (const run of runs) {
      const each = run.map(familyOf);
      for (const it of putsTogether && isAside(run[0]!) && run.length >= A_GROUP! ? [sideBySide(each)] : each) {
        ends.push([boxes[run[0]!]!.leads, top + it.middle]);
        takesIn(beside, it, 0, top);
        top += it.height + BETWEEN!;
      }
    }
    const leads = ends.some(([leads]) => leads !== NOWHERE);
    const those = ends.filter(([its]) => !leads || its !== NOWHERE).map(([, end]) => end);
    const halfway = those.length ? (those[0]! + those.at(-1)!) / 2 : 0;
    const middle = Math.max(halfway, height / 2);
    for (const [leads, end] of ends) beside.lines.push({ from: index, x: 0, y: end, leads });
    const whole = family(width, middle + height / 2);
    whole.middle = middle;
    whole.cards.push([index, { left: 0, top: middle - height / 2, width, height }]);
    if (ends.length) takesIn(whole, beside, width + BESIDE!, middle - halfway);
    return whole;
  };
  const all = family();
  let top = 0;
  for (const it of tops) {
    const its = familyOf(it);
    takesIn(all, its, 0, top);
    top += its.height + BETWEEN_FAMILIES!;
  }
  places = [];
  for (const [index, place] of all.cards) places[index] = place;
  groups = all.groups;
  leading = all.lines.sort((one, other) => one.leads - other.leads);
};

const mark = (is: Is) => make("span", `mark ${is}`, is === "going" || is === "waits" || is === "done" || is === "stopped" ? icon(is) : make("span", "dot"));
const tile = (kind: Kind) => make("span", `tile ${kind}`, icon(kind));
const amount = (look: string, sign: string, many: number) => (many > 0 ? [make("b", look, `${sign}${many}`)] : []);
const file = ({ path, added, removed }: Change, isWhole = false) => {
  const it = make("div", "file", make("span", "", isWhole ? path : nameOf(path)), ...amount("added", "+", added), ...amount("removed", "−", removed));
  it.title = path;
  return it;
};
const planBar = ({ done, doing, of }: NonNullable<Work["plan"]>) =>
  make("div", "plan", ...Array.from({ length: of }, (_, index) => make("i", index < done ? "done" : index < done + doing ? "doing" : "")));
const choicesOf = (choices: string[]) => (choices.length ? [make("div", "choices", ...choices.map((it) => make("span", "", it)))] : []);
const isDraft = ({ state, status }: Pr) => state === "draft" && status !== "conflicts";
const pullRequests = (prs: Pr[], many: string) => {
  const first = prs[0];
  if (!first) return [];
  const isFixed = !prs.some((it) => NEEDS_A_FIX.includes(it.status));
  const status = !many ? first.status : !isFixed ? "checks_fail" : first.state === "merged" ? "merged" : "open";
  const name = !many && isDraft(first) ? "pr_draft" : status === "merged" || status === "closed" || status === "conflicts" ? (`pr_${status}` as const) : status === "queued" || status === "merges_itself" ? "pr_queued" : "pr";
  const tone = NEEDS_A_FIX.includes(status) ? "failed" : status === "merged" ? "magenta" : status === "queued" ? "needs-you" : ["ready", "behind", "merges_itself"].includes(status) ? "green" : "quiet";
  const it = make("span", "pr", icon(name), many);
  it.style.setProperty("--tone", `var(--meh-${tone})`);
  return [it];
};
const lineOf = (it: Box) => (isQuiet(it.is) && it.body ? it.body : it.detail);
const aloud = (it: Box) => [it.title, SAYS[it.is], it.question?.text ?? it.detail].filter(Boolean).join(", ");

const draw = (it: Box) => {
  const says = it.question ? "" : lineOf(it);
  const names = make("span", "names", make("span", "title", it.title), ...(says ? [make("span", "detail", says)] : []));
  const card = make("button", `box ${it.kind === "thread" ? "is-thread" : ""} ${isQuiet(it.is) ? "is-quiet" : ""} ${it.question ? "asks" : ""}`, make("span", "head", tile(it.kind), names, ...pullRequests(it.prs, it.pr), mark(it.is)));
  if (it.question) card.append(make("span", "question", it.question.text), ...choicesOf(it.question.choices));
  else if (!isQuiet(it.is) && (it.files.length || it.body)) {
    const files = it.files.toReversed().map((its) => file(its));
    card.append(make("div", "well", ...files, ...(it.body ? [make("span", "body", it.body)] : [])));
  }
  if (it.plan) card.append(planBar(it.plan));
  card.setAttribute("aria-label", aloud(it));
  card.dataset["id"] = it.id;
  return card;
};

const measures = () => {
  const now = new Map<string, Card>();
  const fresh: Card[] = [];
  for (const it of boxes) {
    const { above: _, leads: __, from: ___, to: ____, ...looks } = it;
    const of = JSON.stringify(looks);
    const before = cards.get(it.id);
    const card = before?.of === of ? before : { of, element: draw(it), width: 0, height: 0 };
    if (card !== before) fresh.push(card);
    now.set(it.id, card);
  }
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement.dataset["id"] : undefined;
  const aside = make("div", "");
  aside.style.cssText = "position: absolute; visibility: hidden";
  aside.append(...fresh.map((it) => it.element));
  world.append(aside);
  for (const it of fresh) [it.width, it.height] = [it.element.offsetWidth, it.element.offsetHeight];
  aside.remove();
  for (const [id, it] of cards) if (now.get(id) !== it) it.element.remove();
  cards = now;
  return focused;
};

const middleOf = (it: Place) => it.top + it.height / 2;
const around = (all: Place[]): Place => {
  const left = Math.min(...all.map((it) => it.left));
  const top = Math.min(...all.map((it) => it.top));
  return { left, top, width: Math.max(...all.map((it) => it.left + it.width)) - left, height: Math.max(...all.map((it) => it.top + it.height)) - top };
};
const within = (value: number, least: number, most: number) => Math.min(most, Math.max(least, value));
const fits = (all: Place, least: number): View => {
  const wide = room.width - 2 * EDGE!;
  const tall = room.height - ABOVE! - BELOW!;
  const zoom = within(Math.min(wide / Math.max(1, all.width), tall / Math.max(1, all.height)), least, 1);
  return { x: EDGE! + wide / 2 - (all.left + all.width / 2) * zoom, y: ABOVE! + tall / 2 - middleOf(all) * zoom, zoom };
};
const zoomed = (from: View, by: number, { x, y }: Point): View => {
  const zoom = within(from.zoom * by, FARTHEST!, NEAREST!);
  const its = zoom / from.zoom;
  return { x: x - (x - from.x) * its, y: y - (y - from.y) * its, zoom };
};

const waysToWhatRuns = () => {
  const those = (is: (it: Box, index: number) => boolean) => boxes.flatMap((it, index) => (is(it, index) ? [index] : []));
  const goesBelow = new Set(boxes.filter((it) => it.is === "going").map((it) => it.above));
  const asks = boxes.findIndex((it) => it.is === "asks");
  const going = those((it, index) => it.is === "going" && !goesBelow.has(index));
  const newest = asks >= 0 ? asks : going.length ? going.reduce((one, other) => (boxes[other]!.from >= boxes[one]!.from ? other : one)) : boxes.length - 1;
  const last = boxes[newest]!;
  const agent = last.kind === "thread" ? newest : last.above;
  const its = (it: Box, index: number) => index === agent || it.above === agent;
  return [
    those(() => true),
    those((it) => it.above < 0 || isOpen(it.is)),
    those((it) => it.above >= 0 && isOpen(it.is)),
    those(its),
    those((it, index) => its(it, index) && isOpen(it.is)),
    [newest],
  ];
};

const saves = () => meh.keep({ view, keeps, ...(picked && { picked }), ...(only && { only }), ...(at !== undefined && { at }) });
const isStill = matchMedia("(prefers-reduced-motion: reduce)");
const movesTo = (to: View) => {
  if (view === START || isStill.matches) {
    [view, glide] = [to, undefined];
  } else glide = { from: view, to, began: performance.now() };
  shows();
};
const goesToWhatRuns = () => {
  if (!boxes.length || !room.width) return;
  const ways = waysToWhatRuns().filter((those) => those.length);
  const all = ways.map((those) => around(those.map((index) => places[index]!)));
  const its = all.find((it) => fits(it, FARTHEST!).zoom >= READABLE!) ?? all.at(-1)!;
  const to = fits(its, READABLE!);
  const last = places[ways.at(-1)![0]!]!;
  to.x -= Math.max(0, (last.left + last.width) * to.zoom + to.x - (room.width - EDGE!));
  movesTo(to);
};
const seesItAll = () => {
  if (boxes.length && room.width) movesTo(fits(around(places), FARTHEST!));
};

type Anchor = { id: string; at: Point } | undefined;
const onScreen = ({ x, y }: Point): Point => ({ x: x * view.zoom + view.x, y: y * view.zoom + view.y });
const anchor = (): Anchor => {
  const where = boxes.map(({ id }, index) => ({ id, at: onScreen({ x: places[index]!.left, y: middleOf(places[index]!) }) }));
  const far = ({ at }: { at: Point }) => Math.hypot(at.x - room.width / 2, at.y - room.height / 2);
  return where.find((it) => it.id === picked) ?? where.reduce<Anchor>((one, other) => (one && far(one) <= far(other) ? one : other), undefined);
};
const staysWith = (before: Anchor) => {
  const index = boxes.findIndex((it) => it.id === before?.id);
  if (!before || index < 0) return shows();
  const now = onScreen({ x: places[index]!.left, y: middleOf(places[index]!) });
  const moved = (it: View) => ({ ...it, x: it.x + before.at.x - now.x, y: it.y + before.at.y - now.y });
  view = moved(view);
  if (glide) glide = { ...glide, from: moved(glide.from), to: moved(glide.to) };
  shows();
};
const stays = (before?: Anchor) => {
  if (keeps === "runs") goesToWhatRuns();
  else if (keeps === "all") seesItAll();
  else staysWith(before);
};

const isNarrow = () => room.width < TIGHT!;
const bringsNear = (id: string) => {
  const place = places[boxes.findIndex((it) => it.id === id)];
  if (!place || !room.width) return;
  const taken = picked === undefined ? 0 : isNarrow() ? details.offsetHeight + 8 : DETAILS!;
  const [wide, tall] = isNarrow() ? [room.width, room.height - taken] : [room.width - taken, room.height];
  const from = onScreen({ x: place.left, y: place.top });
  const inside = (from: number, size: number, least: number, most: number) => {
    if (from < least || size > most - least) return least - from;
    return from + size > most ? most - from - size : 0;
  };
  const above = isNarrow() ? EDGE! : ABOVE!;
  const x = view.x + inside(from.x, place.width * view.zoom, EDGE!, wide - EDGE!);
  const y = view.y + inside(from.y, place.height * view.zoom, above, tall - EDGE!);
  if (x !== view.x || y !== view.y) movesTo({ x, y, zoom: view.zoom });
};

let colors = { ground: "", text: "", line: "", quiet: "", failed: "", you: "" };
const readsColors = () => {
  const style = getComputedStyle(document.documentElement);
  const of = (name: string) => style.getPropertyValue(`--meh-${name}`).trim();
  colors = { ground: of("background"), text: of("text"), line: of("line"), quiet: of("quiet"), failed: of("failed"), you: of("needs-you") };
};
const paper = (of: HTMLCanvasElement, { width, height }: { width: number; height: number }) => {
  const dense = devicePixelRatio;
  const [wide, tall] = [Math.round(width * dense), Math.round(height * dense)];
  if (of.width !== wide || of.height !== tall) [of.width, of.height] = [wide, tall];
  const pen = of.getContext("2d")!;
  pen.setTransform(dense, 0, 0, dense, 0, 0);
  pen.clearRect(0, 0, width, height);
  return pen;
};
const drawsLines = () => {
  const pen = paper(lines, room);
  const { zoom } = view;
  pen.fillStyle = colors.text;
  pen.globalAlpha = 0.025;
  for (const it of groups) {
    const { x, y } = onScreen({ x: it.left, y: it.top });
    pen.beginPath();
    pen.roundRect(x, y, it.width * zoom, it.height * zoom, 16 * zoom);
    pen.fill();
  }
  pen.globalAlpha = 1;
  pen.lineWidth = Math.max(0.6, 1.6 * zoom);
  const dash = Math.max(2, 5 * zoom);
  for (const line of leading) {
    const place = places[line.from]!;
    const from = onScreen({ x: place.left + place.width, y: middleOf(place) });
    const to = onScreen(line);
    if (Math.max(from.y, to.y) < 0 || Math.min(from.y, to.y) > room.height || to.x < 0 || from.x > room.width) continue;
    pen.setLineDash(line.leads === TO_WORK ? [dash, dash] : []);
    pen.strokeStyle = [colors.line, colors.quiet, colors.failed, colors.you][line.leads]!;
    const halfway = from.x + (to.x - from.x) / 2;
    pen.beginPath();
    pen.moveTo(from.x, from.y);
    pen.bezierCurveTo(halfway, from.y, halfway, to.y, to.x, to.y);
    pen.stroke();
  }
};
const drawsWhatsNear = () => {
  const { x, y, zoom } = view;
  const near = (it: Place) =>
    (it.left + it.width) * zoom + x > -NEAR! && it.left * zoom + x < room.width + NEAR! && (it.top + it.height) * zoom + y > -NEAR! && it.top * zoom + y < room.height + NEAR!;
  const wanted: HTMLElement[] = [];
  boxes.forEach(({ id }, index) => {
    const place = places[index]!;
    const { element } = cards.get(id)!;
    if (!near(place) && element !== document.activeElement) return;
    element.style.translate = `${place.left}px ${place.top}px`;
    element.classList.toggle("is-picked", id === picked);
    wanted.push(element);
  });
  const those = new Set(wanted);
  for (const it of [...world.children]) if (!those.has(it as HTMLElement)) it.remove();
  let hasMoved = false;
  wanted.forEach((it, index) => {
    if (world.children[index] === it) return;
    world.insertBefore(it, world.children[index] ?? null);
    hasMoved = true;
  });
  if (hasMoved) for (const it of world.getAnimations({ subtree: true })) it.startTime = 0;
};
const eases = (part: number) => {
  let [low, high] = [0, 1];
  const curve = (at: number, one: number, two: number) => 3 * at * (1 - at) ** 2 * one + 3 * at * at * (1 - at) * two + at ** 3;
  for (let left = 14; left; left -= 1) {
    const middle = (low + high) / 2;
    if (curve(middle, 0.2, 0.2) < part) low = middle;
    else high = middle;
  }
  return curve(low, 0.8, 1);
};
let isAsked = false;
const shows = () => {
  if (isAsked) return;
  isAsked = true;
  requestAnimationFrame((now) => {
    isAsked = false;
    if (glide) {
      const { from, to, began } = glide;
      const part = within((now - began) / GLIDE_MS!, 0, 1);
      const eased = eases(part);
      const between = (one: number, other: number) => one + (other - one) * eased;
      view = part === 1 ? to : { x: between(from.x, to.x), y: between(from.y, to.y), zoom: between(from.zoom, to.zoom) };
      if (part === 1) glide = undefined;
    }
    let apart = DOTS! * view.zoom;
    while (apart < DOTS_AT_LEAST!) apart *= 2;
    graph.style.backgroundSize = `${apart}px ${apart}px`;
    graph.style.backgroundPosition = `${view.x}px ${view.y}px`;
    world.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.zoom})`;
    drawsWhatsNear();
    drawsLines();
    if (glide) shows();
    else saves();
  });
};

const spansOf = (it: Work) => (it.spans.length ? it.spans : [{ is: "working" as const, from_ms: it.from_ms, ...(it.to_ms !== undefined && { to_ms: it.to_ms }) }]);
let began = 0;
let until = 1;
const partOf = (ms: number) => within((ms - began) / Math.max(1, until - began), 0, 1);
const drawsTime = () => {
  const all = items.map(spansOf).sort((one, other) => one[0]!.from_ms - other[0]!.from_ms);
  const isGone = !all.length;
  if (time.hidden !== isGone) time.hidden = isGone;
  if (isGone) return;
  until = Date.now();
  began = Math.min(until, all[0]![0]!.from_ms);
  const [width, height] = [time.clientWidth, time.clientHeight];
  const wide = width - HANDLE!;
  const pen = paper(strip, { width, height });
  const lanes: number[] = [];
  const bar = (left: number, top: number, width: number, height: number, round: number) => {
    pen.beginPath();
    pen.roundRect(left, top, width, height, round);
    pen.fill();
  };
  for (const spans of all) {
    const free = lanes.findIndex((ends) => ends + (until - began) / APART! <= spans[0]!.from_ms);
    const lane = free >= 0 ? free : lanes.length < LANES! ? lanes.length : lanes.indexOf(Math.min(...lanes));
    lanes[lane] = Math.max(lanes[lane] ?? 0, spans.at(-1)!.to_ms ?? until);
    for (const { is, from_ms, to_ms } of spans) {
      const from = partOf(from_ms);
      pen.fillStyle = is === "asking" ? colors.you : to_ms === undefined ? colors.quiet : colors.line;
      bar(HANDLE! / 2 + from * wide, 3 + lane * LANE!, Math.max(2, (partOf(to_ms ?? until) - from) * wide), 3, 1.5);
    }
  }
  const part = at === undefined ? 1 : partOf(at);
  const x = HANDLE! / 2 + part * wide;
  pen.fillStyle = colors.text;
  bar(x - 1, 0, 2, height, 1);
  bar(x - HANDLE! / 2, (height - HANDLE!) / 2, HANDLE!, HANDLE!, HANDLE! / 2);
  label.textContent = at === undefined ? "" : clock(at);
  label.style.left = part > 0.5 ? "auto" : `${x + HANDLE!}px`;
  label.style.right = part > 0.5 ? `${width - x + HANDLE!}px` : "auto";
  time.setAttribute("aria-valuenow", `${Math.round(part * 100)}`);
  time.setAttribute("aria-valuetext", at === undefined ? "Now" : clock(at));
};

const took = (it: Box) => {
  if (it.is === "going") return `Running for ${span((at ?? Date.now()) - it.from)}`;
  if (it.is === "asks" || it.is === "waits") return upper(SAYS[it.is]);
  return it.to !== undefined ? `Took ${span(it.to - it.from)}` : it.is === "failed" ? "Failed" : "";
};
let told = new Map<string, { of: string; its?: Details }>();
const asks = async (thread: string) => {
  const work = known.get(thread);
  if (!work) return;
  const of = JSON.stringify(work);
  const before = told.get(thread);
  if (before?.of === of) return;
  told.set(thread, { of, ...(before?.its && { its: before.its }) });
  try {
    told.set(thread, { of, its: await meh.details(thread) });
  } catch {
    told.delete(thread);
  }
  tells();
};
const text = (look: string, words: string | undefined) => (words ? [make("div", look, words)] : []);
const aboutSteps = (steps: WorkedStep[], omitted = 0) => {
  const all = steps.map((it) => {
    const kind = OF_A_STEP[it.kind];
    const row = make("div", `step ${kind} ${it.failed ? "has-failed" : ""}`, icon(kind), make("span", "", it.about ?? it.what), make("i", "", long(it)));
    row.title = it.what;
    return row;
  });
  return all.length || omitted ? [make("div", "", ...(omitted ? [make("div", "step quiet", count(omitted, "earlier step"))] : []), ...all)] : [];
};
const aboutAStep = (it: Box, its: PartDetails | HelperDetails | undefined) => {
  const steps = its?.steps.filter((step) => isThen(step.from_ms)) ?? [];
  const files = (its && "files" in its ? its.files : it.files).toReversed();
  return [
    ...text("bubble", its && "asked" in its ? its.asked : undefined),
    ...text("quiet", steps.length ? "" : it.detail),
    ...text("text", it.body),
    ...(files.length ? [make("div", "", ...files.map((its) => file(its, true)))] : []),
    ...aboutSteps(steps, its?.omitted_steps),
  ];
};
const aboutAThread = (it: Box, its: Details | undefined) => {
  const plan = it.plan && its?.plan.length ? [make("ul", "todo", ...its.plan.map(({ text, status }) => make("li", status, text)))] : [];
  const question = it.question && (its?.question ?? it.question);
  return [
    ...(it.plan ? [planBar(it.plan)] : []),
    ...plan,
    ...text("quiet", it.is === "waits" || it.is === "failed" ? it.detail : ""),
    ...text("bubble", its?.asked),
    ...text("text", question ? "" : (its?.answer ?? its?.problem ?? it.body)),
    ...text("quiet", its?.omitted_parts ? count(its.omitted_parts, "earlier step") : ""),
    ...(question ? [make("div", "text", question.text), ...choicesOf(question.choices)] : []),
  ];
};
let isTold = "";
const tells = () => {
  const it = boxes.find((it) => it.id === picked);
  details.hidden = !it;
  if (!it) {
    isTold = "";
    return details.replaceChildren();
  }
  const its = told.get(it.thread)?.its;
  const inside = its?.parts.flatMap((part): (PartDetails | HelperDetails)[] => [part, ...part.helpers]).find((part) => `${it.thread}/${part.id}` === it.id);
  const now = JSON.stringify([it, took(it), it.kind === "thread" ? its : inside]);
  if (now === isTold) return;
  isTold = now;
  const before = details.dataset["id"] === it.id ? details.querySelector(".about") : null;
  const scrolled = before?.scrollTop ?? 0;
  const had = document.activeElement?.getAttribute("aria-label");
  const isInside = details.contains(document.activeElement);
  const about = make("div", "about", ...(it.kind === "thread" ? aboutAThread(it, its) : aboutAStep(it, inside)));
  const opens = it.kind === "thread" ? [button("tool", "Open the thread", () => void meh.open({ thread: it.thread }).catch(() => {}), icon("open"))] : [];
  const closes = button("tool", "Close", () => picks(undefined), icon("close"));
  const names = make("div", "names", make("div", "title", it.title), make("div", "took", mark(it.is), took(it)));
  details.replaceChildren(make("div", "head", tile(it.kind), names, make("div", "ways", ...opens, closes)), about);
  details.dataset["id"] = it.id;
  about.tabIndex = 0;
  about.scrollTop = scrolled;
  if (isInside) [...details.querySelectorAll<HTMLElement>("button")].find((it) => it.ariaLabel === had)?.focus();
};
const picks = (id: string | undefined) => {
  const before = picked;
  picked = id === before ? undefined : id;
  const it = boxes.find((it) => it.id === picked);
  if (it) void asks(it.thread);
  tells();
  if (it) {
    keeps = "still";
    bringsNear(it.id);
  } else if (before && details.contains(document.activeElement)) cards.get(before)?.element.focus({ preventScroll: true });
  shows();
};

const takes = () => {
  const before = room.width && boxes.length ? anchor() : undefined;
  boxes = shown(grown());
  const focused = measures();
  arrange();
  if (picked && !boxes.some((it) => it.id === picked)) picked = undefined;
  tells();
  drawsTime();
  stays(before);
  if (focused && document.activeElement === document.body) cards.get(focused)?.element.focus({ preventScroll: true });
};

const TOOLS: [keyof typeof ICONS, string, () => void][] = [
  ["only", "Only what runs", () => ((only = !only), runs())],
  ["find", "Go to what runs (J)", () => runs()],
  ["whole", "See it all (0)", () => all()],
];
const runs = () => {
  [keeps, at] = ["runs", undefined];
  tools.firstElementChild!.setAttribute("aria-pressed", `${only}`);
  takes();
};
const all = () => {
  keeps = "all";
  seesItAll();
};
const zooms = (by: number, where: Point = { x: room.width / 2, y: room.height / 2 }) => {
  [view, glide, keeps] = [zoomed(view, by, where), undefined, "still"];
  shows();
};
const nudges = (x: number, y: number) => {
  [view, glide, keeps] = [{ ...view, x: view.x + x, y: view.y + y }, undefined, "still"];
  shows();
};
const KEYS: Record<string, () => void> = {
  j: runs,
  "0": all,
  "+": () => zooms(STEP!),
  "=": () => zooms(STEP!),
  "-": () => zooms(1 / STEP!),
  ArrowLeft: () => nudges(NUDGE!, 0),
  ArrowRight: () => nudges(-NUDGE!, 0),
  ArrowUp: () => nudges(0, NUDGE!),
  ArrowDown: () => nudges(0, -NUDGE!),
};
const showsWhen = (part: number) => {
  const to = part < NOW_FROM! ? Math.floor(began + (until - began) * within(part, 0, 1)) : undefined;
  if (to === at) return;
  [at, keeps] = [to, "runs"];
  takes();
};

document.addEventListener("keydown", (event) => {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  if (event.key === "Escape" && picked) {
    event.preventDefault();
    return picks(undefined);
  }
  if (event.target instanceof Element && event.target.closest(".about")) return;
  const by = { ArrowLeft: -0.01, ArrowDown: -0.01, ArrowRight: 0.01, ArrowUp: 0.01 }[event.key];
  if (event.target === time && by) {
    event.preventDefault();
    return showsWhen((at === undefined ? 1 : partOf(at)) + by);
  }
  const does = KEYS[event.key];
  if (!does) return;
  event.preventDefault();
  does();
});

const fingers = new Map<number, Point>();
let held: { fingers: Point[]; view: View } | undefined;
let hasMoved = false;
let last = { id: "", when: 0 };
const isOnTop = (event: Event) => event.target instanceof Element && !!event.target.closest("#tools, #details");
const pointOf = (event: MouseEvent): Point => {
  const { left, top } = graph.getBoundingClientRect();
  return { x: event.clientX - left, y: event.clientY - top };
};
const holds = () => {
  held = fingers.size ? { fingers: [...fingers.values()], view } : undefined;
  graph.classList.toggle("is-held", !!held && hasMoved);
};
graph.addEventListener("pointerdown", (event) => {
  if (event.button !== 0 || isOnTop(event)) return;
  if (!fingers.size) hasMoved = false;
  fingers.set(event.pointerId, pointOf(event));
  glide = undefined;
  holds();
});
graph.addEventListener("pointermove", (event) => {
  if (!held || !fingers.has(event.pointerId)) return;
  fingers.set(event.pointerId, pointOf(event));
  const [one, other] = [...fingers.values()];
  const [from, also] = held.fingers;
  if (!one || !from) return;
  if (!hasMoved && !other && Math.hypot(one.x - from.x, one.y - from.y) < DRAGS_AFTER!) return;
  if (!hasMoved) {
    hasMoved = true;
    for (const id of fingers.keys()) graph.setPointerCapture(id);
    graph.classList.add("is-held");
  }
  keeps = "still";
  if (other && also) {
    const [near, before] = [middleBetween(one, other), middleBetween(from, also)];
    const by = Math.hypot(one.x - other.x, one.y - other.y) / Math.max(1, Math.hypot(from.x - also.x, from.y - also.y));
    const its = zoomed(held.view, by, before);
    view = { ...its, x: its.x + near.x - before.x, y: its.y + near.y - before.y };
  } else view = { ...held.view, x: held.view.x + one.x - from.x, y: held.view.y + one.y - from.y };
  shows();
});
const middleBetween = (one: Point, other: Point): Point => ({ x: (one.x + other.x) / 2, y: (one.y + other.y) / 2 });
for (const over of ["pointerup", "pointercancel"] as const) {
  graph.addEventListener(over, (event) => {
    if (fingers.delete(event.pointerId)) holds();
  });
}
world.addEventListener("click", (event) => {
  if (hasMoved && event.detail) return;
  const id = event.target instanceof Element ? event.target.closest<HTMLElement>(".box")?.dataset["id"] : undefined;
  const it = boxes.find((it) => it.id === id);
  if (!it) return;
  const isTwice = last.id === it.id && event.timeStamp - last.when < TWICE_MS!;
  last = { id: it.id, when: event.timeStamp };
  if (isTwice && it.kind === "thread") void meh.open({ thread: it.thread }).catch(() => {});
  else picks(it.id);
});
world.addEventListener("focusin", ({ target }) => {
  if (target instanceof HTMLElement && target.matches(":focus-visible")) bringsNear(target.dataset["id"] ?? "");
});
graph.addEventListener("scroll", () => graph.scrollTo(0, 0));
graph.addEventListener(
  "wheel",
  (event) => {
    if (isOnTop(event)) return;
    event.preventDefault();
    const by = event.deltaMode === event.DOM_DELTA_LINE ? event.deltaY * 20 : event.deltaY;
    zooms(Math.exp(within(-by / (event.ctrlKey ? PINCH! : WHEEL!), -0.5, 0.5)), pointOf(event));
  },
  { passive: false },
);
type Pinches = MouseEvent & { scale: number };
let pinched: View | undefined;
graph.addEventListener("gesturestart", (event) => {
  event.preventDefault();
  if (!fingers.size) pinched = view;
});
graph.addEventListener("gesturechange", (event) => {
  event.preventDefault();
  if (!pinched || fingers.size) return;
  view = pinched;
  zooms((event as Pinches).scale, pointOf(event as Pinches));
});
graph.addEventListener("gestureend", () => (pinched = undefined));

const slides = (event: PointerEvent) => {
  const { left, width } = time.getBoundingClientRect();
  showsWhen((event.clientX - left - HANDLE! / 2) / Math.max(1, width - HANDLE!));
};
time.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  time.setPointerCapture(event.pointerId);
  slides(event);
});
time.addEventListener("pointermove", (event) => time.hasPointerCapture(event.pointerId) && slides(event));

tools.append(...TOOLS.map(([name, label, does]) => button("tool", label, does, icon(name))));
tools.firstElementChild!.setAttribute("aria-pressed", `${only}`);
new ResizeObserver(([entry]) => {
  const { width, height } = entry!.contentRect;
  if (width === room.width && height === room.height) return;
  room = { width, height };
  document.body.classList.toggle("is-narrow", isNarrow());
  if (!items.length) return;
  drawsTime();
  if (keeps !== "still") view = START;
  stays();
}).observe(graph);

meh.draws(({ threads }) => {
  items = threads?.items ?? [];
  known = new Map(items.map((it) => [it.thread, it]));
  readsColors();
  const it = picked?.split("/")[0];
  if (it) void asks(it);
  takes();
});
