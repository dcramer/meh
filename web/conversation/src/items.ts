import type { BlockRef } from "./bridge.ts";
import type { Block, Id, ModelChoice, PlanItem, PullRequest, Step } from "./proto.ts";

export type Placed = { block: Block; ref: BlockRef };
export type PlacedStep = Step & { seq: number; began: number | null; took: number | null; cutOff?: boolean };
export type Answer = { text: string; device: Id; at: number };
export type Picture = Placed & { key: string; by: Step | string };

export type Item = { key: string; at: number; rev: number } & (
  | { is: "message"; from: "you" | "thread"; content: Placed[]; duringWork: boolean }
  | { is: "said"; content: Placed[]; live: boolean; timed: boolean }
  | { is: "reply"; content: Placed[] }
  | { is: "steps"; helper: string | null; steps: PlacedStep[]; latest: boolean }
  | { is: "plan"; items: PlanItem[] }
  | { is: "gallery"; pictures: Picture[] }
  | { is: "card"; placed: Placed; by: Step | string }
  | { is: "question"; id: Id; question: string; choices: string[]; pick: number | null; answer: Answer | "open" | "dropped" }
  | { is: "subthread"; thread: Id; title: string; summary: string | null }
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

export function isWork(item: Item): boolean {
  switch (item.is) {
    case "said":
    case "steps":
    case "quiet":
    case "model":
    case "pause":
      return true;
    case "plan":
      return item.items.every((one) => one.status === "done");
    default:
      return false;
  }
}

export interface Parts {
  lead: Item[];
  body: Item[];
  answer: Item | null;
  end: Item | null;
  folds: boolean;
}

export function parts(turn: Turn, opened: boolean): Parts {
  const { items, answer, end } = turn;
  if (!turn.begun) return { lead: items.filter((item) => item !== end), body: [], answer: null, end, folds: false };
  const lead = items.slice(0, turn.leadCount);
  const rest = items.slice(turn.leadCount);
  if (turn.state !== "done") return { lead, body: rest, answer: null, end: null, folds: false };
  const asItHappened = rest.filter((item) => item !== end);
  const folds = asItHappened.some((item) => item !== answer && isWork(item));
  if (opened) return { lead, body: asItHappened, answer: null, end, folds };
  return { lead, body: asItHappened.filter((item) => item !== answer && !isWork(item)), answer, end, folds };
}
