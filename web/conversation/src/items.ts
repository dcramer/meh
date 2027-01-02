import { kindOf } from "./cards/mime.ts";
import type { ArtifactMessageOrigin, BesideBlock, Block, BlockRef, CutOff, Delivered, Id, ModelChoice, Made, PermissionRow, PlanItem, PullRequest, ReplyTo, Sender, Step, SubthreadEnd, SubthreadNow, Suggestion, Widget } from "./proto.ts";
import { PR } from "./pr-status.ts";
import { parse } from "./markdown.ts";
import { closingWords, progressNotes } from "./progress-notes.ts";

export type Placed = { block: Block; ref: BlockRef };
export type PlacedStep = Step & { seq: number; began: number | null; took: number | null; cutOff?: boolean; pictures: Picture[]; its: PlacedStep[] };
export type PlacedWidget = { seq: number; widget: Widget };
export type Answers = { question: string; device: Id | null };
export type Result = { thread: Id; title: string; tookMs: number | null; end: SubthreadEnd; said: string; asks: boolean; isLatest: boolean; now: SubthreadNow | null; shown: Delivered | null };
export type Going = SubthreadNow & { thread: Id };
export type Suggested = Suggestion & { started: Id | null };
export type Picture = Placed & { key: string; by: Step | string; path?: string };

export type Item = { key: string; at: number; rev: number; workedMs: number } & (
  | { is: "message"; from: "you" | "thread" | "artifact"; sender?: Sender; artifact?: ArtifactMessageOrigin; isTask?: boolean; content: Placed[]; answers?: Answers; messageId?: Id; seq: number; replyTo?: ReplyTo }
  | { is: "said"; content: Placed[]; live: boolean; messageId: Id; seq: number }
  | { is: "reply"; content: Placed[]; messageId: Id; seq: number }
  | { is: "steps"; helper: string | null; name: string; steps: PlacedStep[] }
  | { is: "widgets"; entries: PlacedWidget[] }
  | { is: "plan"; items: PlanItem[] }
  | { is: "gallery"; pictures: Picture[] }
  | { is: "card"; placed: Placed; by: Step | string; beside?: BesideBlock[] }
  | { is: "screen"; by: string; id: string; title: string; about: string; picture: Picture | null; isOpen: boolean }
  | { is: "question"; id: Id; question: string; choices: string[]; pick: number | null; page: Placed | null; state: "open" | "answered" | "dropped" | "withdrawn" | "dismissed" }
  | { is: "secret"; id: Id; name: string; why: string; minutes: number; state: "open" | "given" | "declined" | "dropped" | "withdrawn"; device: Id | null; toldAt: number; path: string | null; until: number | null; gone: "archived" | "replaced" | null }
  | { is: "subthreads"; results: Result[] }
  | { is: "suggestions"; all: Suggested[] }
  | { is: "pause"; window: string; until: number; auto: boolean; tries?: boolean; cutOff?: CutOff; signIn?: string; resumed: number | null; over: boolean }
  | { is: "pr"; pr: PullRequest; note: string; seq: number; canAct: boolean }
  | { is: "model"; choice: ModelChoice }
  | { is: "note"; text: string; by?: Sender; mark?: "done" | "close" | "goal"; isWork?: boolean; isOutcome?: boolean; isMemory?: boolean }
  | { is: "permission"; id: Id; text: string; row: PermissionRow | null; isOver: boolean }
  | { is: "waited"; text: string; isTimer: boolean }
  | { is: "yourTurn"; text: string }
  | { is: "contact"; did: "told" | "began" | "adopted" | "read" | "stopped" | "started"; thread: Id; title: string; message: string; files: FileLink[]; project?: string }
  | { is: "away"; seq: number; last: number }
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
  readonly inSpace: boolean;
  readonly files: Map<string, { added: number; removed: number }>;
  pr: PullRequest | null;
  card: Made | null;
  passedPrOn: boolean;
  readonly stepGroups: Map<string | null, ItemOf<"steps">>;
}

export function standsAlone(block: Block): boolean {
  switch (block.type) {
    case "image":
    case "audio":
    case "resource":
    case "app":
      return true;
    case "text":
    case "structured":
    case "resource_link":
      return false;
  }
}

export const textsOf = (content: Placed[]) => content.flatMap(({ block }) => (block.type === "text" ? [block.text] : []));

export type FileLink = Extract<Block, { type: "resource_link" }>;

export const isFile = (block: Block): block is FileLink => block.type === "resource_link" && /^file:/i.test(block.uri);

export const isPage = (block: Block): block is Extract<Block, { type: "resource" }> => kindOf(block) === "html";
export const isPicture = (block: Block): boolean => kindOf(block) === "picture";

export function shownPathOf(block: Block): string | undefined {
  if (block.type === "image") return block.name || undefined;
  if (block.type === "resource" && block.uri.startsWith("meh://shown/")) {
    const rest = block.uri.slice("meh://shown/".length);
    try {
      return decodeURIComponent(rest) || undefined;
    } catch {
      return rest || undefined;
    }
  }
  return undefined;
}

export const isGoing = ({ state }: SubthreadNow) => state === "needs_you" || state === "working" || state === "later";

export const shownResults = ({ results }: ItemOf<"subthreads">) => results.filter(({ asks, isLatest, now }) => !(asks && isLatest && now?.state === "needs_you"));

const isEmpty = (item: Item) => (item.is === "subthreads" && !shownResults(item).length) || (item.is === "permission" && item.isOver);

export const isRunning = (step: Pick<PlacedStep, "status" | "cutOff">) => step.status === "running" && !step.cutOff;

export const withItsOwn = (steps: PlacedStep[]): PlacedStep[] => steps.flatMap((step) => [step, ...withItsOwn(step.its)]);

export const answersOf = (item: Item | undefined) => (item?.is === "message" ? (item.answers ?? null) : null);

const fromYou = (item: Item | undefined): item is ItemOf<"message"> & { from: "you" } => item?.is === "message" && item.from === "you";

export type Ask = ItemOf<"question"> | ItemOf<"secret">;

export const isAsk = (item: Item | undefined): item is Ask => item?.is === "question" || item?.is === "secret";

const isTold = ({ state }: Ask) => state === "answered" || state === "given" || state === "declined";

export const isPinnedResult = (result: Pick<Result, "end" | "shown">) => !!result.shown || result.end === "failed";

export function isMade(item: Item): boolean {
  if (item.is === "screen") return item.isOpen;
  if (item.is === "subthreads") return shownResults(item).some(isPinnedResult);
  return item.is === "gallery" || item.is === "card" || item.is === "suggestions";
}

function isTalk({ inSpace }: Turn, item: Item, compact: boolean): boolean {
  switch (item.is) {
    case "message":
      return !(compact && inSpace && item.from === "thread" && !item.isTask && !item.answers);
    case "reply":
    case "question":
    case "secret":
    case "yourTurn":
    case "permission":
      return true;
    case "note":
      return !item.isWork && !(compact && item.isMemory);
    case "contact":
      return !compact && (item.did === "started" || item.did === "adopted");
    case "pause":
      return item.resumed === null;
    case "pr":
      return item.canAct && needsFix(item.pr);
    default:
      return false;
  }
}

export const isDone = ({ state }: Pick<PullRequest, "state">): boolean => state === "merged" || state === "closed";
const ON_GITHUB = "https://github.com/";
const siteOf = (url: string): string => (url ? (/^[^:/]+:\/\/[^/]+\//.exec(url)?.[0].toLowerCase() ?? "") : ON_GITHUB);
export const lastingName = ({ node, url }: Pick<PullRequest, "node" | "url">): string => {
  if (!node) return url;
  const site = siteOf(url);
  return site === ON_GITHUB ? node : `${site}#${node}`;
};
export const isSamePr = (one: PullRequest, other: PullRequest): boolean => one.url === other.url || (!!one.node && lastingName(one) === lastingName(other));
export const needsFix = (pr: Pick<PullRequest, "status">): boolean => PR[pr.status].tone === "failed";

export interface Stretch {
  key: string;
  settled: boolean;
  items: Item[];
  until: Item | null;
  work: Set<Item>;
  answer: Answer | null;
  plan: ItemOf<"plan"> | null;
  workedMs: number;
}

export type Answer = ItemOf<"said" | "reply">;

export interface StretchOptions {
  compact?: boolean;
}

const streams = new WeakMap<Item, { rev: number; pending: boolean }>();

export function isPending(item: Item): boolean {
  if (item.is !== "said" || !item.live) return false;
  const known = streams.get(item);
  if (known && (!known.pending || known.rev === item.rev)) return known.pending;
  const pending = !textsOf(item.content).some((text) => /[\r\n]/.test(text) && parse(text).length > 1);
  streams.set(item, { rev: item.rev, pending });
  return pending;
}

export function lastWords(items: Item[]): Answer | null {
  const latest = items.findLast((item) => item.is === "said" || item.is === "reply" || item.is === "steps" || item.is === "away");
  return latest?.is === "said" || latest?.is === "reply" ? latest : null;
}

export const isNews = (item: Item) => item.is === "pr" || item.is === "waited" || item.is === "subthreads";

export const isTimer = (item: Item | undefined) => item?.is === "waited" && item.isTimer;

function partitionLead(turn: Turn, compact: boolean): { kept: Item[]; folded: Item[] } {
  const raw = (turn.begun ? turn.items.slice(0, turn.leadCount) : turn.items).filter((item) => !isEmpty(item));
  if (!compact || !(turn.begun || turn.inSpace)) return { kept: raw, folded: [] };
  const kept: Item[] = [];
  const folded: Item[] = [];
  for (const item of raw) {
    if (
      (item.is === "note" && item.isMemory) ||
      (item.is === "message" && turn.inSpace && item.from === "thread" && !item.isTask && !item.answers) ||
      item.is === "waited" ||
      item.is === "contact"
    ) {
      folded.push(item);
      continue;
    }
    if (item.is === "subthreads") {
      const pinned = item.results.filter(isPinnedResult);
      const unpinned = item.results.filter((result) => !isPinnedResult(result));
      if (pinned.length && unpinned.length) {
        kept.push({ ...item, results: pinned });
        folded.push({ ...item, key: `${item.key} folded`, results: unpinned });
      } else if (pinned.length) {
        kept.push(item);
      } else {
        folded.push(item);
      }
      continue;
    }
    kept.push(item);
  }
  return { kept, folded };
}

export function lead(turn: Turn, options?: StretchOptions): Item[] {
  const compact = !!options?.compact;
  const { begun, quiet } = turn;
  const here = partitionLead(turn, compact).kept;
  if (!begun || !quiet) return here;
  return stretches(turn, options).some(({ items }) => items.length > 0) ? here : here.filter((item) => !isTimer(item));
}

export function stretches(turn: Turn, options?: StretchOptions): Stretch[] {
  const compact = !!options?.compact;
  if (!turn.begun) {
    if (!compact) return [];
    const folded = partitionLead(turn, true).folded;
    if (!folded.length) return [];
    return [{
      key: turn.key,
      settled: true,
      items: folded,
      until: null,
      work: new Set(folded),
      answer: null,
      plan: null,
      workedMs: 0,
    }];
  }
  const found: Stretch[] = [];
  let items: Item[] = [];
  let steered = false;
  const opening = turn.items.slice(0, turn.leadCount).filter(fromYou);
  let written: ItemOf<"message">[] = opening.length > 1 ? opening : [];
  const foldedLead = compact ? partitionLead(turn, compact).folded : [];
  const body = [...foldedLead, ...turn.items.slice(turn.leadCount).filter((item) => !isEmpty(item))];
  for (const [at, item] of body.entries()) {
    items.push(item);
    if (!isAsk(item) && (!fromYou(item) || fromYou(body[at + 1]))) continue;
    split(turn, items, { settled: true, steered, written }, found, options);
    steered = isSteer(items);
    written = [...written, ...items.filter(fromYou)];
    items = [];
  }
  const last = body.at(-1);
  const goesOn = fromYou(last) || (isAsk(last) && isTold(last));
  const hasLive = items.some((item) => (item.is === "said" && item.live) || (item.is === "steps" && item.steps.some(isRunning)));
  if (items.length || !found.length || goesOn) split(turn, items, { settled: turn.state === "done" || (turn.state === "ahead" && !hasLive), steered, written }, found, options);
  if (!compact) bringDownPlan(turn, found);
  bringDownRunning(found);
  mergeWidgets(turn, found, compact);
  return found;
}

const isSteer = (items: Item[]) => items.some((item) => fromYou(item) && !item.answers);

type Section = { settled: boolean; steered: boolean; written: ItemOf<"message">[] };

function split(turn: Turn, all: Item[], section: Section, found: Stretch[], options?: StretchOptions) {
  const compact = !!options?.compact;
  const { settled } = section;
  const notes = notesIn(all, section, compact);
  const answers = answersIn(turn, all, section, compact);
  const first = found.length;
  let before = found.reduce((sum, { workedMs }) => sum + workedMs, 0);
  let items: Item[] = [];
  const end = (until: Item | null, workedMs = turn.workedMs) => {
    const after = found.at(-1)?.until;
    found.push({
      key: after ? `${turn.key} ${after.key}` : turn.key,
      settled: settled || until !== null,
      items,
      until,
      work: new Set(items.filter((item) => isWork(turn, item, notes, compact) && !answers.has(item))),
      answer: compact && isSteer(all) ? null : (items.find((item): item is Answer => answers.has(item)) ?? null),
      plan: null,
      workedMs: workedMs - before,
    });
    before = Math.max(before, workedMs);
    items = [];
  };
  for (const item of settled ? inOrder(turn, all) : all) {
    const isShownWithTheLast = settled && isMade(item) && !items.length && found.length > first;
    (isShownWithTheLast ? found.at(-1)!.items : items).push(item);
    if (endsAStretch(turn, item, compact)) end(item, item.workedMs);
  }
  const last = found.at(-1);
  if (settled && items.length && found.length > first && (last?.until?.is === "said" || last?.until?.is === "reply")) {
    last.items.push(...items);
    for (const item of items) if (isWork(turn, item, notes, compact)) last.work.add(item);
    last.workedMs += turn.workedMs - before;
  } else if (!settled || items.length || !found.length) end(null);
}

const isSaid = (item: Item) => item.is === "said" && !item.live;

const notesIn = (items: Item[], { settled, written }: Section, compact: boolean): Set<Item> => (compact ? progressNotes(items, settled, written) : new Set());

const LEGACY_QUIET_MARKER = /^\W*nothing for you\W*$/i;

function foldsWhole({ quiet, inSpace, items }: Turn, compact: boolean): boolean {
  if (!quiet) return false;
  if (compact && inSpace) return true;
  const last = items.findLast((item) => item.is === "said");
  return !!last && LEGACY_QUIET_MARKER.test(textsOf(last.content).join("\n\n"));
}

function endsAStretch(turn: Turn, item: Item, compact: boolean): boolean {
  if (isAsk(item) || fromYou(item)) return true;
  return !compact && !foldsWhole(turn, compact) && (isSaid(item) || isTalk(turn, item, compact) || item === turn.end);
}

function isWork(turn: Turn, item: Item, notes: Set<Item>, compact: boolean): boolean {
  if (isTalk(turn, item, compact) || isMade(item) || item === turn.end) return false;
  if (notes.has(item) || foldsWhole(turn, compact)) return true;
  return !isSaid(item) && (compact || item.is !== "widgets");
}

function answersIn(turn: Turn, items: Item[], { settled, steered }: Section, compact: boolean): Set<Item> {
  if (foldsWhole(turn, compact)) return new Set();
  const direct = steered && items.find((item) => (item.is === "said" && !isPending(item)) || item.is === "reply");
  if (compact) return direct ? new Set([direct]) : settled ? closingWords(items) : new Set();
  const latest = settled && !isSteer(items) && lastWords(items);
  return new Set([direct, latest].filter((item) => !!item));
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

function bringDownRunning(all: Stretch[]) {
  const going = all.at(-1);
  if (!going || going.settled) return;
  const running: PlacedStep[] = [];
  let rev = 0;
  for (const stretch of all.slice(0, -1)) {
    const next: Item[] = [];
    for (const item of stretch.items) {
      if (item.is !== "steps" || item.helper !== null || !item.steps.some(isRunning)) {
        next.push(item);
        continue;
      }
      const stayed = item.steps.filter((step) => !isRunning(step));
      for (const step of item.steps) if (isRunning(step)) running.push(step);
      rev += item.rev + item.steps.length;
      stretch.work.delete(item);
      if (stayed.length) {
        const rest: ItemOf<"steps"> = { ...item, steps: stayed };
        next.push(rest);
        stretch.work.add(rest);
      }
    }
    stretch.items = next;
  }
  if (!running.length) return;
  const live: ItemOf<"steps"> = {
    key: `${going.key} running`,
    is: "steps",
    at: running[0]!.began ?? 0,
    rev,
    workedMs: 0,
    helper: null,
    name: "",
    steps: running,
  };
  going.items = [live, ...going.items];
  going.work.add(live);
}

const widgetKeys = new WeakMap<Widget, string>();
function widgetKey(widget: Widget): string {
  let key = widgetKeys.get(widget);
  if (key === undefined) widgetKeys.set(widget, (key = JSON.stringify(widget)));
  return key;
}

function mergeWidgets(turn: Turn, all: Stretch[], compact: boolean) {
  for (const stretch of all) {
    const shelves = stretch.items.filter((item): item is ItemOf<"widgets"> => item.is === "widgets");
    if (!shelves.length) continue;
    const bySeq = new Map<number, PlacedWidget>();
    let rev = 0;
    for (const shelf of shelves) {
      rev += shelf.rev + 1;
      for (const entry of shelf.entries) bySeq.set(entry.seq, entry);
    }
    const sorted = [...bySeq.values()].sort((a, b) => a.seq - b.seq);
    const deduped = new Map<string, PlacedWidget>();
    for (const entry of sorted) {
      const k = widgetKey(entry.widget);
      deduped.delete(k);
      deduped.set(k, entry);
    }
    const entries = [...deduped.values()];
    if (!entries.length) continue;
    const first = shelves[0]!;
    const merged: ItemOf<"widgets"> = {
      key: `widgets ${stretch.key}`,
      is: "widgets",
      at: first.at,
      rev: rev + entries.reduce((sum, { seq }) => sum + seq, 0),
      workedMs: first.workedMs,
      entries,
    };
    const firstAt = stretch.items.indexOf(first);
    stretch.items = stretch.items.filter((item) => item.is !== "widgets");
    for (const shelf of shelves) stretch.work.delete(shelf);
    if (turn.quiet || compact) {
      const insertAt = Math.min(Math.max(0, firstAt), stretch.items.length);
      stretch.items.splice(insertAt, 0, merged);
      stretch.work.add(merged);
    } else {
      const insertAt = stretch.items.findIndex((item) => !stretch.work.has(item));
      if (insertAt < 0) stretch.items.push(merged);
      else stretch.items.splice(insertAt, 0, merged);
    }
  }
}

function inOrder(turn: Turn, items: Item[]): Item[] {
  const isLast = (item: Item) => isAsk(item) || fromYou(item) || item === turn.end;
  const said = beforeTheAnswer(items);
  return [...said.filter((item) => !isMade(item) && !isLast(item)), ...said.filter(isMade), ...said.filter(isLast)];
}

function beforeTheAnswer(items: Item[]): Item[] {
  const answer = items.findLastIndex((item) => item.is === "said" || item.is === "reply");
  const isLate = (item: Item, at: number) => at > answer && item.is === "screen" && !item.isOpen;
  if (answer < 0 || !items.some(isLate)) return items;
  const onTime = items.filter((item, at) => !isLate(item, at));
  return onTime.toSpliced(answer, 0, ...items.filter(isLate));
}

export function runningNow(turn: Turn): { steps: PlacedStep[]; isHelper: boolean } | null {
  if (turn.state !== "running") return null;
  const groups = turn.items.filter((item): item is ItemOf<"steps"> => item.is === "steps");
  const steps = groups.findLast(({ helper, steps }) => helper === null && steps.some(isRunning))?.steps.filter(isRunning);
  if (steps) return { steps, isHelper: false };
  const ofHelpers = groups.flatMap(({ steps }) => withItsOwn(steps)).filter((step) => step.helper !== undefined && isRunning(step));
  const last = ofHelpers.at(-1);
  return last ? { steps: ofHelpers.filter(({ helper }) => helper === last.helper), isHelper: true } : null;
}

export const isDoingSomething = ({ items }: Stretch): boolean => items.some((item) => item.is === "steps" && item.helper === null && item.steps.some(isRunning));

const isNote = ({ work }: Stretch, item: Item): item is ItemOf<"said"> => item.is === "said" && !item.live && work.has(item);

export const hasNotes = (stretch: Stretch): boolean => stretch.items.some((item) => isNote(stretch, item));

export function latestNote(stretch: Stretch): { text: string; isBelowTheRest: boolean } | null {
  const { settled, items, work } = stretch;
  const at = items.findLastIndex((item) => isNote(stretch, item));
  const note = items[at];
  if (settled || note?.is !== "said") return null;
  const text = textsOf(note.content).join(" ").replace(/\s+/g, " ").trim();
  const lastShown = items.findLastIndex((item) => !work.has(item));
  return { text, isBelowTheRest: lastShown >= 0 && lastShown < at };
}

export function picturesIn({ items, work }: Stretch): Picture[] {
  const pictures = items.filter((item) => work.has(item)).flatMap((item) => {
    if (item.is === "steps") return withItsOwn(item.steps).flatMap(({ pictures }) => pictures);
    return item.is === "screen" && item.picture ? [item.picture] : [];
  });
  return pictures.sort((a, b) => a.ref.seq - b.ref.seq || a.ref.index - b.ref.index);
}
