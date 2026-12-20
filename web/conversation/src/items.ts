import type { Block, BlockRef, CutOff, Id, ModelChoice, PlanItem, PrCard, PullRequest, Sender, Step, SubthreadEnd, SubthreadNow, Suggestion, Tone } from "./proto.ts";

export type Placed = { block: Block; ref: BlockRef };
export type PlacedStep = Step & { seq: number; began: number | null; took: number | null; cutOff?: boolean };
export type Answers = { question: string; device: Id; workedMs: number };
export type Subthread = { thread: Id; title: string; began: number; ended: number | null; end: SubthreadEnd; waitsForYou: boolean; said: string; now: SubthreadNow | null; shownIn: string };
export type SubthreadState = "needs-you" | "running" | "later" | SubthreadEnd;
export type Suggested = Suggestion & { started: Id | null };
export type Picture = Placed & { key: string; by: Step | string };

export type Item = { key: string; at: number; rev: number } & (
  | { is: "message"; from: "you" | "thread"; sender?: Sender; isTask?: boolean; content: Placed[]; answers?: Answers }
  | { is: "said"; content: Placed[]; live: boolean }
  | { is: "reply"; content: Placed[] }
  | { is: "steps"; helper: string | null; steps: PlacedStep[] }
  | { is: "plan"; items: PlanItem[] }
  | { is: "gallery"; pictures: Picture[] }
  | { is: "card"; placed: Placed; by: Step | string }
  | { is: "screen"; by: string; id: string; title: string; about: string; picture: Picture | null; isOpen: boolean | null }
  | { is: "question"; id: Id; question: string; choices: string[]; pick: number | null; state: "open" | "answered" | "dropped"; workedMs: number }
  | { is: "subthreads"; threads: Subthread[] }
  | { is: "suggestions"; all: Suggested[] }
  | { is: "pause"; window: string; until: number; auto: boolean; tries?: boolean; cutOff?: CutOff; signIn?: string; resumed: number | null; over: boolean }
  | { is: "pr"; pr: PullRequest; note: string; seq: number; canAct: boolean }
  | { is: "model"; choice: ModelChoice }
  | { is: "note"; text: string; isDone?: boolean }
  | { is: "quiet"; text: string; isDone?: boolean }
  | { is: "yourTurn"; text: string }
  | { is: "contact"; did: "told" | "gave" | "read" | "stopped" | "started"; thread: Id; title: string; message: string; files: FileLink[] }
  | { is: "away"; seq: number }
  | { is: "stopped"; canResume: boolean }
  | { is: "failed"; error: string }
);

export type ItemOf<K extends Item["is"]> = Extract<Item, { is: K }>;

export interface Turn {
  readonly key: string;
  rev: number;
  readonly items: Item[];
  state: "ahead" | "running" | "paused" | "done";
  begun: boolean;
  leadCount: number;
  workedMs: number;
  workingSince: number | null;
  answer: ItemOf<"said"> | ItemOf<"reply"> | null;
  plan: ItemOf<"plan"> | null;
  gallery: ItemOf<"gallery"> | null;
  suggestions: ItemOf<"suggestions"> | null;
  end: ItemOf<"stopped"> | ItemOf<"failed"> | null;
  quiet: boolean;
  sinceLastMs: number | null;
  readonly files: Map<string, { added: number; removed: number }>;
  pr: PullRequest | null;
  card: PrCard | null;
  passedPrOn: boolean;
}

export function standsAlone(block: Block): boolean {
  return block.type !== "text" && block.type !== "structured";
}

export type FileLink = Extract<Block, { type: "resource_link" }>;

export const isFile = (block: Block): block is FileLink => block.type === "resource_link" && /^file:/i.test(block.uri);

export function isPicture(block: Block): boolean {
  return block.type === "image" || (block.type === "resource" && /^image\//.test(block.mime));
}

export const hasEnded = ({ ended }: Subthread) => ended !== null;

export function stateOf({ ended, end, waitsForYou, now }: Subthread): SubthreadState {
  if (now?.state === "needs_you") return "needs-you";
  if (now?.state === "later") return "later";
  if (ended === null || now?.state === "working") return "running";
  return waitsForYou ? "needs-you" : end;
}

export const stillIn = ({ key, threads }: ItemOf<"subthreads">) => threads.filter(({ shownIn }) => shownIn === key);

const hasMoved = (item: Item) => item.is === "subthreads" && !stillIn(item).length;

export const canFold = (item: ItemOf<"subthreads">) => stillIn(item).every((thread) => ["finished", "stopped"].includes(stateOf(thread)));

export const isRunning = (step: Pick<PlacedStep, "status" | "cutOff">) => step.status === "running" && !step.cutOff;

export const answersOf = (item: Item | undefined) => (item?.is === "message" ? (item.answers ?? null) : null);

const isMade = (item: Item) => item.is === "gallery" || item.is === "card" || item.is === "screen" || item.is === "suggestions";

function isTalk(item: Item): boolean {
  switch (item.is) {
    case "message":
    case "reply":
    case "question":
    case "note":
    case "yourTurn":
      return true;
    case "contact":
      return item.did === "started";
    case "pause":
      return !item.over;
    case "pr":
      return item.canAct && needsFix(item.pr);
    default:
      return false;
  }
}

export function toneOf(pr: Pick<PullRequest, "state" | "checks" | "changes_requested">): Tone {
  if (needsFix(pr)) return "failed";
  return pr.state === "open" || pr.state === "merged" ? pr.state : "quiet";
}

export function needsFix(pr: Pick<PullRequest, "state" | "checks" | "changes_requested">): boolean {
  const open = pr.state === "draft" || pr.state === "open";
  return open && (pr.checks === "failing" || pr.changes_requested);
}

export interface Stretch {
  key: string;
  settled: boolean;
  items: Item[];
  work: Set<Item>;
  plan: ItemOf<"plan"> | null;
  workedMs: number;
}

export const isNews = (item: Item) => item.is === "pr" || item.is === "quiet" || item.is === "subthreads";

export function lead({ items, begun, leadCount, quiet }: Turn): Item[] {
  const here = (begun ? items.slice(0, leadCount) : items).filter((item) => !hasMoved(item));
  return begun && quiet ? here.filter((item) => !isNews(item) || item.is === "subthreads") : here;
}

export function stretches(turn: Turn): Stretch[] {
  if (!turn.begun) return [];
  const found: Stretch[] = [];
  let items: Item[] = [];
  let before = 0;
  const end = (settled: boolean, { workedMs }: { workedMs: number }) => {
    const key = found.length ? `${turn.key} ${found.length + 1}` : turn.key;
    found.push({ key, settled, ...(settled ? settle(turn, items) : { items, work: workIn(turn, items) }), plan: null, workedMs: workedMs - before });
    before = workedMs;
    items = [];
  };
  for (const item of turn.items.slice(turn.leadCount)) {
    if (hasMoved(item)) continue;
    items.push(item);
    const ends = item.is === "question" ? item : answersOf(item);
    if (ends) end(true, ends);
  }
  const last = turn.items.at(-1);
  const goesOn = answersOf(last) !== null || (last?.is === "question" && last.state === "answered");
  if (items.length || !found.length || goesOn) end(turn.state === "done", turn);
  bringDownPlan(turn, found);
  return found;
}

function bringDownPlan({ plan }: Turn, all: Stretch[]) {
  const going = all.at(-1);
  if (!plan || !going || going.settled || plan.items.every(({ status }) => status === "done")) return;
  for (const stretch of all) {
    stretch.items = stretch.items.filter((item) => item !== plan);
    stretch.work.delete(plan);
  }
  going.plan = plan;
}

function settle(turn: Turn, items: Item[]): Pick<Stretch, "items" | "work"> {
  const isLast = (item: Item) => item.is === "question" || answersOf(item) !== null || item === turn.end;
  const said = turn.quiet ? items.filter((item) => item !== turn.answer) : items;
  return {
    items: [...said.filter((item) => !isMade(item) && !isLast(item)), ...said.filter(isMade), ...said.filter(isLast)],
    work: workIn(turn, said, turn.quiet || items.some((item) => item.is === "reply")),
  };
}

function workIn(turn: Turn, items: Item[], isAnswered = false): Set<Item> {
  const latest = isAnswered ? null : items.findLast((item) => item.is === "said");
  const stays = (item: Item) => isTalk(item) || isMade(item) || item === latest || item === turn.end || (item.is === "subthreads" && !canFold(item));
  return new Set(items.filter((item) => !stays(item)));
}

export function runningNow(turn: Turn): ItemOf<"steps"> | null {
  if (turn.state !== "running") return null;
  const running = turn.items.filter((item): item is ItemOf<"steps"> => item.is === "steps" && item.steps.some(isRunning));
  return running.findLast(({ helper }) => !helper) ?? running.at(-1) ?? null;
}
