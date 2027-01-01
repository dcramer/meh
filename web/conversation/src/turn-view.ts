import { el, icon, inUse, isNewTab, patch, setIcon } from "./dom.ts";
import { AwayView } from "./lazy-turn-view.ts";
import { clock } from "./clock.ts";
import { GalleryView } from "./gallery.ts";
import { Glimpses } from "./thumbnail-strip.ts";
import { CardView, type ItemView, LineView, PlanView, type ViewContext, drawMark, drawParts } from "./item-view.ts";
import { PermissionView } from "./permission-view.ts";
import { type Ask, type Item, type ItemOf, type Stretch, type Turn, answersOf, hasNotes, isAsk, isDoingSomething, isMade, isPending, latestNote, picturesIn, runningNow, textsOf } from "./items.ts";
import type { ConversationView } from "./proto.ts";
import { presentation } from "./summary.ts";
import { linked } from "./links.ts";
import { drawSaid } from "./markdown-view.ts";
import { MessageView, messageReplyTo, replyOpening } from "./message-view.ts";
import { arrive } from "./motion.ts";
import { drawMade } from "./artifact-chip.ts";
import { prIcon } from "./pr-view.ts";
import { StepsView, close, isOpened, openTo } from "./step-view.ts";
import { ResultsView } from "./results-view.ts";
import { ScreenView } from "./screen-view.ts";
import { DismissedView } from "./dismissed-view.ts";
import { SecretView } from "./secret-view.ts";
import { SuggestionsView } from "./suggestions-view.ts";
import { Stamp } from "./message-meta.ts";
import type { Spot } from "./turns.ts";
import { WidgetShelfView } from "./widget.ts";
import * as words from "./formatters.ts";

const isFoldHidden = (turn: Turn, settled: boolean, view: ConversationView) => view === "summary" && settled && turn.inSpace && (turn.quiet || !turn.begun);

const saysItWorked = (turn: Turn, { work, settled }: Stretch, view: ConversationView, open = false) => {
  if (isFoldHidden(turn, settled, view) && !open) return false;
  return work.size > 0 || (!settled && turn.state === "running");
};

function wakes(turn: Turn, leadItems: Item[], [first]: Stretch[], view: ConversationView, opened: Set<string>): ItemOf<"waited"> | null {
  const last = leadItems.at(-1);
  return first && last?.is === "waited" && saysItWorked(turn, first, view, opened.has(`work ${first.key}`)) ? last : null;
}

type Drawn = { view: ItemView; rev: number };

export class TurnView {
  readonly el: HTMLElement;
  turn: Turn;
  nodes: HTMLElement[] = [];
  steady: HTMLElement[] = [];
  #context: ViewContext;
  #items = new Map<string, Drawn>();
  #folds = new Map<string, Fold>();
  #stamps = new Map<string, AnswerStamp>();
  #now: NowLine;
  #note: NoteLine;
  #made: HTMLElement | null = null;
  #rev = -1;
  #knowsIsCalm = true;
  #knowsHasThought = false;
  #fresh: ItemView[] = [];

  constructor(turn: Turn, context: ViewContext) {
    this.turn = turn;
    this.#context = context;
    this.#now = new NowLine(context);
    this.#note = new NoteLine(context);
    this.el = el("section", { class: "turn", key: turn.key });
  }

  foldOver(seq: number): HTMLElement | null {
    const away = this.turn.items.find((item) => item.is === "away" && item.seq === seq);
    const over = away && presentation(this.turn, this.#context.view).stretches.find((stretch) => stretch.work.has(away));
    return (over && this.#folds.get(`work ${over.key}`)?.el) ?? null;
  }

  view(key: string): HTMLElement | undefined {
    return this.#items.get(key)?.view.el;
  }

  reveal({ item, step }: Spot): HTMLElement {
    if (!item) return this.el;
    const { opened } = this.#context;
    const work = presentation(this.turn, this.#context.view).stretches.find((stretch) => stretch.work.has(item));
    if (work) opened.add(`work ${work.key}`);
    if (step && item.is === "steps") openTo(step, item, opened);
    this.#draw(false);
    const view = this.#items.get(item.key)?.view;
    if (step) view?.update(item);
    view?.showWhole?.();
    return view?.el ?? this.el;
  }

  take(turn: Turn) {
    this.turn = turn;
    this.#rev = -1;
    for (const drawn of this.#items.values()) drawn.rev = -1;
    this.sync();
  }

  sync(news = false) {
    if (this.#rev === this.turn.rev) return;
    this.#rev = this.turn.rev;
    this.#draw(news);
  }

  tick(now: number) {
    if (this.#isCalm !== this.#knowsIsCalm || this.#hasThought !== this.#knowsHasThought) this.#draw(false);
    this.#now.tick();
    for (const fold of this.#folds.values()) fold.tick(now);
    for (const { view } of this.#items.values()) view.tick?.(now);
  }

  rename() {
    for (const { view } of this.#items.values()) {
      if (view instanceof LineView) {
        for (const item of this.turn.items) if (item.key === view.el.dataset.key) view.update(item);
      } else if (view instanceof CardView) {
        view.rename();
      }
    }
  }

  measure() {
    for (const view of this.#fresh) view.placed!();
    this.#fresh = [];
  }

  fit() {
    for (const { view } of this.#items.values()) view.fit?.();
  }

  get #isCalm(): boolean {
    const { trouble, isAway, cutOff } = this.#context.mood;
    return !trouble && !isAway && !cutOff;
  }

  get #hasThought(): boolean {
    return !!words.liveThought(this.turn, this.#context.mood);
  }

  #toggle(fold: Fold, key: string) {
    const { opened, keep, view } = this.#context;
    const willDetach = opened.has(key) && isFoldHidden(this.turn, !!fold.settled, view);
    const anchor = willDetach ? this.#stableAnchor(fold) : fold.el;
    keep(anchor, () => {
      if (!opened.delete(key)) opened.add(key);
      else for (const item of fold.work) if (item.is === "steps") close(item, opened);
      this.#draw(false);
    });
  }

  #stableAnchor(fold: Fold): Element {
    const detaching = new Set<Element>([fold.el]);
    for (const item of fold.work) {
      const node = this.#items.get(item.key)?.view.el;
      if (node) detaching.add(node);
    }
    for (let prev = fold.el.previousElementSibling; prev; prev = prev.previousElementSibling) {
      if (!detaching.has(prev)) return prev;
    }
    return this.el;
  }

  #stays(item: Item): boolean {
    const { opened, reading } = this.#context;
    if (item.is === "steps" && isOpened(item, opened)) return true;
    const node = this.#items.get(item.key)?.view.el;
    return !!node?.isConnected && !node.classList.contains("past") && (reading(node) || inUse(node));
  }

  #draw(news: boolean) {
    const { turn } = this;
    const { opened } = this.#context;
    const { lead: leadItems, stretches: all } = presentation(turn, this.#context.view);
    const woken = wakes(turn, leadItems, all, this.#context.view, opened);
    const nodes = leadItems.flatMap((item) => (item === woken ? [] : [this.#item(item, false)]));
    const isOver = !!all.length && all.every((stretch) => stretch.settled);
    const folds = new Set<string>();
    const isLine = (node?: HTMLElement) => !!node?.classList.contains("line");
    const isMessage = (node?: HTMLElement) => !!node?.matches(".you, .theirs");
    const begins = new Set(nodes.filter((node, i) => !isLine(node) || isMessage(nodes[i - 1])));
    const hasHiddenMessageLead = this.#context.view === "summary" && turn.begun && all.some(({ work }) => [...work].some((item) => item.is === "message"));
    const trail = (node: HTMLElement) => {
      if (isMessage(nodes.at(-1)) || (!nodes.length && hasHiddenMessageLead)) begins.add(node);
      nodes.push(node);
    };
    let isAway = false;
    let asks: HTMLElement | null = null;
    const last = all.at(-1);
    const plan = last?.plan;
    const planNode = plan && this.#item(plan, news);
    let hasLastFold = false;
    const note = last && !opened.has(`work ${last.key}`) ? latestNote(last) : null;
    const latestSteps = last?.settled === false ? last.items.findLast((item) => item.is === "steps") : undefined;
    const hasMessageBelow = !!last && this.#context.view === "summary" && last.items.some((item) => (item.is === "said" || item.is === "reply" || item.is === "message") && !last.work.has(item) && !isPending(item));
    for (const [i, stretch] of all.entries()) {
      const key = `work ${stretch.key}`;
      const open = opened.has(key);
      const isAmongNotes = open && hasNotes(stretch);
      let begun = false;
      let isAnswerGiven = false;
      const add = (node: HTMLElement) => {
        if (!begun) begins.add(node);
        begun = true;
        nodes.push(node);
      };
      if (stretch === last && planNode) {
        planNode.classList.remove("past", "inside");
        trail(planNode);
      }
      if (saysItWorked(turn, stretch, this.#context.view, open)) {
        const fold = this.#fold(key, stretch, open, i === 0 ? woken : null, !(stretch === last && hasMessageBelow), stretch === last && !!note);
        trail(fold);
        folds.add(key);
        if (stretch === last) hasLastFold = true;
        if (stretch === last && note && !note.isBelowTheRest) trail(this.#note.show(note.text));
      }
      for (const item of stretch.items) {
        if (isAnswered(item)) continue;
        if (isAsk(item) && (item.state === "open" || (isOver && item.is === "secret" && item === turn.items.at(-1)))) {
          asks = this.#item(item, news);
          continue;
        }
        const isWork = stretch.work.has(item);
        const stays = isWork && !isFoldHidden(turn, stretch.settled, this.#context.view) && this.#stays(item);
        if (isWork && !open && !stays) continue;
        if (item.is === "away" && isAway) continue;
        isAway ||= item.is === "away";
        if (isOver && item === lastWord(turn, all)) for (const made of this.#drawMade(news)) trail(made);
        const node = this.#item(item, news, isAmongNotes && item !== latestSteps);
        node.classList.toggle("past", isWork && open && !stays);
        node.classList.toggle("inside", isWork && (this.#context.view === "summary" || !isAnswerGiven));
        isAnswerGiven ||= item === stretch.answer;
        if (!isWork && node.matches(".agent")) begun = false;
        if (item === stretch.answer) add(this.#stamp(stretch.answer));
        if (isWork || isLine(node) || item.is === "widgets") trail(node);
        else add(node);
      }
    }
    if (isOver && !lastWord(turn, all)) for (const made of this.#drawMade(news)) trail(made);
    const isHeld = turn.state === "paused" && turn.items.some((item) => item.is === "pause" && !item.over);
    const isOpen = !!last && opened.has(`work ${last.key}`);
    this.#knowsIsCalm = this.#isCalm;
    this.#knowsHasThought = this.#hasThought;
    const isInTheList = isOpen && this.#isCalm && isDoingSomething(last!);
    const isInlineStatus = hasLastFold && !hasMessageBelow && !isOpen && this.#isCalm && turn.state === "running" && turn.workingSince !== null;
    const now = turn.begun && (turn.state === "running" || turn.state === "paused") && !isOver && !isHeld && !isInTheList && (!isInlineStatus || (this.#knowsHasThought && !note)) ? this.#now.el : null;
    if (now) {
      this.#now.show(turn, isOpen || !!note, isOpen, isInlineStatus);
      nodes.push(now);
    } else this.#now.el.remove();
    if (note?.isBelowTheRest) nodes.push(this.#note.show(note.text));
    else if (!note) this.#note.el.remove();
    if (asks) {
      begins.add(asks);
      nodes.push(asks);
    }
    for (const node of nodes) node.classList.toggle("begins", begins.has(node));
    this.el.toggleAttribute("data-empty", !nodes.some((node) => !node.hidden));
    this.nodes = nodes.filter((node) => !node.hidden && node !== now && node !== this.#note.el && node !== planNode);
    const made = new Set(turn.items.filter(isMade).map(({ key }) => this.#items.get(key)?.view.el));
    this.steady = this.nodes.filter((node) => node !== this.#made && !made.has(node));

    const keep = new Set(nodes);
    for (const [key, { view }] of this.#items) {
      if (keep.has(view.el)) continue;
      this.#context.frames.release(view.el);
      this.#context.mermaid?.renderer.release(view.el);
      view.el.remove();
      this.#items.delete(key);
    }
    for (const [key, fold] of this.#folds) {
      if (folds.has(key)) continue;
      fold.el.remove();
      this.#folds.delete(key);
    }
    for (const [key, { el }] of this.#stamps) {
      if (keep.has(el)) continue;
      el.remove();
      this.#stamps.delete(key);
    }
    if (this.#made && !keep.has(this.#made)) this.#made.remove();
    let at = this.el.firstElementChild;
    for (const node of nodes) {
      if (node === at) at = at.nextElementSibling;
      else this.el.insertBefore(node, at);
    }
  }

  #fold(key: string, stretch: Stretch, open: boolean, woken: ItemOf<"waited"> | null, hasStatus: boolean, hasNote: boolean): HTMLElement {
    let fold = this.#folds.get(key);
    if (!fold) {
      const made: Fold = new Fold(this.#context, () => this.#toggle(made, key), () => this.#fetch(made));
      this.#folds.set(key, (fold = made));
    }
    fold.show(this.turn, stretch, open, woken, hasStatus, hasNote);
    return fold.el;
  }

  #stamp(answer: NonNullable<Stretch["answer"]>): HTMLElement {
    let stamp = this.#stamps.get(answer.key);
    if (!stamp) this.#stamps.set(answer.key, (stamp = new AnswerStamp(this.#context.send)));
    stamp.show(answer);
    return stamp.el;
  }

  #fetch(fold: Fold) {
    const away = [...fold.work].find((item) => item.is === "away");
    if (away?.is === "away") this.#context.wholeTurns.bring(away.seq, () => {});
  }

  #drawMade(news: boolean): HTMLElement[] {
    const { turn } = this;
    const { send, view } = this.#context;
    const all = words.made(turn, view);
    const card = turn.card;
    if (!all.length && !card) return [];
    if (!this.#made?.isConnected) this.#made = el("div", { class: `entry made${news ? " arrives" : ""}` });
    const buttons = all.map((one) => {
      const button = el("button", { title: one.about }, el("span", {}, one.opens === "pr" && prIcon(turn.pr!), ...drawParts(one.said, send)), one.verb && el("span", { class: "verb" }, one.verb));
      if (one.opens === "pr") return linked(button, turn.pr!.url, send);
      button.addEventListener("click", (event) => {
        const inTab = this.#context.hasPanel && isNewTab(event);
        if (one.opens === "file") send({ call: "openPanel", name: "file", detail: one.path, ...(inTab && { inTab: true }) });
        else send({ call: "openPanel", name: "changes", detail: "", ...(inTab && { inTab: true }) });
      });
      return button;
    });
    this.#made!.replaceChildren(...buttons, ...(card ? [drawMade(card, send)] : []));
    return [this.#made!];
  }

  #item(item: Item, news: boolean, isAmongNotes = false): HTMLElement {
    const drawn = this.#items.get(item.key);
    if (drawn && (!isAsk(item) || drawn.view instanceof AskView === (item.state === "open"))) {
      if (drawn.rev !== item.rev) drawn.view.update(item);
      drawn.rev = item.rev;
      return drawn.view.el;
    }
    drawn?.view.el.remove();
    const view = this.#create(item, isAmongNotes);
    if (isBoxed(item)) view.el.classList.add("boxed");
    this.#items.set(item.key, { view, rev: item.rev });
    if (view.placed) this.#fresh.push(view);
    if (news && (isAsk(item) || item.is === "reply" || item.is === "permission" || answersOf(item) || (item.is === "widgets" && this.turn.state === "running"))) arrive(view.el);
    return view.el;
  }

  #create(item: Item, isAmongNotes: boolean): ItemView {
    const context = this.#context;
    switch (item.is) {
      case "message":
      case "said":
      case "reply":
        return new MessageView(item, context);
      case "away":
        return new AwayView(item, context);
      case "steps":
        return new StepsView(item, context, isAmongNotes);
      case "widgets":
        return new WidgetShelfView(item, context);
      case "gallery":
        return new GalleryView(item, context);
      case "card":
        return new CardView(item, context);
      case "screen":
        return new ScreenView(item, context);
      case "plan":
        return new PlanView(item, context);
      case "subthreads":
        return new ResultsView(item, context);
      case "suggestions":
        return new SuggestionsView(item, context);
      case "question":
        if (item.state === "dismissed") return new DismissedView(item, context);
        return item.state === "open" ? new AskView(item, context) : new LineView(item, context);
      case "permission":
        return new PermissionView(item, context);
      case "secret":
        return item.state === "open" ? new AskView(item, context) : new SecretView(item, context);
      default:
        return new LineView(item, context);
    }
  }
}

class AskView implements ItemView {
  readonly el: HTMLElement;

  constructor(item: Ask, { asking, agent }: ViewContext) {
    this.el = el("div", { class: "entry", key: item.key }, asking.cardOf(item, agent).el);
  }

  update() {}
}

function lastWord(turn: Turn, all: Stretch[]): Item | null {
  const last = all.at(-1)?.items.at(-1);
  return last && last === turn.end ? last : null;
}

const isBoxed = (item: Item) => ["plan", "gallery", "card", "screen", "subthreads", "suggestions", "question", "widgets"].includes(item.is) || (item.is === "secret" && item.state === "open");
const isAnswered = (item: Item) => item.is === "question" && item.state === "answered";

class AnswerStamp {
  readonly el: HTMLElement;
  #send: ViewContext["send"];
  #stamp: Stamp;

  constructor(send: ViewContext["send"]) {
    this.#send = send;
    this.#stamp = new Stamp(send);
    this.el = el("div", { class: "entry stamped" }, this.#stamp.el);
  }

  show({ at, content, messageId, seq }: NonNullable<Stretch["answer"]>) {
    const said = textsOf(content).join("\n\n");
    const onReply = messageId && seq > 0 && said
      ? () => this.#send({ call: "replyTo", replyTo: messageReplyTo(messageId, seq, replyOpening(said), false) })
      : undefined;
    this.#stamp.show(at, said, onReply);
  }
}

class Fold {
  readonly el: HTMLElement;
  #context: ViewContext;
  #mark = el("span", { class: "mark" });
  #said = el("span");
  #glimpses: Glimpses;
  #status = el("span", { class: "fold-status", hidden: true });
  #shown = "";
  #shownStatus = "";
  #of: { turn: Turn; stretch: Stretch; open: boolean; woken: ItemOf<"waited"> | null; hasStatus: boolean; hasNote: boolean } | null = null;
  #button: HTMLButtonElement;

  constructor(context: ViewContext, toggle: () => void, near: () => void) {
    this.#context = context;
    this.#button = el("button", { class: "act", onclick: toggle }, this.#said, icon("opens"));
    this.#button.addEventListener("pointerenter", near);
    this.#glimpses = new Glimpses(context);
    this.el = el("div", { class: "entry fold" }, this.#button, this.#glimpses.el, this.#status);
  }

  show(turn: Turn, stretch: Stretch, open: boolean, woken: ItemOf<"waited"> | null, hasStatus: boolean, hasNote: boolean) {
    this.#of = { turn, stretch, open, woken, hasStatus, hasNote };
    const canOpen = stretch.work.size > 0;
    this.#button.disabled = !canOpen;
    if (canOpen) this.#button.setAttribute("aria-expanded", String(open));
    else this.#button.removeAttribute("aria-expanded");
    this.el.classList.toggle("open", open);
    this.#glimpses.show(open ? [] : picturesIn(stretch));
    if (woken) {
      this.#mark.replaceChildren(drawMark(woken));
      this.el.prepend(this.#mark);
    } else this.#mark.remove();
    this.tick(clock());
  }

  get work() {
    return this.#of?.stretch.work ?? [];
  }

  get settled(): boolean {
    return this.#of?.stretch.settled ?? false;
  }

  tick(now: number) {
    if (!this.#of) return;
    const { turn, stretch, open, woken, hasStatus, hasNote } = this.#of;
    const said = [woken?.text, words.worked(stretch, turn, now)].filter(Boolean).join(" ");
    if (this.#shown !== said) {
      this.#shown = said;
      patch(this.#said, drawSaid(said, this.#context.send));
    }
    const { trouble, isAway, cutOff } = this.#context.mood;
    const showStatus = hasStatus && !stretch.settled && !open && !trouble && !isAway && !cutOff && turn.state === "running" && turn.workingSince !== null;
    const running = showStatus ? runningNow(turn) : null;
    const parts = showStatus ? words.inlineStatusParts(turn, hasNote ? { ...this.#context.mood, thought: "" } : this.#context.mood, running?.steps[0], running?.isHelper, running?.steps.length ?? 0) : [];
    const key = JSON.stringify(parts);
    if (this.#shownStatus !== key) {
      this.#shownStatus = key;
      this.#status.hidden = !parts.length;
      if (parts.length) this.#status.replaceChildren(...drawParts(parts, this.#context.send));
      else this.#status.replaceChildren();
    }
  }
}

class NoteLine {
  readonly el: HTMLElement;
  #context: ViewContext;
  #text = el("div", { class: "latest-note-text" });
  #shown = "";

  constructor(context: ViewContext) {
    this.#context = context;
    this.el = el("div", { class: "entry line latest-note" }, this.#text);
  }

  show(text: string): HTMLElement {
    if (this.#shown !== text) {
      this.#shown = text;
      this.#text.replaceChildren(...drawSaid(text, this.#context.send));
    }
    return this.el;
  }
}

class NowLine {
  readonly el: HTMLElement;
  #context: ViewContext;
  #thoughtText = el("div", { class: "now-thought-text" });
  #thought = el("div", { class: "now-thought" }, this.#thoughtText);
  #mark = el("span", { class: "mark" });
  #said = el("span", { class: "says" });
  #status = el("div", { class: "now-status" }, this.#mark, this.#said);
  #turn: Turn | null = null;
  #hidesThought = false;
  #isInlineStatus = false;
  #shown = "";

  constructor(context: ViewContext) {
    this.#context = context;
    this.el = el("div", { class: "entry line now-line" });
  }

  show(turn: Turn, hidesThought: boolean, isWorkOpen: boolean, isInlineStatus: boolean) {
    this.#turn = turn;
    this.#hidesThought = hidesThought;
    this.#isInlineStatus = isInlineStatus;
    this.el.classList.toggle("inside", isWorkOpen);
    this.el.classList.toggle("brief", this.#context.view === "summary");
    setIcon(this.#mark, turn.state === "paused" ? "paused" : turn.workingSince === null ? "wait" : "running");
    this.tick();
  }

  tick() {
    if (!this.#turn) return;
    const thought = this.#hidesThought ? "" : words.liveThought(this.#turn, this.#context.mood);
    if (thought) {
      if (this.#thoughtText.textContent !== thought) {
        this.#thoughtText.textContent = thought;
        this.#thought.title = thought;
      }
      if (this.#thought.parentElement !== this.el) this.el.prepend(this.#thought);
    } else this.#thought.remove();
    if (this.#isInlineStatus) {
      this.#status.remove();
      return;
    }
    if (this.#status.parentElement !== this.el) this.el.append(this.#status);
    const now = runningNow(this.#turn);
    const step = now?.steps[0];
    const parts = words.statusParts(this.#turn, this.#context.mood, step, now?.isHelper, now?.steps.length ?? 0);
    const key = JSON.stringify(parts);
    if (this.#shown !== key) {
      this.#shown = key;
      this.#said.replaceChildren(...drawParts(parts, this.#context.send));
    }
  }
}

export function guess(turn: Turn, width: number, view: ConversationView = "transcript", opened?: ReadonlySet<string>): number {
  const across = Math.max(20, width / 7.4);
  const quoted = (item: Item) =>
    20 * Math.ceil(words.asks(answersOf(item)?.question ?? "").length / across) +
    (item.is === "message" && item.replyTo ? 34 : 0);
  const text = (item: Item) =>
    "content" in item ? item.content.reduce((sum, { block }) => {
      if (block.type !== "text") return sum + 260;
      return sum + 24 * Math.ceil(block.text.length / across) + 14 * (block.text.split("\n").length - 1);
    }, 6 + quoted(item)) : item.is === "gallery" ? 144 : item.is === "card" ? 300 : item.is === "widgets" ? (item.entries.length > 1 ? 260 : 220) : item.is === "screen" ? 72 : item.is === "permission" ? 66 : item.is === "suggestions" ? 32 + 64 * item.all.length : isAnswered(item) ? 0 : 26;
  const { lead: leadItems, stretches: all } = presentation(turn, view);
  const isOver = !!all.length && all.every((stretch) => stretch.settled);
  const shown = [
    ...leadItems.filter((item) => !isAnswered(item)),
    ...all.flatMap(({ items, work }) => items.filter((item) => !work.has(item) && !isPending(item) && !isAnswered(item))),
    ...all.flatMap(({ plan }) => plan ?? []),
  ];
  const folds = all.filter((stretch) => saysItWorked(turn, stretch, view, opened?.has(`work ${stretch.key}`))).length;
  const madeHeight = isOver ? (words.made(turn, view).length ? 44 : 0) + (turn.card ? 60 : 0) : 0;
  if (!shown.length && !folds && !madeHeight) return 0;
  return shown.reduce((sum, item) => sum + text(item), 26 * folds + 18 * all.length + madeHeight);
}
