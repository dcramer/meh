import type { ActivityGroup, ActivityGroupDetails, ActivityStep, Change, Meh, Subagent, SubagentDetails, ThreadActivity, ThreadDetails } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

type Kind = "thread" | "edits" | "runs" | "reads" | "uses" | "subagent";
type BoxState = "running" | "needs-you" | "failed" | "waiting" | "unread" | "done" | "stopped";
type CurrentStep = NonNullable<ActivityGroup["current_step"]>;
type StepKind = CurrentStep["kind"];
type PullRequest = ThreadActivity["pull_requests"][number];
type Rect = { left: number; top: number; width: number; height: number };
type Point = { x: number; y: number };
type View = Point & { zoom: number };
type FollowMode = "running" | "all" | "none";
type SavedState = { view: View; follow: FollowMode; selected?: string; activeOnly?: true; time?: number };
type Box = {
  id: string;
  parent: number;
  thread: string;
  kind: Kind;
  state: BoxState;
  priority: number;
  title: string;
  detail: string;
  body: string;
  files: Change[];
  question?: NonNullable<ThreadActivity["question"]>;
  plan?: NonNullable<ThreadActivity["plan"]>;
  pullRequests: PullRequest[];
  pullRequestCount: string;
  startedAt: number;
  endedAt?: number;
};
type Card = { key: string; element: HTMLElement; width: number; height: number };
type Edge = { from: number; x: number; y: number; priority: number };
type Layout = { width: number; height: number; centerY: number; rects: [number, Rect][]; groups: Rect[]; edges: Edge[] };

const [NO_PRIORITY, RUNNING, FAILED, NEEDS_YOU] = [0, 1, 2, 3];
const [COLUMN_GAP, ROW_GAP, TREE_GAP, GROUP_PADDING, MIN_GROUP_SIZE, GROUP_ASPECT] = [62, 14, 40, 12, 3, 1.5];
const [MAX_ZOOM, MIN_ZOOM, READABLE_ZOOM, ZOOM_STEP, PAN_STEP, WHEEL_DIVISOR, PINCH_DIVISOR] = [1.5, 0.02, 0.8, 1.3, 80, 300, 100];
const [MARGIN, MARGIN_TOP, MARGIN_BOTTOM, ANIMATION_MS] = [16, 44, 44, 260];
const [GRID_SIZE, MIN_GRID_SIZE, RENDER_MARGIN, DRAG_THRESHOLD, DOUBLE_CLICK_MS] = [22, 14, 160, 6, 400];
const [NARROW_WIDTH, DETAILS_WIDTH] = [460, 308];
const [LANE_HEIGHT, MAX_LANES, LANE_GAP_DIVISOR, HANDLE_SIZE, NOW_THRESHOLD] = [3.6, 8, 120, 10, 0.993];
const [MINUTE, HOUR, DAY] = [60_000, 3_600_000, 86_400_000];

const ICONS = {
  thread: "M12 5v14M18.065 8.496l-12.125 7M5.94 8.504l12.125 7",
  edits: "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4",
  runs: "M12 19h8M4 17l6-6-6-6",
  reads: "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2zM14 2v5a1 1 0 0 0 1 1h5M10 9H8M16 13H8M16 17H8",
  subagent: "M12 8V4H8M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2zM2 14h2M20 14h2M15 13v2M9 13v2",
  uses: "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z",
  running: "M1.6 12a10.4 10.4 0 1 0 20.8 0a10.4 10.4 0 1 0-20.8 0",
  waiting: "M8.786 2.109A10.4 10.4 0 0 1 15.214 2.109M18.959 4.271A10.4 10.4 0 0 1 22.173 9.838M22.173 14.162A10.4 10.4 0 0 1 18.959 19.729M15.214 21.891A10.4 10.4 0 0 1 8.786 21.891M5.041 19.729A10.4 10.4 0 0 1 1.827 14.162M1.827 9.838A10.4 10.4 0 0 1 5.041 4.271",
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
const STATE_LABELS: Record<BoxState, string> = { running: "running", "needs-you": "needs you", failed: "failed", waiting: "waiting", unread: "unread", done: "done", stopped: "stopped" };
const FAILING_STATUSES: PullRequest["status"][] = ["conflicts", "checks_failed", "changes_requested", "dequeued"];
const KIND_OF_STEP: Record<StepKind, Kind> = { read: "reads", search: "reads", edit: "edits", run: "runs", other: "uses" };

const byId = <Of extends HTMLElement>(id: string) => document.getElementById(id) as Of;
const [graph, world, tools, details, time] = [byId("graph"), byId("world"), byId("tools"), byId("details"), byId("time")];
const lines = byId<HTMLCanvasElement>("lines");
const timelineCanvas = time.querySelector("canvas")!;
const timelineLabel = time.querySelector("span")!;

const make = (name: string, className: string, ...inside: (Node | string)[]) => {
  const it = document.createElement(name);
  it.className = className;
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
const button = (className: string, name: string, onClick: () => void, ...inside: (Node | string)[]) => {
  const it = make("button", className, ...inside);
  it.title = name;
  it.setAttribute("aria-label", name);
  it.addEventListener("click", onClick);
  return it;
};

const count = (many: number, what: string) => `${many} ${what}${many === 1 ? "" : "s"}`;
const joinList = (all: string[]) => (all.length < 2 ? (all[0] ?? "") : `${all.slice(0, -1).join(", ")} and ${all.at(-1)}`);
const capitalize = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
const fileName = (path: string) => path.split(/[/\\]/).at(-1) || path;
const formatTime = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const formatDuration = (ms: number) => {
  if (ms < 90 * MINUTE) return count(Math.max(1, Math.floor(ms / MINUTE)), "minute");
  return ms < 2 * DAY ? count(Math.round(ms / HOUR), "hour") : count(Math.round(ms / DAY), "day");
};
const stepDuration = ({ started_ms, ended_ms }: ActivityStep) => {
  if (ended_ms === undefined || !hasEnded(ended_ms)) return "now";
  const ms = ended_ms - started_ms;
  if (ms < 1000) return "";
  return ms < MINUTE ? `${Math.floor(ms / 1000)}s` : `${Math.floor(ms / MINUTE)}m`;
};

const describeStep = ({ kind, target, description }: CurrentStep) => {
  if (description) return description;
  if (kind === "run") return "Running a command";
  if (kind === "other") return target;
  return kind === "search" ? `Searching for ${target}` : `${kind === "read" ? "Reading" : "Editing"} ${fileName(target)}`;
};
const fileCount = (it: ActivityGroup) => it.files.length + it.omitted_files;
const groupTitle = (it: ActivityGroup) => {
  const of = (kind: StepKind) => it.step_counts.find((step) => step.kind === kind);
  const phrase = (verb: string, amount: number, one: string, what: string) => {
    if (it.omitted_steps) return `${verb} ${what}s`;
    return amount === 1 ? `${verb} ${one}` : `${verb} ${count(amount, what)}`;
  };
  const [ran, read, searched, other] = [of("run"), of("read"), of("search"), of("other")];
  const last = it.files.at(-1);
  if (last) return phrase("Changed", fileCount(it), fileName(last.path), "file");
  if (ran) return ran.last.description ?? "Ran commands";
  if (read) return phrase("Read", read.count, fileName(read.last.target), "file");
  if (searched) return phrase("Searched for", searched.count, searched.last.target, "thing");
  return other?.last.target ?? "";
};
const groupSummary = (it: ActivityGroup, isOver: boolean) => {
  const amountOf = (kind: StepKind) => it.step_counts.find((step) => step.kind === kind)?.count ?? 0;
  const files = fileCount(it);
  const changed = files === 0 ? Math.min(amountOf("edit"), 1) : files <= 3 && !isOver ? 0 : files;
  const phrase = (verb: string, amount: number, what: string) => (amount ? [`${verb} ${it.omitted_steps ? `${what}s` : count(amount, what)}`] : []);
  const phrases = [phrase("read", amountOf("read"), "file"), amountOf("search") ? ["searched"] : [], phrase("changed", changed, "file"), phrase("ran", amountOf("run"), "command"), phrase("used", amountOf("other"), "tool")];
  return capitalize(joinList(phrases.flat()));
};

const currentState = (activity: ThreadActivity): BoxState => {
  switch (activity.state) {
    case "needs_you":
      return "needs-you";
    case "failed":
      return "failed";
    case "working":
      return "running";
    case "later":
      return "waiting";
    case "unread":
      return activity.failed ? "failed" : "unread";
    case "quiet":
      return activity.failed ? "failed" : activity.stopped ? "stopped" : "done";
  }
};
const isOpen = (state: BoxState) => state === "running" || state === "needs-you" || state === "waiting" || state === "failed";
const isActive = (state: BoxState) => state === "running" || state === "needs-you";
const isQuiet = (state: BoxState) => state === "done" || state === "stopped" || state === "unread";

let items: ThreadActivity[] = [];
let threadsById = new Map<string, ThreadActivity>();
let boxes: Box[] = [];
let rects: Rect[] = [];
let groupRects: Rect[] = [];
let edges: Edge[] = [];
let cards = new Map<string, Card>();
let canvasSize = { width: 0, height: 0 };
const INITIAL_VIEW: View = { x: MARGIN, y: MARGIN_TOP, zoom: 1 };
const savedState = meh.state as SavedState | undefined;
let view = savedState?.view ?? INITIAL_VIEW;
let follow = savedState?.follow ?? "running";
let selected = savedState?.selected;
let activeOnly = savedState?.activeOnly ?? false;
let selectedTime = savedState?.time;
let animation: { from: View; to: View; startedAt: number } | undefined;

const hasStarted = (from: number) => selectedTime === undefined || from <= selectedTime;
const hasEnded = (to: number | undefined) => to !== undefined && (selectedTime === undefined || to <= selectedTime);

const stateAt = (activity: ThreadActivity): BoxState => {
  const current = currentState(activity);
  if (selectedTime === undefined) return current;
  if (!activity.intervals.length) return hasEnded(activity.ended_ms) ? current : "running";
  const interval = activity.intervals.find((it) => it.started_ms <= selectedTime! && (it.ended_ms === undefined || selectedTime! < it.ended_ms));
  if (interval) return interval.state === "asking" ? "needs-you" : "running";
  return activity.intervals.some((it) => it.started_ms > selectedTime!) ? "waiting" : current;
};

const waitingText = ({ waiting_on, resumes_ms }: ThreadActivity) => {
  for (const it of waiting_on) {
    if (it.kind === "checks") return "Waits for its checks";
    if (it.kind === "review") return "Waits for a review";
    if (it.kind === "other") return `Waits for ${it.text}`;
    if (it.kind !== "threads") continue;
    const titles = it.threads.map((thread) => threadsById.get(thread)?.title ?? "another thread");
    if (!titles.length) return "Waits for other threads";
    return `Waits for ${titles.length <= 3 ? joinList(titles) : `${titles.slice(0, 2).join(", ")} and ${titles.length - 2} more`}`;
  }
  if (resumes_ms !== undefined) return `Until ${formatTime(resumes_ms)}`;
  return waiting_on[0]?.kind === "queue" ? "Queued" : waiting_on.length ? "Paused" : "";
};
const detailText = (activity: ThreadActivity, state: BoxState) => {
  if (selectedTime !== undefined) return "";
  if (activity.offline) return "Offline";
  if (state === "needs-you") {
    if (activity.sign_in_to) return `Sign in to ${activity.sign_in_to}`;
    return activity.needs === "message" ? "Needs a message" : "";
  }
  if (state === "failed") return activity.problem ?? "";
  if (state === "waiting") return waitingText(activity);
  return state === "running" ? (activity.groups.at(-1)?.title ?? "") : "";
};
const countLabel = (all: PullRequest[], omitted: number) => (all.length + omitted > 1 ? `${all.length + omitted}` : "");

const threadBox = (activity: ThreadActivity, parent: number): Box => {
  const state = stateAt(activity);
  const isNow = selectedTime === undefined;
  return {
    id: activity.thread,
    parent,
    thread: activity.thread,
    kind: "thread",
    state,
    priority: NO_PRIORITY!,
    title: activity.title,
    detail: detailText(activity, state),
    body: isNow && (state === "done" || state === "unread") ? (activity.answer ?? "") : "",
    files: [],
    pullRequests: isNow ? activity.pull_requests : [],
    pullRequestCount: countLabel(activity.pull_requests, activity.omitted_pull_requests),
    startedAt: activity.started_ms,
    ...(isNow && activity.needs === "answer" && activity.question && { question: activity.question }),
    ...(isNow && isOpen(state) && activity.plan && { plan: activity.plan }),
    ...(activity.ended_ms !== undefined && { endedAt: activity.ended_ms }),
  };
};
const groupBox = (activity: ThreadActivity, group: ActivityGroup, parent: number, threadState: BoxState): Box => {
  const has = (kind: StepKind) => group.step_counts.some((step) => step.kind === kind);
  const isUnfinished = group.state === "running" || !hasEnded(group.ended_ms);
  const state: BoxState = isUnfinished ? (threadState === "needs-you" ? "waiting" : threadState === "running" ? "running" : "stopped") : threadState === "failed" && group.state === "failed" ? "failed" : "done";
  const kind: Kind = group.files.length || has("edit") ? "edits" : has("run") ? "runs" : has("read") || has("search") || group.subagents.length ? "reads" : "uses";
  const step = state === "running" && selectedTime === undefined && group.current_step ? describeStep(group.current_step) : "";
  const summary = state === "running" && selectedTime !== undefined ? "" : groupSummary(group, isQuiet(state));
  const isToday = selectedTime === undefined || !isUnfinished;
  const name = group.title ?? groupTitle(group);
  const title = name || step || "Started a helper";
  return {
    id: `${activity.thread}/${group.id}`,
    parent,
    thread: activity.thread,
    kind,
    state,
    priority: NO_PRIORITY!,
    title,
    detail: step && step !== title ? step : summary,
    body: isToday ? (group.result ?? "") : "",
    files: isToday ? group.files : [],
    pullRequests: [],
    pullRequestCount: "",
    startedAt: group.started_ms,
    ...(group.ended_ms !== undefined && { endedAt: group.ended_ms }),
  };
};
const subagentBox = (activity: ThreadActivity, subagent: Subagent, parent: number, groupState: BoxState): Box => {
  const isUnfinished = subagent.state === "running" || !hasEnded(subagent.ended_ms);
  const state: BoxState = isUnfinished ? (groupState === "running" || groupState === "waiting" ? "running" : "stopped") : subagent.state === "failed" ? "failed" : "done";
  return {
    id: `${activity.thread}/${subagent.id}`,
    parent,
    thread: activity.thread,
    kind: "subagent",
    state,
    priority: NO_PRIORITY!,
    title: subagent.title || "Helper",
    detail: state === "running" && selectedTime === undefined && subagent.current_step ? describeStep(subagent.current_step) : "Helper",
    body: selectedTime === undefined || !isUnfinished ? (subagent.result ?? "") : "",
    files: [],
    pullRequests: [],
    pullRequestCount: "",
    startedAt: subagent.started_ms,
    ...(subagent.ended_ms !== undefined && { endedAt: subagent.ended_ms }),
  };
};

const createBoxes = () => {
  const all: Box[] = [];
  const children = new Map<string, ThreadActivity[]>();
  const roots: ThreadActivity[] = [];
  const parentOf = (it: ThreadActivity) => threadsById.get(it.parent ?? "");
  const isInCycle = (it: ThreadActivity) => {
    let ancestor = parentOf(it);
    for (let left = items.length; ancestor && left; left -= 1, ancestor = parentOf(ancestor)) if (ancestor === it) return true;
    return false;
  };
  for (const it of items) {
    const its = parentOf(it);
    if (its && !isInCycle(it)) children.set(its.thread, [...(children.get(its.thread) ?? []), it]);
    else roots.push(it);
  }
  const addThread = (activity: ThreadActivity, parent: number) => {
    if (!hasStarted(activity.started_ms)) return;
    const index = all.length;
    const box = threadBox(activity, parent);
    all.push(box);
    const steps = activity.groups
      .filter((it) => hasStarted(it.started_ms))
      .flatMap((it) => {
        const its = groupBox(activity, it, index, box.state);
        return [its, ...it.subagents.filter((it) => hasStarted(it.started_ms)).map((it) => subagentBox(activity, it, index, its.state))];
      })
      .sort((one, other) => one.startedAt - other.startedAt);
    const threads = (children.get(activity.thread) ?? []).toSorted((one, other) => one.started_ms - other.started_ms);
    for (const it of threads) {
      while (steps[0] && steps[0].startedAt <= it.started_ms) all.push(steps.shift()!);
      addThread(it, index);
    }
    all.push(...steps);
  };
  for (const it of roots) addThread(it, -1);
  return all;
};

const prioritize = (all: Box[]) => {
  const isBusy = all.map((it) => isActive(it.state));
  for (let index = all.length - 1; index >= 0; index -= 1) {
    const it = all[index]!;
    const own = it.state === "needs-you" ? NEEDS_YOU! : it.state === "failed" ? FAILED! : it.state === "running" ? RUNNING! : NO_PRIORITY!;
    it.priority = Math.max(it.priority, own);
    const parent = all[it.parent];
    if (!parent) continue;
    parent.priority = Math.max(parent.priority, it.priority);
    if (isBusy[index]) isBusy[it.parent] = true;
  }
  if (!activeOnly) return all;
  const newIndexes = new Map<number, number>();
  const active = all.filter((_, index) => isBusy[index] && newIndexes.set(index, newIndexes.size));
  for (const it of active) it.parent = newIndexes.get(it.parent) ?? -1;
  return active;
};

const emptyLayout = (width = 0, height = 0): Layout => ({ width, height, centerY: 0, rects: [], groups: [], edges: [] });
const mergeLayout = (target: Layout, source: Layout, left: number, top: number) => {
  const moved = (it: Rect) => ({ ...it, left: it.left + left, top: it.top + top });
  for (const [index, rect] of source.rects) target.rects.push([index, moved(rect)]);
  for (const group of source.groups) target.groups.push(moved(group));
  for (const edge of source.edges) target.edges.push({ ...edge, x: edge.x + left, y: edge.y + top });
  target.width = Math.max(target.width, left + source.width);
  target.height = Math.max(target.height, top + source.height);
};
const gridLayout = (layouts: Layout[]) => {
  const columnWidth = Math.max(...layouts.map((it) => it.width)) + ROW_GAP!;
  const area = layouts.reduce((sum, it) => sum + columnWidth * (it.height + ROW_GAP!), 0);
  const columns = Math.min(layouts.length, Math.max(1, Math.round(Math.sqrt(area * GROUP_ASPECT!) / columnWidth)));
  const bottoms = Array<number>(columns).fill(GROUP_PADDING!);
  const group = emptyLayout();
  for (const it of layouts) {
    const column = bottoms.indexOf(Math.min(...bottoms));
    const top = bottoms[column]!;
    mergeLayout(group, it, GROUP_PADDING! + column * columnWidth, top);
    bottoms[column] = top + it.height + ROW_GAP!;
  }
  group.width += GROUP_PADDING!;
  group.height += GROUP_PADDING!;
  group.centerY = group.height / 2;
  group.groups.unshift({ left: 0, top: 0, width: group.width, height: group.height });
  return group;
};
const computeLayout = () => {
  const children: number[][] = boxes.map(() => []);
  const roots: number[] = [];
  boxes.forEach(({ parent }, index) => (children[parent] ?? roots).push(index));
  const isIdle = (index: number) => boxes[index]!.priority === NO_PRIORITY;
  const layoutOf = (index: number): Layout => {
    const { width, height } = cards.get(boxes[index]!.id)!;
    const canGroup = boxes[index]!.parent < 0 || !isIdle(index);
    const runs: number[][] = [];
    for (const it of children[index]!) {
      const last = runs.at(-1);
      if (last && isIdle(last[0]!) && isIdle(it)) last.push(it);
      else runs.push([it]);
    }
    const childLayout = emptyLayout();
    const ends: [number, number][] = [];
    let top = 0;
    for (const run of runs) {
      const each = run.map(layoutOf);
      for (const it of canGroup && isIdle(run[0]!) && run.length >= MIN_GROUP_SIZE! ? [gridLayout(each)] : each) {
        ends.push([boxes[run[0]!]!.priority, top + it.centerY]);
        mergeLayout(childLayout, it, 0, top);
        top += it.height + ROW_GAP!;
      }
    }
    const hasPriority = ends.some(([priority]) => priority !== NO_PRIORITY);
    const relevant = ends.filter(([its]) => !hasPriority || its !== NO_PRIORITY).map(([, end]) => end);
    const childCenter = relevant.length ? (relevant[0]! + relevant.at(-1)!) / 2 : 0;
    const centerY = Math.max(childCenter, height / 2);
    for (const [priority, end] of ends) childLayout.edges.push({ from: index, x: 0, y: end, priority });
    const layout = emptyLayout(width, centerY + height / 2);
    layout.centerY = centerY;
    layout.rects.push([index, { left: 0, top: centerY - height / 2, width, height }]);
    if (ends.length) mergeLayout(layout, childLayout, width + COLUMN_GAP!, centerY - childCenter);
    return layout;
  };
  const all = emptyLayout();
  let top = 0;
  for (const it of roots) {
    const its = layoutOf(it);
    mergeLayout(all, its, 0, top);
    top += its.height + TREE_GAP!;
  }
  rects = [];
  for (const [index, rect] of all.rects) rects[index] = rect;
  groupRects = all.groups;
  edges = all.edges.sort((one, other) => one.priority - other.priority);
};

const stateIcon = (state: BoxState) => make("span", `mark ${state}`, state === "running" || state === "waiting" || state === "done" || state === "stopped" ? icon(state) : make("span", "dot"));
const kindIcon = (kind: Kind) => make("span", `tile ${kind}`, icon(kind));
const changeCount = (className: string, sign: string, amount: number) => (amount > 0 ? [make("b", className, `${sign}${amount}`)] : []);
const fileRow = ({ path, added, removed }: Change, showPath = false) => {
  const row = make("div", "file", make("span", "", showPath ? path : fileName(path)), ...changeCount("added", "+", added), ...changeCount("removed", "−", removed));
  row.title = path;
  return row;
};
const planBar = ({ done, in_progress, total }: NonNullable<ThreadActivity["plan"]>) =>
  make("div", "plan", ...Array.from({ length: total }, (_, index) => make("i", index < done ? "done" : index < done + in_progress ? "in-progress" : "")));
const choiceList = (choices: string[]) => (choices.length ? [make("div", "choices", choices.join(" · "))] : []);
const isDraft = ({ state, status }: PullRequest) => state === "draft" && status !== "conflicts";
const pullRequestBadge = (all: PullRequest[], amount: string) => {
  const first = all[0];
  if (!first) return [];
  const isPassing = !all.some((it) => FAILING_STATUSES.includes(it.status));
  const status = !amount ? first.status : !isPassing ? "checks_failed" : first.state === "merged" ? "merged" : "open";
  const name = !amount && isDraft(first) ? "pr_draft" : status === "merged" || status === "closed" || status === "conflicts" ? (`pr_${status}` as const) : status === "queued" || status === "auto_merge" ? "pr_queued" : "pr";
  const tone = FAILING_STATUSES.includes(status) ? "failed" : status === "merged" ? "magenta" : status === "queued" ? "needs-you" : ["ready", "behind", "auto_merge"].includes(status) ? "green" : "quiet";
  const badge = make("span", "pr", icon(name), amount);
  badge.style.setProperty("--tone", `var(--meh-${tone})`);
  return [badge];
};
const subtitleOf = (it: Box) => (isQuiet(it.state) && it.body ? it.body : it.detail);
const accessibleLabel = (it: Box) => [it.title, STATE_LABELS[it.state], it.question?.text ?? it.detail].filter(Boolean).join(", ");

const renderBox = (it: Box) => {
  const subtitle = it.question ? "" : subtitleOf(it);
  const names = make("span", "names", make("span", "title", it.title), ...(subtitle ? [make("span", "detail", subtitle)] : []));
  const card = make("button", `box ${it.kind === "thread" ? "is-thread" : ""} ${isQuiet(it.state) ? "is-quiet" : ""} ${it.question ? "needs-you" : ""}`, make("span", "head", kindIcon(it.kind), names, ...pullRequestBadge(it.pullRequests, it.pullRequestCount), stateIcon(it.state)));
  if (it.question) card.append(make("span", "question", it.question.text), ...choiceList(it.question.choices));
  else if (!isQuiet(it.state) && (it.files.length || it.body)) {
    const files = it.files.toReversed().map((its) => fileRow(its));
    card.append(make("div", "well", ...files, ...(it.body ? [make("span", "body", it.body)] : [])));
  }
  if (it.plan) card.append(planBar(it.plan));
  card.setAttribute("aria-label", accessibleLabel(it));
  card.dataset["id"] = it.id;
  return card;
};

const measureBoxes = () => {
  const current = new Map<string, Card>();
  const added: Card[] = [];
  for (const it of boxes) {
    const { parent: _, priority: __, startedAt: ___, endedAt: ____, ...content } = it;
    const key = JSON.stringify(content);
    const previous = cards.get(it.id);
    const card = previous?.key === key ? previous : { key, element: renderBox(it), width: 0, height: 0 };
    if (card !== previous) added.push(card);
    current.set(it.id, card);
  }
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement.dataset["id"] : undefined;
  const measuring = make("div", "");
  measuring.style.cssText = "position: absolute; visibility: hidden";
  measuring.append(...added.map((it) => it.element));
  world.append(measuring);
  for (const it of added) [it.width, it.height] = [it.element.offsetWidth, it.element.offsetHeight];
  measuring.remove();
  for (const [id, it] of cards) if (current.get(id) !== it) it.element.remove();
  cards = current;
  return focused;
};

const centerYOf = (it: Rect) => it.top + it.height / 2;
const boundingRect = (all: Rect[]): Rect => {
  const left = Math.min(...all.map((it) => it.left));
  const top = Math.min(...all.map((it) => it.top));
  return { left, top, width: Math.max(...all.map((it) => it.left + it.width)) - left, height: Math.max(...all.map((it) => it.top + it.height)) - top };
};
const clamp = (value: number, least: number, most: number) => Math.min(most, Math.max(least, value));
const fitView = (all: Rect, minZoom: number): View => {
  const wide = canvasSize.width - 2 * MARGIN!;
  const tall = canvasSize.height - MARGIN_TOP! - MARGIN_BOTTOM!;
  const zoom = clamp(Math.min(wide / Math.max(1, all.width), tall / Math.max(1, all.height)), minZoom, 1);
  return { x: MARGIN! + wide / 2 - (all.left + all.width / 2) * zoom, y: MARGIN_TOP! + tall / 2 - centerYOf(all) * zoom, zoom };
};
const zoomView = (from: View, by: number, { x, y }: Point): View => {
  const zoom = clamp(from.zoom * by, MIN_ZOOM!, MAX_ZOOM!);
  const its = zoom / from.zoom;
  return { x: x - (x - from.x) * its, y: y - (y - from.y) * its, zoom };
};

const focusCandidates = () => {
  const indexesOf = (is: (it: Box, index: number) => boolean) => boxes.flatMap((it, index) => (is(it, index) ? [index] : []));
  const parentsOfRunning = new Set(boxes.filter((it) => it.state === "running").map((it) => it.parent));
  const needsYou = boxes.findIndex((it) => it.state === "needs-you");
  const running = indexesOf((it, index) => it.state === "running" && !parentsOfRunning.has(index));
  const newest = needsYou >= 0 ? needsYou : running.length ? running.reduce((one, other) => (boxes[other]!.startedAt >= boxes[one]!.startedAt ? other : one)) : boxes.length - 1;
  const last = boxes[newest]!;
  const threadIndex = last.kind === "thread" ? newest : last.parent;
  const isRelated = (it: Box, index: number) => index === threadIndex || it.parent === threadIndex;
  return [
    indexesOf(() => true),
    indexesOf((it) => it.parent < 0 || isOpen(it.state)),
    indexesOf((it) => it.parent >= 0 && isOpen(it.state)),
    indexesOf(isRelated),
    indexesOf((it, index) => isRelated(it, index) && isOpen(it.state)),
    [newest],
  ];
};

const saveState = () => meh.set_state({ view, follow, ...(selected && { selected }), ...(activeOnly && { activeOnly }), ...(selectedTime !== undefined && { time: selectedTime }) });
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
const animateTo = (to: View) => {
  if (view === INITIAL_VIEW || reducedMotion.matches) {
    [view, animation] = [to, undefined];
  } else animation = { from: view, to, startedAt: performance.now() };
  requestRender();
};
const focusRunning = () => {
  if (!boxes.length || !canvasSize.width) return;
  const candidates = focusCandidates().filter((indexes) => indexes.length);
  const all = candidates.map((indexes) => boundingRect(indexes.map((index) => rects[index]!)));
  const target = all.find((it) => fitView(it, MIN_ZOOM!).zoom >= READABLE_ZOOM!) ?? all.at(-1)!;
  const to = fitView(target, READABLE_ZOOM!);
  const last = rects[candidates.at(-1)![0]!]!;
  to.x -= Math.max(0, (last.left + last.width) * to.zoom + to.x - (canvasSize.width - MARGIN!));
  animateTo(to);
};
const fitAll = () => {
  if (boxes.length && canvasSize.width) animateTo(fitView(boundingRect(rects), MIN_ZOOM!));
};

type Anchor = { id: string; position: Point } | undefined;
const toScreen = ({ x, y }: Point): Point => ({ x: x * view.zoom + view.x, y: y * view.zoom + view.y });
const findAnchor = (): Anchor => {
  const anchors = boxes.map(({ id }, index) => ({ id, position: toScreen({ x: rects[index]!.left, y: centerYOf(rects[index]!) }) }));
  const distance = ({ position }: { position: Point }) => Math.hypot(position.x - canvasSize.width / 2, position.y - canvasSize.height / 2);
  return anchors.find((it) => it.id === selected) ?? anchors.reduce<Anchor>((one, other) => (one && distance(one) <= distance(other) ? one : other), undefined);
};
const keepAnchor = (anchor: Anchor) => {
  const index = boxes.findIndex((it) => it.id === anchor?.id);
  if (!anchor || index < 0) return requestRender();
  const now = toScreen({ x: rects[index]!.left, y: centerYOf(rects[index]!) });
  const moved = (it: View) => ({ ...it, x: it.x + anchor.position.x - now.x, y: it.y + anchor.position.y - now.y });
  view = moved(view);
  if (animation) animation = { ...animation, from: moved(animation.from), to: moved(animation.to) };
  requestRender();
};
const updateView = (anchor?: Anchor) => {
  if (follow === "running") focusRunning();
  else if (follow === "all") fitAll();
  else keepAnchor(anchor);
};

const isNarrow = () => canvasSize.width < NARROW_WIDTH!;
const offsetIntoView = (id: string): Point | undefined => {
  const rect = rects[boxes.findIndex((it) => it.id === id)];
  if (!rect || !canvasSize.width) return undefined;
  const covered = selected === undefined ? 0 : isNarrow() ? details.offsetHeight + 8 : DETAILS_WIDTH!;
  const [width, height] = isNarrow() ? [canvasSize.width, canvasSize.height - covered] : [canvasSize.width - covered, canvasSize.height];
  const from = toScreen({ x: rect.left, y: rect.top });
  const offsetInside = (from: number, size: number, min: number, max: number) => {
    if (from < min || size > max - min) return min - from;
    return from + size > max ? max - from - size : 0;
  };
  const top = isNarrow() ? MARGIN! : MARGIN_TOP!;
  return { x: offsetInside(from.x, rect.width * view.zoom, MARGIN!, width - MARGIN!), y: offsetInside(from.y, rect.height * view.zoom, top, height - MARGIN!) };
};
const scrollIntoView = (id: string) => {
  const by = offsetIntoView(id);
  if (by && (by.x || by.y)) animateTo({ x: view.x + by.x, y: view.y + by.y, zoom: view.zoom });
};
const isInView = (id: string) => {
  const by = offsetIntoView(id);
  return !!by && Math.hypot(by.x, by.y) < 1;
};

let colors = { text: "", line: "", quiet: "", failed: "", needsYou: "" };
const readColors = () => {
  const style = getComputedStyle(document.documentElement);
  const get = (name: string) => style.getPropertyValue(`--meh-${name}`).trim();
  colors = { text: get("text"), line: get("line"), quiet: get("quiet"), failed: get("failed"), needsYou: get("needs-you") };
};
const prepareCanvas = (canvas: HTMLCanvasElement, { width, height }: { width: number; height: number }) => {
  const ratio = devicePixelRatio;
  const [pixelWidth, pixelHeight] = [Math.round(width * ratio), Math.round(height * ratio)];
  if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) [canvas.width, canvas.height] = [pixelWidth, pixelHeight];
  const context = canvas.getContext("2d")!;
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.clearRect(0, 0, width, height);
  return context;
};
const drawEdges = () => {
  const context = prepareCanvas(lines, canvasSize);
  const { zoom } = view;
  context.fillStyle = colors.text;
  context.globalAlpha = 0.025;
  for (const it of groupRects) {
    const { x, y } = toScreen({ x: it.left, y: it.top });
    context.beginPath();
    context.roundRect(x, y, it.width * zoom, it.height * zoom, 16 * zoom);
    context.fill();
  }
  context.globalAlpha = 1;
  context.lineWidth = Math.max(0.6, 1.6 * zoom);
  const dash = Math.max(2, 5 * zoom);
  for (const edge of edges) {
    const rect = rects[edge.from]!;
    const from = toScreen({ x: rect.left + rect.width, y: centerYOf(rect) });
    const to = toScreen(edge);
    if (Math.max(from.y, to.y) < 0 || Math.min(from.y, to.y) > canvasSize.height || to.x < 0 || from.x > canvasSize.width) continue;
    context.setLineDash(edge.priority === RUNNING ? [dash, dash] : []);
    context.strokeStyle = [colors.line, colors.quiet, colors.failed, colors.needsYou][edge.priority]!;
    const middle = from.x + (to.x - from.x) / 2;
    context.beginPath();
    context.moveTo(from.x, from.y);
    context.bezierCurveTo(middle, from.y, middle, to.y, to.x, to.y);
    context.stroke();
  }
};
const updateVisibleBoxes = () => {
  const { x, y, zoom } = view;
  const isNear = (it: Rect) =>
    (it.left + it.width) * zoom + x > -RENDER_MARGIN! && it.left * zoom + x < canvasSize.width + RENDER_MARGIN! && (it.top + it.height) * zoom + y > -RENDER_MARGIN! && it.top * zoom + y < canvasSize.height + RENDER_MARGIN!;
  const visible: HTMLElement[] = [];
  boxes.forEach(({ id }, index) => {
    const rect = rects[index]!;
    const { element } = cards.get(id)!;
    if (!isNear(rect) && element !== document.activeElement) return;
    element.style.translate = `${rect.left}px ${rect.top}px`;
    element.classList.toggle("is-selected", id === selected);
    visible.push(element);
  });
  const visibleSet = new Set(visible);
  for (const it of [...world.children]) if (!visibleSet.has(it as HTMLElement)) it.remove();
  let hasMoved = false;
  visible.forEach((it, index) => {
    if (world.children[index] === it) return;
    world.insertBefore(it, world.children[index] ?? null);
    hasMoved = true;
  });
  if (hasMoved) for (const it of world.getAnimations({ subtree: true })) it.startTime = 0;
};
const easing = (fraction: number) => {
  let [low, high] = [0, 1];
  const curve = (at: number, one: number, two: number) => 3 * at * (1 - at) ** 2 * one + 3 * at * at * (1 - at) * two + at ** 3;
  for (let left = 14; left; left -= 1) {
    const middle = (low + high) / 2;
    if (curve(middle, 0.2, 0.2) < fraction) low = middle;
    else high = middle;
  }
  return curve(low, 0.8, 1);
};
let isFrameRequested = false;
const requestRender = () => {
  if (isFrameRequested) return;
  isFrameRequested = true;
  requestAnimationFrame((now) => {
    isFrameRequested = false;
    if (animation) {
      const { from, to, startedAt } = animation;
      const fraction = clamp((now - startedAt) / ANIMATION_MS!, 0, 1);
      const progress = easing(fraction);
      const interpolate = (one: number, other: number) => one + (other - one) * progress;
      view = fraction === 1 ? to : { x: interpolate(from.x, to.x), y: interpolate(from.y, to.y), zoom: interpolate(from.zoom, to.zoom) };
      if (fraction === 1) animation = undefined;
    }
    let gridSize = GRID_SIZE! * view.zoom;
    while (gridSize < MIN_GRID_SIZE!) gridSize *= 2;
    graph.style.backgroundSize = `${gridSize}px ${gridSize}px`;
    graph.style.backgroundPosition = `${view.x}px ${view.y}px`;
    world.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.zoom})`;
    updateVisibleBoxes();
    drawEdges();
    if (animation) requestRender();
    else saveState();
  });
};

const intervalsOf = (it: ThreadActivity) => (it.intervals.length ? it.intervals : [{ state: "working" as const, started_ms: it.started_ms, ...(it.ended_ms !== undefined && { ended_ms: it.ended_ms }) }]);
let timelineStart = 0;
let timelineEnd = 1;
const timelineFraction = (ms: number) => clamp((ms - timelineStart) / Math.max(1, timelineEnd - timelineStart), 0, 1);
const drawTimeline = () => {
  const all = items.map(intervalsOf).sort((one, other) => one[0]!.started_ms - other[0]!.started_ms);
  const isEmpty = !all.length;
  if (time.hidden !== isEmpty) time.hidden = isEmpty;
  if (isEmpty) return;
  timelineEnd = Date.now();
  timelineStart = Math.min(timelineEnd, all[0]![0]!.started_ms);
  const [width, height] = [time.clientWidth, time.clientHeight];
  const trackWidth = width - HANDLE_SIZE!;
  const context = prepareCanvas(timelineCanvas, { width, height });
  const lanes: number[] = [];
  const bar = (left: number, top: number, width: number, height: number, radius: number) => {
    context.beginPath();
    context.roundRect(left, top, width, height, radius);
    context.fill();
  };
  for (const intervals of all) {
    const free = lanes.findIndex((end) => end + (timelineEnd - timelineStart) / LANE_GAP_DIVISOR! <= intervals[0]!.started_ms);
    const lane = free >= 0 ? free : lanes.length < MAX_LANES! ? lanes.length : lanes.indexOf(Math.min(...lanes));
    lanes[lane] = Math.max(lanes[lane] ?? 0, intervals.at(-1)!.ended_ms ?? timelineEnd);
    for (const { state, started_ms, ended_ms } of intervals) {
      const from = timelineFraction(started_ms);
      context.fillStyle = state === "asking" ? colors.needsYou : ended_ms === undefined ? colors.quiet : colors.line;
      bar(HANDLE_SIZE! / 2 + from * trackWidth, 3 + lane * LANE_HEIGHT!, Math.max(2, (timelineFraction(ended_ms ?? timelineEnd) - from) * trackWidth), 3, 1.5);
    }
  }
  const fraction = selectedTime === undefined ? 1 : timelineFraction(selectedTime);
  const x = HANDLE_SIZE! / 2 + fraction * trackWidth;
  context.fillStyle = colors.text;
  bar(x - 1, 0, 2, height, 1);
  bar(x - HANDLE_SIZE! / 2, (height - HANDLE_SIZE!) / 2, HANDLE_SIZE!, HANDLE_SIZE!, HANDLE_SIZE! / 2);
  timelineLabel.textContent = selectedTime === undefined ? "" : formatTime(selectedTime);
  timelineLabel.style.left = fraction > 0.5 ? "auto" : `${x + HANDLE_SIZE!}px`;
  timelineLabel.style.right = fraction > 0.5 ? `${width - x + HANDLE_SIZE!}px` : "auto";
  time.setAttribute("aria-valuenow", `${Math.round(fraction * 100)}`);
  time.setAttribute("aria-valuetext", selectedTime === undefined ? "Now" : formatTime(selectedTime));
};

const durationText = (it: Box) => {
  if (it.state === "running") return `Running for ${formatDuration((selectedTime ?? Date.now()) - it.startedAt)}`;
  if (it.state === "needs-you" || it.state === "waiting") return capitalize(STATE_LABELS[it.state]);
  return it.endedAt !== undefined ? `Took ${formatDuration(it.endedAt - it.startedAt)}` : it.state === "failed" ? "Failed" : "";
};
let loaded: { thread: string; key: string; details?: ThreadDetails } | undefined;
let lastRequest = 0;
const loadDetails = async (thread: string) => {
  const activity = threadsById.get(thread);
  if (!activity) return;
  const key = JSON.stringify(activity);
  const previous = loaded?.thread === thread ? loaded : undefined;
  if (previous?.key === key) return;
  const request = (lastRequest += 1);
  loaded = { ...previous, thread, key };
  const details = await meh.thread_details(thread).catch(() => undefined);
  if (request !== lastRequest) return;
  loaded = details && { thread, key, details };
  renderDetails();
};
const textBlock = (className: string, text: string | undefined) => (text ? [make("div", className, text)] : []);
const stepList = (steps: ActivityStep[], omitted = 0) => {
  const rows = steps.map((it) => {
    const kind = KIND_OF_STEP[it.kind];
    const row = make("div", `step ${kind} ${it.failed ? "has-failed" : ""}`, icon(kind), make("span", "", it.description ?? it.target), make("i", "", stepDuration(it)));
    row.title = it.target;
    return row;
  });
  return rows.length || omitted ? [make("div", "", ...(omitted ? [make("div", "step quiet", count(omitted, "earlier step"))] : []), ...rows)] : [];
};
const groupDetails = (it: Box, its: ActivityGroupDetails | SubagentDetails | undefined) => {
  const steps = its?.steps.filter((step) => hasStarted(step.started_ms)) ?? [];
  const files = (it.files.length && its && "files" in its ? its.files : it.files).toReversed();
  return [
    ...textBlock("bubble", its && "prompt" in its ? its.prompt : undefined),
    ...textBlock("quiet", steps.length ? "" : it.detail),
    ...textBlock("text", it.body),
    ...(files.length ? [make("div", "", ...files.map((its) => fileRow(its, true)))] : []),
    ...stepList(steps, its?.omitted_steps),
  ];
};
const threadDetails = (it: Box, its: ThreadDetails | undefined) => {
  const plan = it.plan && its?.plan.length ? [make("ul", "todo", ...its.plan.map(({ text, status }) => make("li", status.replace("_", "-"), text)))] : [];
  const question = it.question && (its?.question ?? it.question);
  const isNow = selectedTime === undefined;
  const outcome = isNow && !question ? (its?.answer ?? its?.problem ?? it.body) : "";
  return [
    ...(it.plan ? [planBar(it.plan)] : []),
    ...plan,
    ...textBlock("quiet", it.state === "waiting" || (it.state === "failed" && !outcome) ? it.detail : ""),
    ...textBlock("bubble", its?.prompt),
    ...textBlock("text", outcome),
    ...textBlock("quiet", its?.omitted_groups ? count(its.omitted_groups, "earlier step") : ""),
    ...(question ? [make("div", "text", question.text), ...choiceList(question.choices)] : []),
  ];
};
let renderedDetails = "";
const renderDetails = () => {
  const it = boxes.find((it) => it.id === selected);
  details.hidden = !it;
  if (!it) {
    renderedDetails = "";
    return details.replaceChildren();
  }
  const threadsDetails = loaded?.thread === it.thread ? loaded.details : undefined;
  const step = threadsDetails?.groups.flatMap((group): (ActivityGroupDetails | SubagentDetails)[] => [group, ...group.subagents]).find((group) => `${it.thread}/${group.id}` === it.id);
  const content = JSON.stringify([it, durationText(it), it.kind === "thread" ? threadsDetails : step]);
  if (content === renderedDetails) return;
  renderedDetails = content;
  const previous = details.dataset["id"] === it.id ? details.querySelector(".about") : null;
  const scrollTop = previous?.scrollTop ?? 0;
  const focusedLabel = document.activeElement?.getAttribute("aria-label");
  const hasFocus = details.contains(document.activeElement);
  const about = make("div", "about", ...(it.kind === "thread" ? threadDetails(it, threadsDetails) : groupDetails(it, step)));
  const openButton = it.kind === "thread" ? [button("tool", "Open the thread", () => void meh.open({ thread: it.thread }).catch(() => {}), icon("open"))] : [];
  const closeButton = button("tool", "Close", () => select(undefined), icon("close"));
  const names = make("div", "names", make("div", "title", it.title), make("div", "duration", stateIcon(it.state), durationText(it)));
  details.replaceChildren(make("div", "head", kindIcon(it.kind), names, make("div", "actions", ...openButton, closeButton)), about);
  details.dataset["id"] = it.id;
  about.tabIndex = 0;
  about.scrollTop = scrollTop;
  if (hasFocus) [...details.querySelectorAll<HTMLElement>("button")].find((it) => it.ariaLabel === focusedLabel)?.focus();
};
const select = (id: string | undefined, isByKey = false) => {
  const previous = selected;
  const hadFocus = details.contains(document.activeElement);
  selected = id === previous ? undefined : id;
  const it = boxes.find((it) => it.id === selected);
  if (it) void loadDetails(it.thread);
  renderDetails();
  if (it) {
    follow = "none";
    scrollIntoView(it.id);
    if (isByKey) details.querySelector<HTMLElement>(".about")!.focus();
  } else if (previous && hadFocus) cards.get(previous)?.element.focus({ preventScroll: true });
  requestRender();
};

const update = () => {
  const anchor = canvasSize.width && boxes.length ? findAnchor() : undefined;
  boxes = prioritize(createBoxes());
  const focused = measureBoxes();
  computeLayout();
  if (selected && !boxes.some((it) => it.id === selected)) selected = undefined;
  renderDetails();
  drawTimeline();
  updateView(anchor);
  if (focused && document.activeElement === document.body) cards.get(focused)?.element.focus({ preventScroll: true });
};

const TOOLS: [keyof typeof ICONS, string, () => void][] = [
  ["only", "Only what runs", () => ((activeOnly = !activeOnly), showRunning())],
  ["find", "Go to what runs (J)", () => showRunning()],
  ["whole", "See it all (0)", () => showAll()],
];
const showRunning = () => {
  [follow, selectedTime] = ["running", undefined];
  tools.firstElementChild!.setAttribute("aria-pressed", `${activeOnly}`);
  update();
};
const showAll = () => {
  follow = "all";
  fitAll();
};
const zoomBy = (by: number, where: Point = { x: canvasSize.width / 2, y: canvasSize.height / 2 }) => {
  [view, animation, follow] = [zoomView(view, by, where), undefined, "none"];
  requestRender();
};
const panBy = (x: number, y: number) => {
  [view, animation, follow] = [{ ...view, x: view.x + x, y: view.y + y }, undefined, "none"];
  requestRender();
};
const KEY_HANDLERS: Record<string, () => void> = {
  j: showRunning,
  "0": showAll,
  "+": () => zoomBy(ZOOM_STEP!),
  "=": () => zoomBy(ZOOM_STEP!),
  "-": () => zoomBy(1 / ZOOM_STEP!),
  ArrowLeft: () => panBy(PAN_STEP!, 0),
  ArrowRight: () => panBy(-PAN_STEP!, 0),
  ArrowUp: () => panBy(0, PAN_STEP!),
  ArrowDown: () => panBy(0, -PAN_STEP!),
};
const showTime = (fraction: number) => {
  const newTime = fraction < NOW_THRESHOLD! ? Math.floor(timelineStart + (timelineEnd - timelineStart) * clamp(fraction, 0, 1)) : undefined;
  if (newTime === selectedTime) return;
  [selectedTime, follow] = [newTime, "running"];
  update();
};

document.addEventListener("keydown", (event) => {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  if (event.key === "Escape" && selected) {
    event.preventDefault();
    return select(undefined);
  }
  if (event.target instanceof Element && event.target.closest(".about")) return;
  const by = { ArrowLeft: -0.01, ArrowDown: -0.01, ArrowRight: 0.01, ArrowUp: 0.01 }[event.key];
  if (event.target === time && by) {
    event.preventDefault();
    return showTime((selectedTime === undefined ? 1 : timelineFraction(selectedTime)) + by);
  }
  const handler = KEY_HANDLERS[event.key === "J" ? "j" : event.key];
  if (!handler) return;
  event.preventDefault();
  handler();
});

const pointers = new Map<number, Point>();
let drag: { pointers: Point[]; view: View } | undefined;
let isDragging = false;
let lastClick = { thread: "", time: -DOUBLE_CLICK_MS!, x: 0, y: 0 };
const isOverControls = (event: Event) => event.target instanceof Element && !!event.target.closest("#tools, #details");
const pointerPosition = (event: MouseEvent): Point => {
  const { left, top } = graph.getBoundingClientRect();
  return { x: event.clientX - left, y: event.clientY - top };
};
const updateDrag = () => {
  drag = pointers.size ? { pointers: [...pointers.values()], view } : undefined;
  graph.classList.toggle("is-dragging", !!drag && isDragging);
};
graph.addEventListener("pointerdown", (event) => {
  if (event.button !== 0 || isOverControls(event)) return;
  if (!pointers.size) isDragging = false;
  pointers.set(event.pointerId, pointerPosition(event));
  animation = undefined;
  updateDrag();
});
graph.addEventListener("pointermove", (event) => {
  if (!drag || !pointers.has(event.pointerId)) return;
  pointers.set(event.pointerId, pointerPosition(event));
  const [one, other] = [...pointers.values()];
  const [from, also] = drag.pointers;
  if (!one || !from) return;
  if (!isDragging && !other && Math.hypot(one.x - from.x, one.y - from.y) < DRAG_THRESHOLD!) return;
  if (!isDragging) {
    isDragging = true;
    for (const id of pointers.keys()) graph.setPointerCapture(id);
    graph.classList.add("is-dragging");
  }
  follow = "none";
  if (other && also) {
    const [near, before] = [midpoint(one, other), midpoint(from, also)];
    const by = Math.hypot(one.x - other.x, one.y - other.y) / Math.max(1, Math.hypot(from.x - also.x, from.y - also.y));
    const its = zoomView(drag.view, by, before);
    view = { ...its, x: its.x + near.x - before.x, y: its.y + near.y - before.y };
  } else view = { ...drag.view, x: drag.view.x + one.x - from.x, y: drag.view.y + one.y - from.y };
  requestRender();
});
const midpoint = (one: Point, other: Point): Point => ({ x: (one.x + other.x) / 2, y: (one.y + other.y) / 2 });
for (const over of ["pointerup", "pointercancel"] as const) {
  graph.addEventListener(over, (event) => {
    if (!pointers.delete(event.pointerId)) return;
    updateDrag();
    if (!pointers.size) setTimeout(() => (isDragging = false));
  });
}
world.addEventListener("click", (event) => {
  if (isDragging && event.detail) return;
  const id = event.target instanceof Element ? event.target.closest<HTMLElement>(".box")?.dataset["id"] : undefined;
  const it = boxes.find((it) => it.id === id);
  if (!it) return;
  lastClick = { thread: it.kind === "thread" ? it.thread : "", time: event.timeStamp, x: event.clientX, y: event.clientY };
  select(it.id, !event.detail);
});
graph.addEventListener(
  "click",
  (event) => {
    const { thread, time, x, y } = lastClick;
    const isDoubleClick = event.timeStamp - time < DOUBLE_CLICK_MS! && Math.hypot(event.clientX - x, event.clientY - y) < DRAG_THRESHOLD!;
    if (!thread || !event.detail || !isDoubleClick) return;
    event.stopPropagation();
    lastClick.thread = "";
    void meh.open({ thread }).catch(() => {});
  },
  true,
);
world.addEventListener("focusin", ({ target }) => {
  if (target instanceof HTMLElement && target.matches(":focus-visible")) scrollIntoView(target.dataset["id"] ?? "");
});
graph.addEventListener("scroll", () => graph.scrollTo(0, 0));
graph.addEventListener(
  "wheel",
  (event) => {
    if (isOverControls(event)) return;
    event.preventDefault();
    const by = event.deltaMode === event.DOM_DELTA_LINE ? event.deltaY * 20 : event.deltaY;
    zoomBy(Math.exp(clamp(-by / (event.ctrlKey ? PINCH_DIVISOR! : WHEEL_DIVISOR!), -0.5, 0.5)), pointerPosition(event));
  },
  { passive: false },
);
type GestureEvent = MouseEvent & { scale: number };
let gestureStartView: View | undefined;
graph.addEventListener("gesturestart", (event) => {
  event.preventDefault();
  if (!pointers.size) gestureStartView = view;
});
graph.addEventListener("gesturechange", (event) => {
  event.preventDefault();
  if (!gestureStartView || pointers.size) return;
  view = gestureStartView;
  zoomBy((event as GestureEvent).scale, pointerPosition(event as GestureEvent));
});
graph.addEventListener("gestureend", () => (gestureStartView = undefined));

const dragTimeline = (event: PointerEvent) => {
  const { left, width } = time.getBoundingClientRect();
  showTime((event.clientX - left - HANDLE_SIZE! / 2) / Math.max(1, width - HANDLE_SIZE!));
};
time.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  time.setPointerCapture(event.pointerId);
  dragTimeline(event);
});
time.addEventListener("pointermove", (event) => time.hasPointerCapture(event.pointerId) && dragTimeline(event));

tools.append(...TOOLS.map(([name, label, onClick]) => button("tool", label, onClick, icon(name))));
tools.firstElementChild!.setAttribute("aria-pressed", `${activeOnly}`);
let pageSize = { width: innerWidth, height: innerHeight };
new ResizeObserver(([entry]) => {
  const { width, height } = entry!.contentRect;
  if (width === canvasSize.width && height === canvasSize.height) return;
  const keepsInView = selected !== undefined && (innerWidth !== pageSize.width || innerHeight !== pageSize.height) && isInView(selected);
  pageSize = { width: innerWidth, height: innerHeight };
  canvasSize = { width, height };
  document.body.classList.toggle("is-narrow", isNarrow());
  if (!items.length) return;
  drawTimeline();
  if (follow !== "none") view = INITIAL_VIEW;
  updateView();
  if (selected && keepsInView) scrollIntoView(selected);
}).observe(graph);

meh.on_render(({ threads }) => {
  items = threads?.items ?? [];
  threadsById = new Map(items.map((it) => [it.thread, it]));
  readColors();
  const it = selected?.split("/")[0];
  if (it) void loadDetails(it);
  update();
});
