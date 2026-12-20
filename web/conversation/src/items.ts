import type { Block, BlockRef, CutOff, Id, ModelChoice, PlanItem, PrCard, PrStatus, PullRequest, Sender, Step, SubthreadEnd, SubthreadNow, Suggestion, Tone } from "./proto.ts";

export type Placed = { block: Block; ref: BlockRef };
export type PlacedStep = Step & { seq: number; began: number | null; took: number | null; cutOff?: boolean };
export type Answers = { question: string; device: Id; workedMs: number };
export type Result = { thread: Id; title: string; tookMs: number | null; end: SubthreadEnd; said: string; asks: boolean; isLatest: boolean; now: SubthreadNow | null };
export type Going = SubthreadNow & { thread: Id };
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
  | { is: "subthreads"; results: Result[] }
  | { is: "suggestions"; all: Suggested[] }
  | { is: "pause"; window: string; until: number; auto: boolean; tries?: boolean; cutOff?: CutOff; signIn?: string; resumed: number | null; over: boolean }
  | { is: "pr"; pr: PullRequest; note: string; seq: number; canAct: boolean }
  | { is: "model"; choice: ModelChoice }
  | { is: "note"; text: string; isDone?: boolean }
  | { is: "quiet"; text: string; isDone?: boolean; isTimer?: boolean }
  | { is: "yourTurn"; text: string }
  | { is: "contact"; did: "told" | "began" | "read" | "stopped" | "started"; thread: Id; title: string; message: string; files: FileLink[] }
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

export const textsOf = (content: Placed[]) => content.flatMap(({ block }) => (block.type === "text" ? [block.text] : []));

export type FileLink = Extract<Block, { type: "resource_link" }>;

export const isFile = (block: Block): block is FileLink => block.type === "resource_link" && /^file:/i.test(block.uri);

export function isPicture(block: Block): boolean {
  return block.type === "image" || (block.type === "resource" && /^image\//.test(block.mime));
}

export const isGoing = ({ state }: SubthreadNow) => state === "needs_you" || state === "working" || state === "later";

export const shownResults = ({ results }: ItemOf<"subthreads">) => results.filter(({ asks, isLatest, now }) => !(asks && isLatest && now?.state === "needs_you"));

const isEmpty = (item: Item) => item.is === "subthreads" && !shownResults(item).length;

export const isRunning = (step: Pick<PlacedStep, "status" | "cutOff">) => step.status === "running" && !step.cutOff;

export const answersOf = (item: Item | undefined) => (item?.is === "message" ? (item.answers ?? null) : null);

export const isMade = (item: Item) => item.is === "gallery" || item.is === "card" || item.is === "screen" || item.is === "suggestions" || item.is === "subthreads";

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

export const PR: Record<PrStatus, { tone: Tone; says: string }> = {
  conflicts: { tone: "failed", says: "Has conflicts" },
  checks_fail: { tone: "failed", says: "Checks failed" },
  changes_requested: { tone: "failed", says: "Changes requested" },
  dropped: { tone: "failed", says: "Dropped from the merge queue" },
  draft: { tone: "quiet", says: "Draft" },
  checks_run: { tone: "quiet", says: "Checks are running" },
  in_review: { tone: "quiet", says: "Waiting for review" },
  blocked: { tone: "quiet", says: "Blocked by branch rules" },
  open: { tone: "quiet", says: "Open" },
  merges_itself: { tone: "open", says: "Merges when it's ready" },
  queued: { tone: "queued", says: "In the merge queue" },
  ready: { tone: "open", says: "Ready to merge" },
  behind: { tone: "open", says: "Behind its base branch" },
  merged: { tone: "merged", says: "Merged" },
  closed: { tone: "quiet", says: "Closed" },
};

export const needsFix = (pr: Pick<PullRequest, "status">): boolean => PR[pr.status].tone === "failed";

export interface Stretch {
  key: string;
  settled: boolean;
  items: Item[];
  work: Set<Item>;
  plan: ItemOf<"plan"> | null;
  workedMs: number;
}

export function answerIn({ settled, items, work }: Stretch): ItemOf<"said" | "reply"> | null {
  const isAnswer = (item: Item): item is ItemOf<"said" | "reply"> => (item.is === "said" || item.is === "reply") && !work.has(item);
  return settled ? (items.filter(isAnswer).at(-1) ?? null) : null;
}

export const isNews = (item: Item) => item.is === "pr" || item.is === "quiet" || item.is === "subthreads";

export const isTimer = (item: Item | undefined) => item?.is === "quiet" && item.isTimer === true;

export function wokenBy({ items, leadCount }: Turn): ItemOf<"pr"> | ItemOf<"quiet"> | undefined {
  return items.slice(0, leadCount).findLast((item) => item.is === "pr" || item.is === "quiet");
}

export function isUnseen(turn: Turn): boolean {
  const news = turn.items.slice(0, turn.leadCount).filter(isNews);
  return turn.quiet && news.every(isTimer) && stretches(turn).every(({ work }) => !work.size);
}

export function lead({ items, begun, leadCount, quiet }: Turn): Item[] {
  const here = (begun ? items.slice(0, leadCount) : items).filter((item) => !isEmpty(item));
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
    if (isEmpty(item)) continue;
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
  const stays = (item: Item) => isTalk(item) || isMade(item) || item === latest || item === turn.end;
  return new Set(items.filter((item) => !stays(item)));
}

export function runningNow(turn: Turn): ItemOf<"steps"> | null {
  if (turn.state !== "running") return null;
  const running = turn.items.filter((item): item is ItemOf<"steps"> => item.is === "steps" && item.steps.some(isRunning));
  return running.findLast(({ helper }) => !helper) ?? running.at(-1) ?? null;
}
