import type { ArtifactMessageOrigin, BackgroundTask, BesideBlock, Block, Event, EventKind, FileChange, GoalEnd, Id, Live, Made, PermissionEnd, PermissionRow, PullRequest, ReplyTo, ScreenRef, Sender, Sending, Step, SubthreadNow, Wait, Widget } from "./proto.ts";
import { artifactIdOf, isArtifactCardBlock, isArtifactOpenBlock, mergeArtifactBlock } from "./artifact-card.ts";
import { type Answers, type Item, type ItemOf, type Placed, type PlacedStep, type Going, type Result, type Turn, isAsk, isDone, isFile, isGoing, isNews, isPage, isPicture, isPinnedResult, isRunning, isSamePr, lastWords, lastingName, needsFix, shownPathOf, standsAlone, withItsOwn } from "./items.ts";
import { introduction, isOutsidePath } from "./formatters.ts";
import { date } from "./time.ts";

export type Unsent = Pick<Sending, "goes_back" | "busy" | "waits_for" | "not_sent">;

export interface Queued {
  id: Id;
  from: "you" | "thread" | "artifact";
  sender?: Sender;
  artifact?: ArtifactMessageOrigin;
  content: Block[];
  seq: number;
  originSeq?: number;
  held?: boolean;
  unsent?: Unsent;
  answers?: Answers;
  replyTo?: ReplyTo;
}

export interface Spot {
  turn: Turn;
  item: Item | null;
  step: string | null;
}

export interface Move {
  message: Id;
  before: Id | null;
}

export function moved(queue: readonly Queued[], { message, before }: Move): Queued[] {
  const one = queue.find(({ id }) => id === message);
  if (!one || before === message) return [...queue];
  const others = queue.filter((other) => other !== one);
  const at = others.findIndex(({ id }) => id === before);
  return others.toSpliced(at < 0 ? others.length : at, 0, one);
}

export const textOf = (content: Block[]) => content.flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n\n");

const LATEST_STEPS = 4;

const workedAt = ({ workedMs, workingSince }: Turn, at: number) => workedMs + (workingSince === null ? 0 : Math.max(0, at - workingSince));

const ARCHIVED: Record<string, string> = {
  merged: ", because its pull request was merged",
  closed: ", because its pull request was closed",
  empty: ", because it hadn't been used for a day",
  unused: ", because it hadn't been used for a while",
  with_parent: ", along with the thread above it",
};

const GOAL_OVER: Record<GoalEnd, string> = {
  met: "**Goal met.**",
  dropped: "Goal dropped.",
  cleared: "You cleared the goal.",
  unknown: "The goal is over.",
};

type Of<K extends Item["is"]> = { turn: Turn; item: ItemOf<K> };
type Begun = { readonly turn: Turn; readonly group: ItemOf<"steps">; readonly among: PlacedStep[]; step: PlacedStep };
type Fresh = Item extends infer I ? (I extends Item ? Omit<I, "at" | "rev" | "workedMs"> : never) : never;

const SAYS_NOTHING_OF_THE_TURN: ReadonlySet<Event["kind"]> = new Set([
  "message_edited", "message_removed", "message_held", "message_moved", "background",
  "renamed", "pinned", "unread", "trying", "noted", "wake_ups", "responded", "context_used", "checked_out", "blocked", "memory_changed",
  "handed_off", "unknown",
]);

const PERMISSION_MARKS: Partial<Record<PermissionEnd, "done" | "close">> = { done: "done", declined: "close" };

export class Turns {
  readonly #inSpace: boolean;
  readonly all: Turn[] = [];
  readonly queue: Queued[] = [];
  readonly #heard = new Set<Id>();
  #isTold = false;
  going: Going[] = [];
  asideRev = 0;
  news = 0;
  #changed = new Set<Turn>();
  #steps = new Map<string, Begun>();
  #subjects = new Map<string, string>();
  #lastOf = new Map<string, Begun[]>();
  #behind = new Set<string>();
  #questions = new Map<Id, Of<"question">>();
  #secrets = new Map<Id, Of<"secret">>();
  #given: Of<"secret">[] = [];
  #began = new Map<Id, { title: string; at: number }>();
  #results = new Map<Id, (Of<"subthreads"> & { result: Result })[]>();
  #suggestions = new Map<Id, Of<"suggestions">>();
  #offers = new Set<Id>();
  #pause: Of<"pause"> | null = null;
  #news = new Set<Of<"pr">>();
  #stopped: Of<"stopped"> | null = null;
  #yourTurn: Of<"yourTurn"> | null = null;
  #waits = new Map<Id, Wait>();
  #awaited: { wait: Wait; line: Of<"waited"> } | null = null;
  #pr: PullRequest | null = null;
  #now: Record<Id, SubthreadNow> = {};
  #made: Made[] = [];
  #widgets = new Map<number, Widget>();
  #widgetSpots = new Map<number, { turn: Turn; after: Item | null; at: number }>();
  #skippedRanges: { first: number; last: number; turn: Turn; after: Item | null; at: number }[] = [];
  #screens = new Map<string, Of<"screen">>();
  #openNow = new Set<string>();
  #worked: Turn | null = null;
  #permissions = new Map<Id, PermissionRow>();
  #permissionItems = new Map<Id, Of<"permission">>();
  #permissionsOver = new Set<Id>();
  #awaitsTask = false;
  #unread: { at: number; seq: number } | null = null;

  constructor(inSpace = false) {
    this.#inSpace = inSpace;
  }

  get last(): Turn | undefined {
    return this.all.at(-1);
  }

  get isReading(): boolean {
    return this.#unread !== null;
  }

  get question(): Of<"question"> | null {
    return [...this.#questions.values()].findLast(({ item }) => item.state === "open") ?? null;
  }

  get secret(): Of<"secret"> | null {
    return [...this.#secrets.values()].at(-1) ?? null;
  }

  isStillSending({ id, starts }: Sending): boolean {
    return starts ? !this.#isTold : !this.#heard.has(id);
  }

  spot(event: Event): Spot | null {
    const { seq } = event;
    const keys = "id" in event ? [`answer ${event.id}`, event.id, String(seq)] : [String(seq)];
    for (const turn of this.all.toReversed()) {
      for (const item of turn.items.toReversed()) {
        const step = item.is === "steps" ? withItsOwn(item.steps).find((one) => one.seq === seq) : undefined;
        if (step || (event.kind !== "step" && (keys.includes(item.key) || (event.kind === "suggested" && item.is === "suggestions" && item.all.some(({ id }) => id === event.id))))) return { turn, item, step: step?.id ?? null };
      }
    }
    const turn = this.all.findLast(({ key }) => Number(key.slice("turn ".length)) <= seq) ?? this.all[0];
    return turn ? { turn, item: null, step: null } : null;
  }

  latestOf(helper: string): PlacedStep[] {
    return (this.#lastOf.get(helper) ?? []).map(({ step }) => step);
  }

  showBehind(tasks: readonly BackgroundTask[]) {
    this.#behind = new Set(tasks.flatMap(({ helper }) => helper ?? []));
    for (const begun of this.#steps.values()) this.#settle(begun);
  }

  changes(): Set<Turn> {
    const changed = this.#changed;
    this.#changed = new Set();
    return changed;
  }

  apply(event: Event, widget?: Widget) {
    if (widget) this.#widgets.set(event.seq, widget);
    const isQueued = event.kind === "user_message" && event.queued;
    if (!isQueued && !SAYS_NOTHING_OF_THE_TURN.has(event.kind)) this.begin();
    this.#happens(event);
    if (!this.#hasMoreToRead) this.begin();
  }

  showWidgets(widgets: ReadonlyMap<number, Widget> | Record<string, Widget>) {
    this.#widgets.clear();
    if (widgets instanceof Map) {
      for (const [seq, widget] of widgets) this.#widgets.set(seq, widget);
    } else {
      for (const [seq, widget] of Object.entries(widgets)) this.#widgets.set(Number(seq), widget);
    }
  }

  applyWidget(seq: number, widget: Widget): boolean {
    this.#widgets.set(seq, widget);
    const key = `widget ${seq}`;
    for (const turn of this.all.toReversed()) {
      const existing = turn.items.find((item) => item.is === "widgets" && item.key === key);
      if (existing?.is === "widgets") {
        if (JSON.stringify(existing.entries[0]?.widget) === JSON.stringify(widget)) return false;
        existing.entries = [{ seq, widget }];
        this.#touch(turn, existing);
        return true;
      }
    }
    const spot =
      this.#widgetSpots.get(seq) ??
      this.#skippedRanges.findLast(({ first, last }) => seq >= first && seq <= last);
    if (!spot) return false;
    const { turn, after, at } = spot;
    const insertAt = after ? turn.items.indexOf(after) + 1 : 0;
    const atIndex = insertAt > 0 ? insertAt : turn.items.length;
    const fresh: ItemOf<"widgets"> = {
      key,
      is: "widgets",
      at,
      rev: 0,
      workedMs: after?.workedMs ?? turn.workedMs,
      entries: [{ seq, widget }],
    };
    turn.items.splice(atIndex, 0, fresh);
    this.#touch(turn);
    return true;
  }

  clearWidgetsInRange(first: number, last: number, keep: ReadonlySet<number>): boolean {
    for (const seq of [...this.#widgets.keys()]) {
      if (seq >= first && seq <= last && !keep.has(seq)) this.#widgets.delete(seq);
    }
    let changed = false;
    for (const turn of this.all) {
      const before = turn.items.length;
      turn.items.splice(
        0,
        turn.items.length,
        ...turn.items.filter(
          (item) =>
            item.is !== "widgets" ||
            item.entries.some(({ seq }) => seq < first || seq > last || keep.has(seq)),
        ),
      );
      if (turn.items.length !== before) {
        this.#touch(turn);
        changed = true;
      }
    }
    return changed;
  }

  begin() {
    if (!this.#unread) return;
    const { at, seq } = this.#unread;
    this.#unread = null;
    this.asideRev++;
    this.#open(String(seq));
    this.#start(at, seq);
  }

  get #hasMoreToRead(): boolean {
    return this.queue.some(({ held }) => !held);
  }

  #happens(event: Event) {
    const { seq, at_ms: at } = event;
    const key = String(seq);
    switch (event.kind) {
      case "created":
        this.#awaitsTask = !!event.parent;
        break;
      case "user_message": {
        const { id, device, from: sender, artifact } = event;
        const replyTo = event.reply_to ?? undefined;
        if (device !== null && !artifact && !event.queued) this.#dropQuestions();
        this.#heard.add(id);
        this.#isTold ||= device !== null && !artifact;
        const from = artifact ? "artifact" : device === null ? "thread" : "you";
        const message: Queued = { id, from, ...(sender && { sender }), ...(artifact && { artifact }), content: withoutIntroduction(event.content, sender), seq, originSeq: seq, ...(replyTo && { replyTo }) };
        if (event.queued) {
          this.queue.push(message);
          this.asideRev++;
        } else this.#take([message], at);
        break;
      }
      case "delivered":
        this.#take(this.#unqueue(...event.messages, ...(event.answers ?? [])), at);
        break;
      case "message_edited": {
        const queued = this.queue.find((message) => message.id === event.id);
        if (queued) Object.assign(queued, { content: withoutIntroduction(event.content, queued.sender), seq });
        this.asideRev++;
        break;
      }
      case "message_removed":
        this.#unqueue(event.id);
        break;
      case "message_held": {
        const queued = this.queue.find((message) => message.id === event.id);
        if (queued) queued.held = event.held;
        this.asideRev++;
        break;
      }
      case "message_moved":
        this.queue.splice(0, this.queue.length, ...moved(this.queue, { message: event.id, before: event.before ?? null }));
        this.asideRev++;
        break;
      case "turn_started":
        this.#start(at, seq);
        break;
      case "turn_finished":
        this.#finish(event, at);
        break;
      case "agent_message": {
        const content = place(event.content, seq);
        const { turn, item } = this.#said(event.id) ?? {};
        if (turn && item) {
          this.#markBegun(turn);
          Object.assign(item, { content, at, workedMs: workedAt(turn, at), live: false, seq });
          this.#touch(turn, item);
        } else this.#say({ key: event.id, is: "said", content, live: false, messageId: event.id, seq }, at, this.#workTurn());
        break;
      }
      case "replied": {
        const { turn, item } = this.#say({ key: event.id, is: "reply", content: place(event.content, seq), messageId: event.id, seq }, at, this.#workTurn());
        this.#startClock(turn, at);
        turn.answer = item;
        this.news++;
        break;
      }
      case "step":
        this.#step(event, at, seq);
        break;
      case "shown": {
        if (event.by === "artifact" && event.content.every((block) => isArtifactOpenBlock(block, event.by))) break;
        const turn = this.#workTurn();
        this.#startClock(turn, at);
        this.#standAlone(turn, place(event.content, seq), String(seq), event.by, at);
        break;
      }
      case "screen_used": {
        const turn = this.#workTurn();
        const { by, id, title, about = "" } = event;
        const [placed] = place(event.content, seq);
        const screen = `${by}/${id}`;
        const picture = placed ? { ...placed, key: `${seq}/0`, by } : null;
        const latest = this.#screens.get(screen);
        if (latest?.turn === turn) {
          Object.assign(latest.item, { title, about, picture: picture ?? latest.item.picture });
          this.#touch(turn, latest.item);
          break;
        }
        if (latest) this.#opens(latest, false);
        const isOpen = this.#openNow.has(screen);
        this.#screens.set(screen, this.#push(turn, { key: `screen ${turn.key} ${screen}`, is: "screen", by, id, title, about, picture, isOpen }, at));
        break;
      }
      case "plan": {
        const turn = this.#workTurn();
        this.#startClock(turn, at);
        if (turn.plan) {
          turn.plan.items = event.items;
          turn.items.push(...turn.items.splice(turn.items.indexOf(turn.plan), 1));
          this.#touch(turn, turn.plan);
        } else turn.plan = this.#push(turn, { key, is: "plan", items: event.items }, at).item;
        break;
      }
      case "compacted":
        this.#say({ key, is: "note", isWork: true, text: "Compacted the conversation to make room." }, at, this.#workTurn());
        break;
      case "waiting":
        this.#waits.set(event.id, event);
        break;
      case "wait_over": {
        const wait = this.#waits.get(event.id);
        if (!event.note || this.#hasResultsOf(wait)) break;
        const line = this.#say({ key, is: "waited", text: event.note, isTimer: wait?.for.what === "time" }, at, this.#between(seq));
        this.#awaited = wait ? { wait, line } : null;
        break;
      }
      case "note":
        if (event.permission?.end) this.#permissionIsOver(event.permission.id, { key, is: "note", text: event.text, mark: PERMISSION_MARKS[event.permission.end], isOutcome: true }, at, seq);
        else if (event.permission) this.#asksPermission(event.permission.id, { key, text: event.text }, at, seq);
        else if (event.waits_for_you) this.#handToYou({ key, is: "yourTurn", text: event.text }, at, seq);
        else this.#say({ key, is: "note", text: event.text }, at, this.#between(seq));
        break;
      case "goal_edited":
        this.#say({ key, is: "note", text: "You changed the goal.", mark: "goal" }, at, this.#between(seq));
        break;
      case "goal_over":
        this.#say({ key, is: "note", text: [GOAL_OVER[event.end], event.note].filter(Boolean).join(" "), mark: event.end === "met" ? "done" : "goal" }, at, this.#between(seq));
        break;
      case "asked": {
        const { id, question, choices, pick } = event;
        this.#dropQuestions();
        const asked = this.#say({ key: id, is: "question", id, question, choices, pick, page: null, state: "open" }, at);
        asked.item.page = lastPage(asked.turn);
        this.#questions.set(id, asked);
        if (event.offer) this.#offers.add(id);
        this.#stopClock(asked.turn, at);
        break;
      }
      case "answered": {
        const asked = this.#questions.get(event.id);
        if (!asked) break;
        this.#questions.delete(event.id);
        asked.item.state = "answered";
        this.#touch(asked.turn, asked.item);
        const isElsewhere = this.#offers.has(event.id) && event.answer === asked.item.choices[0];
        if (isElsewhere) break;
        const { from: sender } = event;
        const answers = { question: asked.item.question, device: sender ? null : event.device };
        const message: Queued = { id: event.id, from: sender ? "thread" : "you", ...(sender && { sender }), content: [{ type: "text", text: event.answer }], seq, answers };
        if (event.queued) {
          this.#startClock(asked.turn, at);
          this.queue.push(message);
          this.asideRev++;
        } else this.#take([message], at);
        break;
      }
      case "question_withdrawn": {
        const { id, question } = event;
        const state = event.dismissed ? "dismissed" : "withdrawn";
        const asked = this.#questions.get(id);
        if (!asked) {
          this.#say({ key: id, is: "question", id, question, choices: [], pick: null, page: null, state }, at, this.#askedIn());
          break;
        }
        this.#questions.delete(id);
        asked.item.state = state;
        this.#touch(asked.turn, asked.item);
        if (event.dismissed) this.#startClock(asked.turn, at);
        break;
      }
      case "secret_asked": {
        const { id, name, why, minutes } = event;
        this.#dropQuestions();
        const asked = this.#say({ key: id, is: "secret", id, name, why, minutes, state: "open", device: null, toldAt: at, path: null, until: null, gone: null }, at);
        this.#secrets.set(id, asked);
        this.#stopClock(asked.turn, at);
        break;
      }
      case "secret_given": {
        const given = this.#toldOf(event, at, "given");
        if (!given) break;
        Object.assign(given.item, { path: event.path, until: event.until_ms });
        this.#forgetSecrets(at, "replaced", given.item.name);
        this.#given.push(given);
        break;
      }
      case "secret_declined":
        this.#toldOf(event, at, "declined");
        break;
      case "secret_withdrawn": {
        const asked = this.#secrets.get(event.id);
        if (!asked) {
          this.#say({ key: event.id, is: "secret", id: event.id, name: event.name, why: "", minutes: 0, state: "withdrawn", device: null, toldAt: at, path: null, until: null, gone: null }, at, this.#askedIn());
          break;
        }
        this.#secrets.delete(event.id);
        asked.item.state = "withdrawn";
        this.#touch(asked.turn, asked.item);
        break;
      }
      case "suggested": {
        const turn = this.#working();
        const { id, title, why, prompt, project, subthread } = event;
        turn.suggestions ??= this.#push(turn, { key, is: "suggestions", all: [] }, at).item;
        turn.suggestions.all.push({ id, title, why, prompt, ...(project && { project }), ...(subthread && { subthread }), started: null });
        this.#suggestions.set(id, { turn, item: turn.suggestions });
        this.#touch(turn, turn.suggestions);
        break;
      }
      case "suggestion_over":
        this.#endSuggestion(event.id, event.end === "started" ? event.thread : null, at);
        break;
      case "thread_split_off":
        if (event.subthread) this.#began.set(event.thread, { title: event.title, at });
        this.#say({ key, is: "contact", did: "started", thread: event.thread, title: event.title, message: "", files: [], ...(event.project && { project: event.project.name }) }, at);
        break;
      case "subthread_started": {
        const { thread, title } = event;
        this.#began.set(thread, { title, at });
        this.#say({ key, is: "contact", did: "began", thread, title, message: "", files: (event.files ?? []).filter(isFile) }, at, this.#workTurn());
        break;
      }
      case "subthread_adopted":
        this.#began.set(event.thread, { title: event.title, at });
        this.#say({ key, is: "contact", did: "adopted", thread: event.thread, title: event.title, message: "", files: [] }, at);
        break;
      case "parent_changed":
        this.#say({ key, is: "note", text: event.parent ? "Adopted by" : "Made top-level.", by: event.parent }, at, this.#between(seq));
        break;
      case "subthread_finished":
        this.#showResult(event, this.#between(seq), key, at);
        this.#leaveOutWhatResultsSay();
        break;
      case "thread_told":
        this.#say({ key, is: "contact", did: "told", thread: event.thread, title: event.title, message: event.message, files: (event.files ?? []).filter(isFile) }, at, this.#workTurn());
        break;
      case "thread_read":
      case "thread_stopped": {
        const did = event.kind === "thread_read" ? "read" : "stopped";
        const last = this.last && this.#latest(this.last);
        const isAgain = last?.is === "contact" && last.did === did && last.thread === event.thread;
        if (!isAgain) this.#say({ key, is: "contact", did, thread: event.thread, title: event.title, message: "", files: [] }, at, this.#workTurn());
        break;
      }
      case "model_changed": {
        const turn = this.#between(seq);
        const last = this.#latest(turn);
        if (last?.is !== "model") this.#say({ key, is: "model", choice: event.choice }, at, turn);
        else {
          last.choice = event.choice;
          this.#touch(turn, last);
        }
        break;
      }
      case "paused": {
        const { window, until_ms: until, auto_resume: auto, tries_again: tries, cut_off: cutOff } = event;
        if (tries && this.#triedInVain()) {
          const { turn, item } = this.#pause!;
          Object.assign(item, { until, auto, resumed: null, over: false });
          this.#rest(turn, at);
          this.#touch(turn, item);
          break;
        }
        if (this.#pause && !this.#pause.item.over) {
          const { turn, item } = this.#pause;
          Object.assign(item, { until, auto, window: window || item.window });
          this.#touch(turn, item);
          break;
        }
        this.#hold({ key, is: "pause", window, until, auto, tries, cutOff, resumed: null, over: false }, at, seq);
        break;
      }
      case "sign_in_needed":
        this.#hold({ key, is: "pause", window: "", until: 0, auto: false, signIn: event.text, resumed: null, over: false }, at, seq);
        break;
      case "resumed":
        this.#resume(at);
        break;
      case "pr_changed": {
        const isIts = (pr: PullRequest | null, isNewer: boolean) => !pr || isSamePr(pr, event.pr) || (!!event.note && (isNewer || isDone(pr)));
        if (event.note || !needsFix(event.pr)) this.#newsIsSeen(event.pr);
        if (isIts(this.#pr, !isDone(event.pr))) this.#pr = event.pr;
        const turn = event.note ? this.#between(seq) : this.last;
        if (event.note && turn) this.#news.add(this.#say({ key, is: "pr", pr: event.pr, note: event.note, seq, canAct: true }, at, turn));
        const isUnderWay = turn?.state === "running" || turn?.state === "paused";
        const has = this.#thatHas(event.pr);
        const worked = this.#worked;
        if (isUnderWay && isIts(turn.pr, !isDone(event.pr))) this.#givePr(turn, event.pr);
        else if (has) this.#givePr(has, event.pr);
        else if (!isUnderWay && worked && isIts(worked.pr, false) && (worked.pr || hasRepoChanges(worked))) this.#givePr(worked, event.pr);
        break;
      }
      case "archived":
        this.#dropQuestions();
        this.#forgetSecrets(at, "archived");
        this.#takeBack();
        this.showBehind([]);
        this.#endPause();
        this.#say({ key, is: "note", text: event.by ? "Archived by" : `Archived${ARCHIVED[event.why] ?? ""}.`, by: event.by, ...(event.why === "merged" && { mark: "done" }) }, at, this.#between(seq));
        break;
      case "restored":
        this.#say({ key, is: "note", text: "Restored from the archive." }, at, this.#between(seq));
        break;
      case "expired":
        this.#say({ key, is: "note", text: `Expired on ${date(at)}. Only the conversation was kept.` }, at, this.#between(seq));
        break;
      case "skipped":
        this.#skip(event, at);
        break;
      case "memory_changed":
        this.#say({ key, is: "note", text: "Memory updated", isMemory: true }, at, this.#between(seq));
        break;
      case "background":
        this.showBehind(event.tasks);
        break;
      case "renamed":
      case "pinned":
      case "unread":
      case "trying":
      case "noted":
      case "wake_ups":
      case "responded":
      case "context_used":
      case "checked_out":
      case "blocked":
      case "goal_set":
      case "goal_resumed":
      case "goal_stuck":
      case "handed_off":
      case "unknown":
        break;
      default:
        event satisfies never;
    }
  }

  hear(live: Extract<Live, { live: "text" }>, at: number) {
    this.begin();
    const turn = this.last;
    if (!turn || turn.state === "done") return;
    this.#markBegun(turn);
    const known = this.#said(live.message)?.item;
    if (!known) {
      const block: Block = { type: "text", text: live.append };
      const content = [{ block, ref: { seq: 0, index: 0 } }];
      this.#say({ key: live.message, is: "said", content, live: true, messageId: live.message, seq: 0 }, at, turn);
    } else if (known.live) {
      const block = known.content[0]!.block as Extract<Block, { type: "text" }>;
      block.text += live.append;
      this.#touch(turn, known);
    }
  }

  goOnFrom(before: Turns) {
    const live = before.last?.items.findLast((item) => item.is === "said" && item.live);
    if (live?.is !== "said") return;
    const text = live.content.map(({ block }) => (block.type === "text" ? block.text : "")).join("");
    this.hear({ live: "text", message: live.key, append: text }, live.at);
  }

  #skip({ seq, last, steps, files }: Extract<Event, { kind: "skipped" }>, at: number) {
    const turn = this.#workTurn();
    this.#startClock(turn, at);
    this.#endStepGroups(turn);
    for (const file of files ?? []) change(turn, file, 1);
    if (steps) this.#push(turn, { key: `away ${seq}`, is: "away", seq, last }, at);
    this.#skippedRanges.push({ first: seq, last, turn, after: this.#latest(turn) ?? null, at });
    const placed: [number, Widget][] = [];
    for (const [atSeq, widget] of this.#widgets) {
      if (atSeq >= seq && atSeq <= last) placed.push([atSeq, widget]);
    }
    placed.sort((a, b) => a[0] - b[0]);
    for (const [atSeq, widget] of placed) this.#putWidget(turn, atSeq, widget, at);
  }

  #working(): Turn {
    return this.last ?? this.#open("0");
  }

  #workTurn(): Turn {
    const turn = this.#working();
    this.#markBegun(turn);
    return turn;
  }

  #markBegun(turn: Turn) {
    if (turn.begun) return;
    turn.leadCount = turn.items.findLastIndex((item) => item.is === "message" || isNews(item)) + 1;
    turn.begun = true;
    for (const item of turn.items.slice(turn.leadCount)) {
      if (item.is !== "note" || item.isOutcome) continue;
      item.isWork = true;
      this.#touch(turn, item);
    }
    this.#touch(turn);
  }

  #showResult({ thread, title, summary, end, waits_for_you, shown }: Extract<EventKind, { kind: "subthread_finished" }>, turn: Turn, key: string, at: number) {
    const now = this.#now[thread] ?? null;
    const known = this.#began.get(thread);
    const began = known?.at ?? now?.began_ms;
    const result: Result = {
      thread, title: known?.title ?? (title || now?.title || "Subthread"), tookMs: began === undefined ? null : Math.max(0, at - began),
      end, said: summary, asks: waits_for_you ?? false, isLatest: true, now, shown: shown ?? null,
    };
    const before = this.#results.get(thread) ?? [];
    for (const one of before) {
      if (!one.result.isLatest) continue;
      one.result.isLatest = false;
      this.#touch(one.turn, one.item);
    }
    const last = turn.items.length > turn.leadCount ? this.#latest(turn) : null;
    const sameVisibility = last?.is === "subthreads" && (!turn.begun || (last.results.length > 0 && isPinnedResult(last.results[0]!) === isPinnedResult(result)));
    if (!sameVisibility) {
      this.#results.set(thread, [...before, { ...this.#say({ key, is: "subthreads", results: [result] }, at, turn), result }]);
      return;
    }
    const same = last.results.findIndex((one) => one.thread === thread);
    last.results.splice(same < 0 ? last.results.length : same, 1, result);
    this.#results.set(thread, [...before.filter(({ item }) => item !== last), { turn, item: last, result }]);
    this.#touch(turn, last);
  }

  #endSuggestion(id: Id, started: Id | null, at: number) {
    const shown = this.#suggestions.get(id);
    if (!shown) return;
    this.#suggestions.delete(id);
    const { turn, item } = shown;
    const one = item.all.find((entry) => entry.id === id);
    if (started && one?.subthread) this.#began.set(started, { title: one.title, at });
    item.all = item.all.flatMap((one) => (one.id !== id ? [one] : started ? [{ ...one, started }] : []));
    if (!item.all.length) {
      turn.items.splice(turn.items.indexOf(item), 1);
      turn.suggestions = null;
    }
    this.#touch(turn, item);
  }

  #hasResultsOf(wait: Wait | undefined): boolean {
    if (wait?.for.what !== "threads" || this.last?.state !== "ahead") return false;
    const all = wait.for.threads.map((thread) => this.#results.get(thread)?.at(-1));
    return all.every((one) => one) && all.some((one) => one!.turn === this.last);
  }

  #askedIn(): Turn {
    const [before, last] = [this.all.at(-2), this.#working()];
    const hasDoneNothing = !last.begun || last.items.length === last.leadCount;
    return hasDoneNothing && before ? before : last;
  }

  #between(seq: number): Turn {
    const last = this.last;
    return last && last.state !== "done" ? last : this.#open(String(seq));
  }

  #open(key: string): Turn {
    const before = this.last;
    if (before && before.state !== "done") this.#close(before);
    const turn: Turn = {
      key: `turn ${key}`, rev: 0, items: [], state: "ahead", begun: false, leadCount: 0, workedMs: 0, workingSince: null,
      answer: null, plan: null, gallery: null, suggestions: null, end: null, quiet: false, inSpace: this.#inSpace, files: new Map(), pr: null, card: null, passedPrOn: false,
      stepGroups: new Map(),
    };
    this.all.push(turn);
    for (const [id, { step }] of this.#steps) if (step.status !== "running") this.#steps.delete(id);
    this.#touch(turn);
    return turn;
  }

  #take(messages: Queued[], at: number) {
    if (!messages.length) return;
    this.#goesOn();
    const turn = this.#taking(messages[0]!.seq);
    const beginsIt = turn.begun && turn.items.length === turn.leadCount;
    if (turn.begun && !beginsIt && messages.some(({ from }) => from === "you")) turn.answer = null;
    for (const { id, from, sender, artifact, content, seq, originSeq, answers, replyTo } of messages) {
      const isTask = this.#awaitsTask && from === "thread";
      this.#awaitsTask = false;
      const key = answers ? `answer ${id}` : id;
      const messageId = answers ? undefined : id;
      this.#say({ key, is: "message", from, ...(sender && { sender }), ...(artifact && { artifact }), ...(isTask && { isTask }), content: place(content, seq), answers, ...(messageId && { messageId }), seq: originSeq ?? seq, ...(replyTo && { replyTo }) }, at, turn);
    }
    if (messages.some(({ answers }) => answers)) this.#startClock(turn, at);
    if (beginsIt) turn.leadCount = turn.items.length;
  }

  #taking(seq: number): Turn {
    const { last } = this;
    if (last?.state === "running") return last;
    const joins = last?.state === "ahead" && !last.begun && (!last.items.length || last.items.some((item) => item.is === "message"));
    return joins ? last : this.#open(String(seq));
  }

  #unqueue(...ids: Id[]): Queued[] {
    const taken = this.queue.filter(({ id }) => ids.includes(id));
    if (!taken.length) return [];
    this.asideRev++;
    this.queue.splice(0, this.queue.length, ...this.queue.filter((message) => !taken.includes(message)));
    return taken;
  }

  #start(at: number, seq: number) {
    for (const news of this.#news) this.#isSeen(news);
    this.#goesOn();
    const last = this.last;
    if (last?.state === "running") return;
    if (last?.state === "done" && this.#hasMoreToRead) {
      this.#unread = { at, seq };
      this.asideRev++;
      return;
    }
    const turn = this.#between(seq);
    this.#markBegun(turn);
    turn.state = "running";
    turn.workingSince = at;
    this.#worked = turn;
    this.#resume(at);
    this.#touch(turn);
  }

  #finish(event: Extract<Event, { kind: "turn_finished" }>, at: number) {
    const { outcome } = event;
    if (outcome !== "finished") this.#dropQuestions();
    let turn = this.last;
    if (!turn || turn.state === "done") {
      if (outcome === "finished" || event.goes_on) return;
      turn = this.#open(String(event.seq));
    }
    if (turn.state === "paused" && outcome === "interrupted") return this.#touch(turn);
    if (event.goes_on) return this.#cutShort(turn);
    this.#stopClock(turn, at);
    const key = String(event.seq);
    if (outcome === "failed") turn.end = this.#push(turn, { key, is: "failed", error: event.error }, at).item;
    if (outcome === "interrupted") {
      this.#stopped = this.#push(turn, { key, is: "stopped", canResume: true }, at);
      turn.end = this.#stopped.item;
    }
    this.#close(turn, event.nothing_for_you);
  }

  #cutShort(turn: Turn) {
    this.#cutOffSteps(turn);
    for (const item of turn.items.filter((item) => item.is === "said" && item.live)) {
      this.#leaveOut({ turn, item });
      if (turn.answer === item) turn.answer = turn.items.findLast((item) => item.is === "said" || item.is === "reply") ?? null;
    }
    this.#touch(turn);
  }

  #close(turn: Turn, nothingForYou = false) {
    this.#cutShort(turn);
    turn.state = "done";
    if (hasRepoChanges(turn) && this.#pr && !turn.pr) this.#givePr(turn, this.#pr);
    turn.quiet = nothingForYou;
    if (turn.quiet && turn.pr && !hasRepoChanges(turn)) {
      const pr = turn.pr;
      turn.pr = null;
      const prior = this.#thatHas(pr);
      if (prior) this.#givePr(prior, pr);
      else this.#placeMade();
    }
    if (turn.answer?.is === "said" && turn.answer === lastWords(turn.items) && !turn.quiet) {
      this.news++;
      this.#touch(turn, turn.answer);
    }
    this.#touch(turn);
  }

  #cutOffSteps(turn: Turn) {
    this.#endStepGroups(turn);
    for (const begun of this.#steps.values()) if (begun.turn === turn) this.#settle(begun, true);
  }

  #settle({ turn, group, step }: Begun, isOver = turn.state === "paused" || turn.state === "done") {
    if (step.status !== "running") return;
    const isBehind = step.helper !== undefined && this.#behind.has(step.helper);
    const isCutOff = !isBehind && (isOver || step.cutOff === true);
    if (isRunning(step) !== isCutOff) return;
    if (isCutOff) step.cutOff = true;
    else delete step.cutOff;
    this.#touch(turn, group);
  }

  #handToYou(line: Extract<Fresh, { is: "yourTurn" }>, at: number, seq: number) {
    this.#takeBack();
    this.#yourTurn = this.#say(line, at, this.#between(seq));
  }

  #takeBack() {
    if (this.#yourTurn) this.#leaveOut(this.#yourTurn);
    this.#yourTurn = null;
  }

  #leaveOutWhatResultsSay() {
    const awaited = this.#awaited;
    if (!awaited || awaited.line.turn !== this.last || !this.#hasResultsOf(awaited.wait)) return;
    this.#leaveOut(awaited.line);
    this.#awaited = null;
  }

  #leaveOut({ turn, item }: { turn: Turn; item: Item }) {
    const at = turn.items.indexOf(item);
    if (at < 0) return;
    turn.items.splice(at, 1);
    if (at < turn.leadCount) turn.leadCount--;
    this.#touch(turn);
  }

  #hold(pause: Extract<Fresh, { is: "pause" }>, at: number, seq: number) {
    const turn = this.#between(seq);
    this.#pause = this.#say(pause, at, turn);
    this.#rest(turn, at);
  }

  #triedInVain(): boolean {
    if (!this.#pause) return false;
    const { turn, item } = this.#pause;
    return Boolean(item.over && item.tries) && turn === this.last && turn.state === "running" && turn.items.at(-1) === item;
  }

  #rest(turn: Turn, at: number) {
    this.#stopClock(turn, at);
    if (turn.state === "running") turn.state = "paused";
    this.#cutOffSteps(turn);
  }

  #endPause() {
    if (!this.#pause || this.#pause.item.over) return;
    const { turn, item } = this.#pause;
    item.over = true;
    this.#touch(turn, item);
    if (turn.state === "paused") this.#close(turn);
  }

  #resume(at: number) {
    if (!this.#pause || this.#pause.item.over) return;
    const { turn, item } = this.#pause;
    Object.assign(item, { over: true, resumed: at });
    this.#touch(turn, item);
  }

  #step(event: Extract<Event, { kind: "step" }>, at: number, seq: number) {
    const now = this.#workTurn();
    const { seq: _seq, at_ms: _at, kind: _kind, ...what } = event;
    const known = this.#begun(event, now);
    const began = known ? known.step.began : event.status === "running" ? at : null;
    const took = event.status === "running" || began === null ? null : at - began;
    const lifted = place(event.result ?? [], seq).filter(({ block }) => standsAlone(block));
    const pictures = lifted.filter(({ block }) => isPicture(block)).map((placed) => ({ ...placed, key: `${event.id}/${placed.ref.index}`, by: what }));
    const step: PlacedStep = { ...what, seq, began, took, pictures, its: known?.step.its ?? [] };
    const begun = known ?? this.#begin(step, now, at);
    const { turn, group } = begun;
    if (known) {
      count(turn, known.step, -1);
      known.among[known.among.lastIndexOf(known.step)] = step;
      known.step = step;
    }
    count(turn, step, 1);
    this.#startClock(turn, at);
    this.#settle(begun);
    this.#touch(turn, group);
    const cards = lifted.filter(({ block }) => !isPicture(block));
    if (cards.length) this.#standAlone(now, cards, event.id, what, at);
    if (event.status !== "running") {
      this.#widgetSpots.set(seq, { turn, after: this.#latest(turn) ?? null, at });
      const widget = this.#widgets.get(seq);
      if (widget) this.#putWidget(turn, seq, widget, at);
    }
  }

  #putWidget(turn: Turn, seq: number, widget: Widget, at: number) {
    const key = `widget ${seq}`;
    const existing = turn.items.find((item) => item.is === "widgets" && item.key === key);
    if (existing?.is === "widgets") {
      existing.entries = [{ seq, widget }];
      this.#touch(turn, existing);
      return;
    }
    this.#push(turn, { key, is: "widgets", entries: [{ seq, widget }] }, at);
  }

  #begun({ id, status, helper }: Step, now: Turn): Begun | undefined {
    const known = this.#steps.get(id);
    const isAnother = known && known.turn !== now && (known.step.helper !== helper || (known.step.cutOff && status === "running"));
    return isAnother ? undefined : known;
  }

  #begin(step: PlacedStep, turn: Turn, at: number): Begun {
    const helper = step.helper ?? null;
    const { group, among } = this.#placeFor(helper, turn, String(step.seq), at);
    among.push(step);
    const begun = { turn, group, among, step };
    this.#steps.set(step.id, begun);
    this.#subjects.set(step.id, step.subject);
    if (helper !== null) this.#lastOf.set(helper, [...(this.#lastOf.get(helper) ?? []), begun].slice(-LATEST_STEPS));
    return begun;
  }

  #placeFor(helper: string | null, turn: Turn, key: string, at: number): { group: ItemOf<"steps">; among: PlacedStep[] } {
    const starter = helper === null ? undefined : this.#steps.get(helper);
    if (starter?.turn === turn) return { group: starter.group, among: starter.step.its };
    let group = turn.stepGroups.get(helper);
    if (!group) {
      const name = (helper !== null && this.#subjects.get(helper)) || "";
      group = this.#push(turn, { key, is: "steps", helper, name, steps: [] }, at).item;
      turn.stepGroups.set(helper, group);
    }
    return { group, among: group.steps };
  }

  #standAlone(turn: Turn, content: Placed[], from: string, by: Step | string, at: number) {
    const beside: BesideBlock[] = [];
    for (const placed of content) {
      const path = shownPathOf(placed.block);
      if (path) beside.push({ path, at: placed.ref });
    }
    for (const placed of content) {
      if (isArtifactOpenBlock(placed.block, by)) continue;
      if (isArtifactCardBlock(placed.block, by)) {
        const boundary = turn.items.findLast((item, i) => i >= turn.leadCount && (isAsk(item) || (item.is === "message" && item.from === "you")));
        const id = artifactIdOf(placed.block);
        const key = boundary ? `artifact ${turn.key} ${boundary.key} ${id}` : `artifact ${turn.key} ${id}`;
        const known = turn.items.find((item) => item.key === key);
        if (!known) {
          this.#push(turn, { key, is: "card", placed, by }, at);
        } else if (known.is === "card" && isArtifactCardBlock(known.placed.block, known.by)) {
          known.placed = {
            block: mergeArtifactBlock(known.placed.block, placed.block),
            ref: placed.ref,
          };
          known.at = at;
          known.workedMs = workedAt(turn, at);
          const idx = turn.items.indexOf(known);
          if (idx >= turn.leadCount) {
            turn.items.splice(idx, 1);
            turn.items.splice(turn.items.length - (this.#isYourTurn(turn) ? 1 : 0), 0, known);
          }
          this.#touch(turn, known);
        }
        continue;
      }
      const key = `${from}/${placed.ref.index}`;
      if (!isPicture(placed.block)) {
        const known = turn.items.find((item) => item.key === key);
        if (!known) this.#push(turn, { key, is: "card", placed, by, ...(beside.length && { beside }) }, at);
        else if (known.is === "card") {
          known.placed.ref = placed.ref;
          if (beside.length) known.beside = beside;
          this.#touch(turn, known);
        }
        continue;
      }
      turn.gallery ??= this.#push(turn, { key: `${key} gallery`, is: "gallery", pictures: [] }, at).item;
      turn.gallery.pictures.push({ ...placed, key, by });
      this.#touch(turn, turn.gallery);
    }
  }

  #say<F extends Fresh>(fresh: F, at: number, turn = this.#working()) {
    if (fresh.is === "message") this.news++;
    this.#endStepGroups(turn);
    const said = this.#push(turn, fresh, at);
    if (fresh.is === "said") {
      this.#startClock(turn, at);
      turn.answer = said.item as unknown as ItemOf<"said">;
    }
    return said;
  }

  #push<F extends Fresh>(turn: Turn, fresh: F, at: number): Of<F["is"]> {
    const item = { ...fresh, at, rev: 0, workedMs: workedAt(turn, at) } as unknown as ItemOf<F["is"]>;
    turn.items.splice(turn.items.length - (this.#isYourTurn(turn) ? 1 : 0), 0, item);
    this.#touch(turn);
    return { turn, item };
  }

  #isYourTurn(turn: Turn): boolean {
    return this.#yourTurn?.turn === turn;
  }

  #latest(turn: Turn): Item | undefined {
    return turn.items.at(this.#isYourTurn(turn) ? -2 : -1);
  }

  #endStepGroups(turn: Turn) {
    turn.stepGroups.clear();
  }

  #said(id: Id): Of<"said"> | null {
    for (const turn of [this.last, this.all.at(-2)]) {
      const item = turn?.items.findLast((one) => one.key === id);
      if (turn && item?.is === "said") return { turn, item };
    }
    return null;
  }

  #stopClock(turn: Turn, at: number) {
    if (turn.workingSince === null) return;
    turn.workedMs = workedAt(turn, at);
    turn.workingSince = null;
  }

  #startClock(turn: Turn, at: number) {
    if (turn.state === "running") turn.workingSince ??= at;
  }

  #touch(turn: Turn, item?: Item) {
    if (item) item.rev++;
    turn.rev++;
    this.#changed.add(turn);
  }

  showMade(made: Made[]) {
    this.#made = made;
    this.#placeMade();
  }

  showScreens(open: ScreenRef[] | null) {
    this.#openNow = new Set(open?.map(({ by, id }) => `${by}/${id}`));
    for (const [screen, one] of this.#screens) this.#opens(one, this.#openNow.has(screen));
  }

  #opens({ turn, item }: Of<"screen">, isOpen: boolean) {
    if (item.isOpen === isOpen) return;
    item.isOpen = isOpen;
    this.#touch(turn, item);
  }

  showPermissions(rows: readonly PermissionRow[]) {
    this.#permissions = new Map(rows.map((row) => [row.id, row]));
    for (const [id, { turn, item }] of this.#permissionItems) {
      const [row, isOver] = [this.#permissions.get(id) ?? null, this.#permissionsOver.has(id)];
      if (item.isOver === isOver && JSON.stringify(item.row) === JSON.stringify(row)) continue;
      Object.assign(item, { row, isOver });
      this.#touch(turn, item);
    }
  }

  isPermissionOver = (id: Id) => this.#permissionsOver.has(id);

  get permissionsWithoutNote(): PermissionRow[] {
    return [...this.#permissions.values()].filter(({ id }) => !this.#permissionItems.has(id) && !this.#permissionsOver.has(id));
  }

  #asksPermission(id: Id, note: { key: string; text: string }, at: number, seq: number) {
    if (this.#permissionItems.has(id)) return;
    this.news++;
    const [row, isOver] = [this.#permissions.get(id) ?? null, this.#permissionsOver.has(id)];
    this.#permissionItems.set(id, this.#say({ ...note, is: "permission", id, row, isOver }, at, this.#between(seq)));
  }

  #permissionIsOver(id: Id, line: Extract<Fresh, { is: "note" }>, at: number, seq: number) {
    this.#permissionsOver.add(id);
    this.showPermissions([...this.#permissions.values()]);
    this.#say(line, at, this.#between(seq));
  }

  showSubthreads(now: Record<Id, SubthreadNow>) {
    this.#now = now;
    const going = Object.entries(now).filter(([, one]) => isGoing(one)).map(([thread, one]) => ({ ...one, thread }));
    const needsYou = ({ state }: Going) => Number(state === "needs_you");
    this.going = going.sort((a, b) => needsYou(b) - needsYou(a) || a.began_ms - b.began_ms);
    this.asideRev++;
    for (const [thread, shown] of this.#results) {
      const next = now[thread] ?? null;
      for (const { turn, item, result } of shown) {
        if (JSON.stringify(result.now) === JSON.stringify(next)) continue;
        result.now = next;
        this.#touch(turn, item);
      }
    }
  }

  #thatHas(its: PullRequest): Turn | undefined {
    return this.all.findLast((turn) => turn.pr && (!turn.quiet || hasRepoChanges(turn)) && isSamePr(turn.pr, its));
  }

  #givePr(turn: Turn, pr: PullRequest) {
    turn.pr = pr;
    this.#touch(turn);
    this.#placeMade();
  }

  #placeMade() {
    const later: PullRequest[] = [];
    for (const turn of this.all.toReversed()) {
      const { pr } = turn;
      if (!pr || (turn.quiet && !hasRepoChanges(turn))) continue;
      const passedPrOn = later.some((other) => isSamePr(other, pr));
      const card = (!passedPrOn && this.#made.find(({ names }) => names.includes(pr.url) || names.includes(lastingName(pr)))) || null;
      later.push(pr);
      if (turn.card === card && turn.passedPrOn === passedPrOn) continue;
      Object.assign(turn, { card, passedPrOn });
      this.#touch(turn);
    }
  }

  #newsIsSeen(pr: PullRequest) {
    for (const news of this.#news) if (isSamePr(news.item.pr, pr)) this.#isSeen(news);
  }

  #isSeen(news: Of<"pr">) {
    this.#news.delete(news);
    news.item.canAct = false;
    this.#touch(news.turn, news.item);
  }

  #goesOn() {
    this.#takeBack();
    if (!this.#stopped?.item.canResume) return;
    this.#stopped.item.canResume = false;
    this.#touch(this.#stopped.turn, this.#stopped.item);
  }

  #toldOf({ id, device }: { id: Id; device: Id }, at: number, state: "given" | "declined"): Of<"secret"> | null {
    const asked = this.#secrets.get(id);
    if (!asked) return null;
    this.#secrets.delete(id);
    Object.assign(asked.item, { state, device, toldAt: at });
    this.#touch(asked.turn, asked.item);
    this.#startClock(asked.turn, at);
    return asked;
  }

  keepsSecrets(now: number): boolean {
    return this.#given.some(({ item }) => item.until! > now);
  }

  #forgetSecrets(at: number, gone: "archived" | "replaced", name?: string) {
    const isIt = ({ item }: Of<"secret">) => name === undefined || item.name === name;
    for (const { turn, item } of this.#given.filter(isIt)) {
      if (item.until! <= at) continue;
      item.gone = gone;
      this.#touch(turn, item);
    }
    this.#given = this.#given.filter((given) => !isIt(given));
  }

  showDismissed(isDismissed: boolean) {
    const state = isDismissed ? "dismissed" : "open";
    for (const { turn, item } of this.#questions.values()) {
      if (item.state === state) continue;
      item.state = state;
      this.#touch(turn, item);
    }
  }

  #dropQuestions() {
    for (const { turn, item } of [...this.#questions.values(), ...this.#secrets.values()]) {
      if (item.state === "dismissed") continue;
      item.state = "dropped";
      this.#touch(turn, item);
    }
    this.#questions.clear();
    this.#secrets.clear();
  }
}

export function withoutIntroduction(content: Block[], sender: Sender | undefined): Block[] {
  if (!sender) return content;
  const first = content.findIndex(({ type }) => type === "text");
  return content.map((block, i) => (i === first && block.type === "text" ? { ...block, text: block.text.slice(introduction(sender, block.text).length) } : block));
}

function lastPage({ items }: Turn): Placed | null {
  const pages = items.flatMap((item) => (item.is === "card" && isPage(item.placed.block) ? [item.placed] : []));
  return pages.at(-1) ?? null;
}

const place = (content: Block[], seq: number): Placed[] => content.map((block, index) => ({ block, ref: { seq, index } }));

function count(turn: Turn, step: Step, sign: 1 | -1) {
  for (const file of step.files ?? []) change(turn, file, sign);
}

const hasRepoChanges = (turn: Turn) => [...turn.files.keys()].some((path) => !isOutsidePath(path));

function change(turn: Turn, { path, added, removed }: FileChange, sign: 1 | -1) {
  const file = turn.files.get(path) ?? { added: 0, removed: 0 };
  turn.files.set(path, { added: file.added + sign * added, removed: file.removed + sign * removed });
}
