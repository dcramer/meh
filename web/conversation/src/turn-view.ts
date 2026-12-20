import { el, icon, inUse, patch, setIcon } from "./dom.ts";
import { AwayView } from "./away-view.ts";
import { clock } from "./clock.ts";
import { GalleryView } from "./gallery.ts";
import { CardView, type ItemView, LineView, PlanView, type ViewContext, drawParts } from "./item-view.ts";
import { type Item, type ItemOf, type Stretch, type Subthread, type Turn, answersOf, isRunning, lead, runningNow, stretches } from "./items.ts";
import { drawSaid } from "./markdown-view.ts";
import { MessageView } from "./message-view.ts";
import { arrive } from "./motion.ts";
import { drawPr, prIcon } from "./pr-view.ts";
import { StepsView } from "./step-view.ts";
import { SubthreadList, SubthreadsView } from "./subthreads-view.ts";
import { ScreenView } from "./screen-view.ts";
import { SuggestionsView } from "./suggestions-view.ts";
import { spent } from "./time.ts";
import type { Spot } from "./turns.ts";
import * as words from "./words.ts";

type Drawn = { view: ItemView; rev: number };

export class TurnView {
  readonly el: HTMLElement;
  turn: Turn;
  nodes: HTMLElement[] = [];
  #context: ViewContext;
  #items = new Map<string, Drawn>();
  #folds = new Map<string, Fold>();
  #now: NowLine | null = null;
  #made: HTMLElement | null = null;
  #unfolded: SubthreadList | null = null;
  #rev = -1;
  #fresh: ItemView[] = [];

  constructor(turn: Turn, context: ViewContext) {
    this.turn = turn;
    this.#context = context;
    this.el = el("section", { class: "turn", key: turn.key });
  }

  foldOver(seq: number): HTMLElement | null {
    const away = this.turn.items.find((item) => item.is === "away" && item.seq === seq);
    const over = away && stretches(this.turn).find((stretch) => stretch.work.has(away));
    return (over && this.#folds.get(`work ${over.key}`)?.el) ?? null;
  }

  view(key: string): HTMLElement | undefined {
    return this.#items.get(key)?.view.el;
  }

  reveal({ item, step }: Spot): HTMLElement {
    if (!item) return this.el;
    const { opened } = this.#context;
    const work = stretches(this.turn).find((stretch) => stretch.work.has(item));
    if (work) opened.add(`work ${work.key}`);
    if (step) opened.add(`steps ${item.key}`).add(`step ${step}`);
    this.#draw(false);
    const view = this.#items.get(item.key)?.view;
    if (step) view?.update(item, this.turn);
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
    this.#now?.tick(now);
    for (const fold of this.#folds.values()) fold.tick(now);
    for (const { view } of this.#items.values()) view.tick?.(now);
  }

  rename() {
    for (const { view } of this.#items.values()) {
      if (view instanceof LineView) for (const item of this.turn.items) if (item.key === view.el.dataset.key) view.update(item);
    }
  }

  measure() {
    for (const view of this.#fresh) view.placed!();
    this.#fresh = [];
  }

  fit() {
    for (const { view } of this.#items.values()) view.fit?.();
  }

  #toggle(fold: Fold, key: string) {
    const { opened, keep } = this.#context;
    keep(fold.el, () => {
      if (opened.delete(key)) for (const item of stretches(this.turn).flatMap(({ work }) => [...work])) close(item, opened);
      else opened.add(key);
      this.#draw(false);
    });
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
    const nodes = lead(turn).map((item) => this.#item(item, false));
    const all = stretches(turn);
    const isOver = !!all.length && all.every((stretch) => stretch.settled);
    const folds = new Set<string>();
    let isAway = false;
    for (const stretch of all) {
      const key = `work ${stretch.key}`;
      const open = opened.has(key);
      if (!stretch.settled || stretch.work.size || turn.quiet) {
        nodes.push(this.#fold(key, stretch, open));
        folds.add(key);
      }
      for (const item of stretch.items) {
        if (isElsewhere(item)) continue;
        const isWork = stretch.work.has(item);
        const stays = isWork && this.#stays(item);
        if (isWork && !open && !stays) continue;
        if (item.is === "away" && isAway) continue;
        isAway ||= item.is === "away";
        if (isOver && item === lastWord(turn, all)) nodes.push(...this.#drawMade(news));
        const node = this.#item(item, news);
        node.classList.toggle("past", isWork && !stays);
        node.classList.toggle("aside", item.is === "said" && (!stretch.settled || isWork));
        nodes.push(node);
      }
    }
    if (isOver && !lastWord(turn, all)) nodes.push(...this.#drawMade(news));
    const plan = all.at(-1)?.plan;
    const planNode = plan && this.#item(plan, news);
    if (planNode) {
      planNode.classList.remove("past");
      nodes.push(planNode);
    }
    const isHeld = turn.state === "paused" && turn.items.some((item) => item.is === "pause" && !item.over);
    if (turn.begun && !isOver && !isHeld) {
      this.#now ??= new NowLine(this.#context, () => this.#openRunning());
      this.#now.show(turn);
      nodes.push(this.#now.el);
    }
    this.nodes = nodes.filter((node) => node !== this.#now?.el && node !== planNode);

    const keep = new Set(nodes);
    for (const [key, { view }] of this.#items) {
      if (keep.has(view.el)) continue;
      this.#context.frames.release(view.el);
      view.el.remove();
      this.#items.delete(key);
    }
    for (const [key, fold] of this.#folds) {
      if (folds.has(key)) continue;
      fold.el.remove();
      this.#folds.delete(key);
    }
    for (const node of [this.#now?.el, this.#made]) if (node && !keep.has(node)) node.remove();
    let at = this.el.firstElementChild;
    for (const node of nodes) {
      if (node === at) at = at.nextElementSibling;
      else this.el.insertBefore(node, at);
    }
  }

  #fold(key: string, stretch: Stretch, open: boolean): HTMLElement {
    let fold = this.#folds.get(key);
    if (!fold) {
      const made: Fold = new Fold(this.#context, () => this.#toggle(made, key), () => this.#fetch());
      this.#folds.set(key, (fold = made));
    }
    fold.show(this.turn, stretch, open);
    return fold.el;
  }

  #fetch() {
    const away = this.turn.items.find((item) => item.is === "away");
    if (away?.is === "away") this.#context.wholeTurns.bring(away.seq, () => {});
  }

  #openRunning() {
    const group = runningNow(this.turn);
    if (!group) return;
    const { opened, keep } = this.#context;
    keep(this.#now!.el, () => {
      opened.add(`steps ${group.key}`);
      const running = group.steps.filter(isRunning);
      if (running.length === 1) opened.add(`step ${running[0]!.id}`);
      this.#items.get(group.key)?.view.update(group, this.turn);
      this.#draw(false);
    }, true);
  }

  #drawMade(news: boolean): HTMLElement[] {
    const { turn } = this;
    const { send, opened } = this.#context;
    const all = turn.quiet ? [] : words.made(turn);
    const card = turn.quiet ? null : turn.card;
    if (!all.length && !card) return [];
    const threads = words.folded(turn);
    const key = `subthreads ${turn.key}`;
    const isOpen = threads.length > 1 && opened.has(key);
    const open = ({ opens }: words.Made) => {
      if (opens === "changes") send({ call: "openPanel", name: "changes", detail: "" });
      else if (opens === "pr") send({ call: "openLink", url: turn.pr!.url });
      else if (threads.length === 1) send({ call: "openPanel", name: "thread", detail: threads[0]!.thread });
      else this.#unfold(key);
    };
    if (!this.#made?.isConnected) this.#made = el("div", { class: `entry made${news ? " arrives" : ""}` });
    const buttons = all.map((one) => {
      const isList = one.opens === "subthread" && threads.length > 1;
      const button = el("button", { title: one.about, onclick: () => open(one) }, el("span", {}, one.opens === "pr" && prIcon(turn.pr!), ...drawParts(one.said, send)), one.verb && el("span", { class: "verb" }, one.verb), isList && icon("opens"));
      if (isList) button.setAttribute("aria-expanded", String(isOpen));
      return button;
    });
    this.#made!.replaceChildren(...buttons, ...(isOpen ? [this.#list(threads)] : []), ...(card ? [drawPr(card, turn.pr!, send)] : []));
    return [this.#made!];
  }

  #list(threads: Subthread[]): HTMLElement {
    this.#unfolded ??= new SubthreadList(this.#context);
    this.#unfolded.update(threads);
    return this.#unfolded.el;
  }

  #unfold(key: string) {
    const { opened, keep } = this.#context;
    keep(this.#made!, () => {
      if (!opened.delete(key)) opened.add(key);
      this.#draw(false);
    });
    this.#made!.querySelector<HTMLElement>("[aria-expanded]")?.focus();
  }

  #item(item: Item, news: boolean): HTMLElement {
    const drawn = this.#items.get(item.key);
    if (drawn) {
      if (drawn.rev !== item.rev) drawn.view.update(item, this.turn);
      drawn.rev = item.rev;
      return drawn.view.el;
    }
    const view = this.#create(item);
    this.#items.set(item.key, { view, rev: item.rev });
    if (view.placed) this.#fresh.push(view);
    if (news && (item.is === "question" || item.is === "reply" || answersOf(item))) arrive(view.el);
    return view.el;
  }

  #create(item: Item): ItemView {
    const context = this.#context;
    switch (item.is) {
      case "message":
      case "said":
      case "reply":
        return new MessageView(item, context);
      case "away":
        return new AwayView(item, context);
      case "steps":
        return new StepsView(item, context);
      case "gallery":
        return new GalleryView(item, context);
      case "card":
        return new CardView(item, context);
      case "screen":
        return new ScreenView(item, context);
      case "plan":
        return new PlanView(item, context);
      case "subthreads":
        return new SubthreadsView(item, context);
      case "suggestions":
        return new SuggestionsView(item, context);
      default:
        return new LineView(item, context);
    }
  }
}

function lastWord(turn: Turn, all: Stretch[]): Item | null {
  const last = all.at(-1)?.items.at(-1);
  return last && last === turn.end ? last : null;
}

const isOpened = ({ key, steps }: ItemOf<"steps">, opened: Set<string>) =>
  (steps.length > 1 && opened.has(`steps ${key}`)) || steps.some(({ id }) => opened.has(`step ${id}`));

function close(item: Item, opened: Set<string>) {
  if (item.is !== "steps") return;
  opened.delete(`steps ${item.key}`);
  for (const { id } of item.steps) opened.delete(`step ${id}`);
}

const isElsewhere = (item: Item) => item.is === "question" && item.state !== "dropped";

class Fold {
  readonly el: HTMLElement;
  #context: ViewContext;
  #said = el("span");
  #shown = "";
  #of: { turn: Turn; stretch: Stretch } | null = null;
  #button: HTMLButtonElement;

  constructor(context: ViewContext, toggle: () => void, near: () => void) {
    this.#context = context;
    this.#button = el("button", { class: "act", onclick: toggle }, this.#said, icon("opens"));
    this.#button.addEventListener("pointerenter", near);
    this.el = el("div", { class: "entry fold" }, this.#button);
  }

  show(turn: Turn, stretch: Stretch, open: boolean) {
    this.#of = { turn, stretch };
    const canOpen = stretch.work.size > 0;
    this.#button.disabled = !canOpen;
    if (canOpen) this.#button.setAttribute("aria-expanded", String(open));
    else this.#button.removeAttribute("aria-expanded");
    this.el.classList.toggle("open", open);
    this.tick(clock());
  }

  tick(now: number) {
    if (!this.#of) return;
    const { turn, stretch } = this.#of;
    const said = turn.quiet ? words.nothingForYou(turn) : words.worked(stretch, turn, now);
    if (this.#shown === said) return;
    this.#shown = said;
    patch(this.#said, drawSaid(said, this.#context.send));
  }
}

class NowLine {
  readonly el: HTMLElement;
  #context: ViewContext;
  #mark = el("span", { class: "mark" });
  #said = el("span");
  #time = el("span", { class: "took" });
  #button: HTMLButtonElement;
  #turn: Turn | null = null;
  #steps: ItemOf<"steps">["steps"] = [];
  #helper: string | null = null;
  #isOpened = false;

  constructor(context: ViewContext, open: () => void) {
    this.#context = context;
    this.#button = el("button", { class: "act", onclick: open }, this.#said, this.#time, icon("opens"));
    this.el = el("div", { class: "entry line now-line" }, this.#mark, this.#button);
  }

  show(turn: Turn) {
    this.#turn = turn;
    const group = runningNow(turn);
    this.#steps = group?.steps.filter(isRunning) ?? [];
    this.#isOpened = !!group && isOpened(group, this.#context.opened);
    this.#helper = group?.helper ?? null;
    this.#button.disabled = !this.#steps.length || this.#isOpened;
    setIcon(this.#mark, turn.state === "paused" ? "paused" : turn.workingSince === null ? "wait" : "running");
    this.tick(clock());
  }

  tick(now: number) {
    if (!this.#turn) return;
    const { mood, send } = this.#context;
    const [first] = this.#steps;
    const isTold = !!first && !this.#isOpened && !mood.trouble && !mood.isAway;
    const began = isTold ? Math.min(...this.#steps.map((step) => step.began ?? now)) : now;
    const time = now - began >= 1000 ? spent(now - began) : "";
    if (this.#time.textContent !== time) this.#time.textContent = time;
    const said = isTold ? words.stepsSentence(this.#steps, this.#helper) : [words.status(this.#turn, mood, first)];
    patch(this.#said, drawParts(said, send));
  }
}

export function guess(turn: Turn, width: number): number {
  const across = Math.max(20, width / 7.4);
  const quoted = (item: Item) => 20 * Math.ceil(words.asks(answersOf(item)?.question ?? "").length / across);
  const text = (item: Item) =>
    "content" in item ? item.content.reduce((sum, { block }) => {
      if (block.type !== "text") return sum + 260;
      return sum + 24 * Math.ceil(block.text.length / across) + 14 * (block.text.split("\n").length - 1);
    }, 20 + quoted(item)) : item.is === "gallery" ? 240 : item.is === "card" ? 300 : item.is === "screen" ? 72 : item.is === "suggestions" ? 32 + 64 * item.all.length : isElsewhere(item) ? 0 : 40;
  const all = stretches(turn);
  const shown = [...lead(turn), ...all.flatMap(({ items, work }) => items.filter((item) => !work.has(item))), ...all.flatMap(({ plan }) => plan ?? [])];
  const folds = all.filter(({ work }) => work.size).length;
  return shown.reduce((sum, item) => sum + text(item), 40 * folds + (turn.files.size || (turn.pr && !turn.card) ? 48 : 0) + (turn.card ? 64 : 0) + 40);
}
