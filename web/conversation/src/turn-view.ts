import { el, icon, patch, setIcon } from "./dom.ts";
import { GalleryView } from "./gallery.ts";
import { CardView, type ItemView, LineView, PlanView, type ViewContext, drawNumbered, drawParts } from "./item-view.ts";
import { type Item, type Turn, parts } from "./items.ts";
import { MessageView } from "./message-view.ts";
import { arrive } from "./motion.ts";
import { QuestionView } from "./question.ts";
import { StepsView } from "./step-view.ts";
import * as words from "./words.ts";

type Drawn = { view: ItemView; rev: number };

export class TurnView {
  readonly el: HTMLElement;
  readonly turn: Turn;
  nodes: HTMLElement[] = [];
  #context: ViewContext;
  #items = new Map<string, Drawn>();
  #line: WorkLine | null = null;
  #facts: HTMLElement | null = null;
  #rev = -1;
  #open = false;
  #fresh: ItemView[] = [];

  constructor(turn: Turn, context: ViewContext) {
    this.turn = turn;
    this.#context = context;
    this.el = el("section", { class: "turn", key: turn.key });
  }

  get #key() {
    return `work ${this.turn.key}`;
  }

  get question(): QuestionView | null {
    for (const { view } of this.#items.values()) if (view instanceof QuestionView && view.open) return view;
    return null;
  }

  view(key: string): HTMLElement | undefined {
    return this.#items.get(key)?.view.el;
  }

  sync(news = false, reading: () => boolean = () => false) {
    const { turn } = this;
    const { opened } = this.#context;
    if (this.#rev === turn.rev) return;
    this.#rev = turn.rev;
    if (this.#open && turn.state === "done" && (this.#touched() || reading())) opened.add(this.#key);
    this.#open = turn.begun && turn.state !== "done";
    this.#draw(news);
  }

  tick(now: number) {
    this.#line?.tick(now);
    for (const { view } of this.#items.values()) view.tick?.(now);
  }

  setMood() {
    this.#line?.tick(Date.now());
  }

  rename() {
    for (const { view } of this.#items.values()) {
      if (view instanceof LineView || view instanceof QuestionView) for (const item of this.turn.items) if (item.key === view.el.dataset.key) view.update(item);
    }
  }

  measure() {
    for (const view of this.#fresh) view.placed!();
    this.#fresh = [];
  }

  #touched(): boolean {
    const { opened } = this.#context;
    return this.turn.items.some((item) => item.is === "steps" && (opened.has(`steps ${item.key}`) || item.steps.some((step) => opened.has(`step ${step.id}`))));
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#line!.el, () => {
      if (!opened.delete(this.#key)) opened.add(this.#key);
      this.#draw(false);
    });
  }

  #draw(news: boolean) {
    const { turn } = this;
    const open = this.#context.opened.has(this.#key);
    const { lead, body, answer, end, folds } = parts(turn, open);
    const nodes = [...lead.map((item) => this.#item(item, news))];
    if (turn.begun) {
      this.#line ??= new WorkLine(this.#context, () => this.#toggle());
      this.#line.show(turn, folds, open);
      nodes.push(this.#line.el);
    }
    for (const item of body) nodes.push(this.#item(item, news));
    if (answer) nodes.push(this.#item(answer, news));
    const facts = turn.state === "done" ? this.#drawFacts() : null;
    if (facts) nodes.push(facts);
    if (end) nodes.push(this.#item(end, news));
    this.nodes = nodes.filter((node) => node !== this.#line?.el);

    const keep = new Set(nodes);
    for (const [key, { view }] of this.#items) {
      if (keep.has(view.el)) continue;
      this.#context.frames.release(view.el);
      view.el.remove();
      this.#items.delete(key);
    }
    if (!facts) this.#facts?.remove();
    let at = this.el.firstElementChild;
    for (const node of nodes) {
      if (node === at) at = at.nextElementSibling;
      else this.el.insertBefore(node, at);
    }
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
    if (news && (item.is === "question" || item.is === "reply")) arrive(view.el);
    return view.el;
  }

  #create(item: Item): ItemView {
    const context = this.#context;
    switch (item.is) {
      case "message":
      case "said":
      case "reply":
        return new MessageView(item, context);
      case "steps":
        return new StepsView(item, context);
      case "gallery":
        return new GalleryView(item, context);
      case "card":
        return new CardView(item, context);
      case "plan":
        return new PlanView(item, context);
      case "question":
        return new QuestionView(item, context);
      default:
        return new LineView(item, context);
    }
  }

  #drawFacts(): HTMLElement | null {
    const { send } = this.#context;
    const { pr } = this.turn;
    const changes = words.changes(this.turn);
    if (!changes.length && !pr) return null;
    this.#facts ??= el("div", { class: "entry line facts" }, el("span", { class: "mark" }), el("div"));
    const open = el("button", { class: "link", title: "Open everything that changed", onclick: () => send({ call: "openPanel", name: "changes", detail: "" }) }, "Open changes");
    patch(this.#facts.lastElementChild!, [
      ...(changes.length ? [el("p", {}, ...drawParts(changes, send), " ", open)] : []),
      ...(pr ? [el("p", {}, ...drawNumbered(words.pullRequest(pr), pr, send))] : []),
    ]);
    return this.#facts;
  }
}

class WorkLine {
  readonly el: HTMLElement;
  #context: ViewContext;
  #toggle: () => void;
  #mark = el("span", { class: "mark" });
  #body = el("div");
  #said = document.createTextNode("");
  #button: HTMLButtonElement | null = null;
  #turn: Turn | null = null;

  constructor(context: ViewContext, toggle: () => void) {
    this.#context = context;
    this.#toggle = toggle;
    this.el = el("div", { class: "entry line work" }, this.#mark, this.#body);
  }

  show(turn: Turn, folds: boolean, open: boolean) {
    this.#turn = turn;
    const done = turn.state === "done";
    this.el.classList.toggle("going", !done);
    if (!done) {
      if (this.#said.parentNode !== this.#body) this.#body.replaceChildren(this.#said);
      setIcon(this.#mark, turn.state === "paused" ? "paused" : turn.workingSince === null ? "wait" : "running");
      return this.tick(Date.now());
    }
    const said = drawParts(words.worked(turn, 0), this.#context.send);
    if (!folds) {
      setIcon(this.#mark, null);
      this.#button = null;
      return patch(this.#body, said);
    }
    if (!this.#button) {
      this.#mark.replaceChildren(icon("opens"));
      this.#button = el("button", { class: "worked", onclick: () => this.#toggle() });
      this.#body.replaceChildren(this.#button);
    }
    patch(this.#button, [...said, " ", el("span", { class: "link" }, open ? "Hide work" : "Show work")]);
    this.#button.setAttribute("aria-expanded", String(open));
    this.el.classList.toggle("open", open);
  }

  tick(now: number) {
    if (!this.#turn || this.#turn.state === "done") return;
    const said = words.status(this.#turn, this.#context.mood, now);
    if (this.#said.data !== said) this.#said.data = said;
  }
}

export function guess(turn: Turn, width: number): number {
  const across = Math.max(20, (width - 64) / 7.4);
  const text = (item: Item) =>
    "content" in item ? item.content.reduce((sum, { block }) => {
      if (block.type !== "text") return sum + 260;
      return sum + 24 * Math.ceil(block.text.length / across) + 14 * (block.text.split("\n").length - 1);
    }, 18) : item.is === "gallery" ? 240 : item.is === "card" ? 300 : item.is === "question" ? 220 : 40;
  const { lead, body, answer } = parts(turn, false);
  const all = [...lead, ...body, ...(answer ? [answer] : [])];
  return all.reduce((sum, item) => sum + text(item), (turn.begun ? 40 : 0) + (turn.files.size || turn.pr ? 36 : 0) + 14);
}
