import type { BlockRef } from "./bridge.ts";
import type { Block, Id, ModelChoice, PlanItem, PullRequest, Step } from "./proto.ts";

export type Placed = { block: Block; ref: BlockRef };
export type PlacedStep = Step & { seq: number; began: number | null; took: number | null; cutOff?: boolean };
export type Answer = { text: string; device: Id; at: number };
export type Picture = Placed & { key: string; by: Step | string };

export type Item = { key: string; at: number; rev: number } & (
  | { is: "message"; from: "you" | "thread"; content: Placed[]; duringWork: boolean }
  | { is: "said"; content: Placed[]; live: boolean }
  | { is: "reply"; content: Placed[] }
  | { is: "steps"; helper: string | null; steps: PlacedStep[]; latest: boolean }
  | { is: "plan"; items: PlanItem[] }
  | { is: "gallery"; pictures: Picture[] }
  | { is: "card"; placed: Placed; by: Step | string }
  | { is: "question"; id: Id; question: string; choices: string[]; pick: number | null; answer: Answer | "open" | "dropped" }
  | { is: "subthread"; thread: Id; title: string; finished: boolean }
  | { is: "pause"; window: string; until: number; auto: boolean; signIn?: string; resumed: number | null; over: boolean }
  | { is: "pr"; pr: PullRequest; note: string; seq: number; canAct: boolean }
  | { is: "model"; choice: ModelChoice }
  | { is: "note"; text: string }
  | { is: "quiet"; text: string }
  | { is: "stopped" }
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
  steps: number;
  answer: ItemOf<"said"> | ItemOf<"reply"> | null;
  plan: ItemOf<"plan"> | null;
  gallery: ItemOf<"gallery"> | null;
  end: ItemOf<"stopped"> | ItemOf<"failed"> | null;
  quiet: boolean;
  sinceLastMs: number | null;
  readonly files: Map<string, { added: number; removed: number }>;
  pr: PullRequest | null;
}

export function standsAlone(block: Block): boolean {
  return block.type !== "text" && block.type !== "structured";
}

export function isPicture(block: Block): boolean {
  return block.type === "image" || (block.type === "resource" && /^image\//.test(block.mime));
}

export const isRunning = (step: Pick<PlacedStep, "status" | "cutOff">) => step.status === "running" && !step.cutOff;

export function elapsed(turn: Turn, now: number): number {
  return turn.workedMs + (turn.workingSince === null ? 0 : Math.max(0, now - turn.workingSince));
}

const isMade = (item: Item) => item.is === "gallery" || item.is === "card";

function isTalk(item: Item): boolean {
  switch (item.is) {
    case "message":
    case "reply":
    case "question":
    case "note":
      return true;
    case "pause":
      return !item.over;
    case "pr":
      return item.canAct && needsFix(item.pr);
    default:
      return false;
  }
}

export function needsFix(pr: PullRequest): boolean {
  const open = pr.state === "draft" || pr.state === "open";
  return open && (pr.checks === "failing" || pr.changes_requested);
}

export interface Parts {
  above: Item[];
  subthreads: Item[];
  work: Item[];
}

export function parts(turn: Turn): Parts {
  const { items, answer, end } = turn;
  if (!turn.begun) return { above: items, subthreads: [], work: [] };
  const isDone = turn.state === "done";
  const isNews = (item: Item) => item.is === "pr" || item.is === "quiet";
  const lead = items.slice(0, turn.leadCount).filter((item) => !turn.quiet || !isNews(item));
  const rest = items.slice(turn.leadCount);
  const isAnswer = (item: Item) => isDone && !turn.quiet && item === answer;
  const isShown = (item: Item) => isTalk(item) || isMade(item);
  const above = isDone
    ? [...lead, ...rest.filter((item) => isTalk(item) || isAnswer(item)), ...rest.filter(isMade), ...(end ? [end] : [])]
    : [...lead, ...rest.filter(isShown)];
  const shown = new Set(above);
  const work = rest.filter((item) => !shown.has(item) && item !== end && !(turn.quiet && item === answer));
  const subthreads = work.filter((item) => item.is === "subthread" && (!isDone || !item.finished));
  return { above, subthreads, work };
}
