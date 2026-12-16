import { el, patch, setIcon } from "./dom.ts";
import { GalleryView } from "./gallery.ts";
import { CardView, type ItemView, LineView, PlanView, type ViewContext, drawParts } from "./item-view.ts";
import { type Item, type Turn, parts } from "./items.ts";
import { drawSaid } from "./markdown-view.ts";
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
  #latest: HTMLElement | null = null;
  #rev = -1;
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

  sync(news = false) {
    if (this.#rev === this.turn.rev) return;
    this.#rev = this.turn.rev;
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

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#line!.el, () => {
      if (!opened.delete(this.#key)) opened.add(this.#key);
      this.#draw(false);
    }, this.turn.workingSince !== null);
  }

  #draw(news: boolean) {
    const { turn } = this;
    const { above, subthreads, work } = parts(turn);
    const open = work.length > 0 && this.#context.opened.has(this.#key);
    const nodes = above.map((item) => this.#item(item, news));
    if (turn.begun) {
      this.#line ??= new WorkLine(this.#context, () => this.#toggle());
      this.#line.show(turn, work.length > 0, open);
      nodes.push(this.#line.el);
      if (!open && turn.workingSince !== null) nodes.push(this.#drawLatest());
      for (const item of open ? work : subthreads) nodes.push(this.#item(item, news));
    }
    this.nodes = nodes.filter((node) => node !== this.#line?.el && node !== this.#latest);

    const keep = new Set(nodes);
    for (const [key, { view }] of this.#items) {
      if (keep.has(view.el)) continue;
      this.#context.frames.release(view.el);
      view.el.remove();
      this.#items.delete(key);
    }
    if (this.#latest && !keep.has(this.#latest)) this.#latest.remove();
    let at = this.el.firstElementChild;
    for (const node of nodes) {
      if (node === at) at = at.nextElementSibling;
      else this.el.insertBefore(node, at);
    }
  }

  #drawLatest(): HTMLElement {
    this.#latest ??= el("div", { class: "entry line latest-said" }, el("span", { class: "mark" }), el("div"));
    const said = words.latest(this.turn);
    if (said) patch(this.#latest.lastElementChild!, drawParts(said, this.#context.send));
    return this.#latest;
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
    if (news && (item.is === "question" || item.is === "reply" || (item === this.turn.answer && this.turn.state === "done"))) arrive(view.el);
    return view.el;
  }

  #create(item: Item): ItemView {
    const context = this.#context;
    switch (item.is) {
      case "message":
      case "said":
      case "reply":
        return new MessageView(item, this.turn, context);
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
}

class WorkLine {
  readonly el: HTMLElement;
  #context: ViewContext;
  #mark = el("span", { class: "mark" });
  #said = el("span");
  #button: HTMLButtonElement;
  #turn: Turn | null = null;

  constructor(context: ViewContext, toggle: () => void) {
    this.#context = context;
    this.#button = el("button", { class: "link show-work", onclick: toggle });
    this.el = el("div", { class: "entry line work" }, this.#mark, el("div", {}, this.#said, this.#button));
  }

  show(turn: Turn, canOpen: boolean, open: boolean) {
    this.#turn = turn;
    const done = turn.state === "done";
    this.el.classList.toggle("going", !done);
    this.el.classList.toggle("open", open);
    this.#button.hidden = !canOpen;
    this.#button.textContent = open ? "Hide work" : "Show work";
    this.#button.setAttribute("aria-expanded", String(open));
    setIcon(this.#mark, done ? null : turn.state === "paused" ? "paused" : turn.workingSince === null ? "wait" : "running");
    if (!done) return this.tick(Date.now());
    patch(this.#said, turn.quiet ? [el("span", {}, ...drawSaid(words.nothingForYou(turn), this.#context.send))] : words.facts(turn).map((fact) => this.#draw(fact, turn)));
  }

  #draw({ said, opens, about }: words.Fact, turn: Turn): HTMLElement {
    const { send } = this.#context;
    const shown = drawParts(said, send);
    if (!opens) return el("span", {}, ...shown);
    const open = () => {
      if (opens === "changes") send({ call: "openPanel", name: "changes", detail: "" });
      else if (opens === "pr") send({ call: "openLink", url: turn.pr!.url });
      else for (const item of turn.items) if (item.is === "subthread") send({ call: "openPanel", name: "thread", detail: item.thread });
    };
    return el("button", { class: "link", ...(about && { title: about }), onclick: open }, ...shown);
  }

  tick(now: number) {
    if (!this.#turn || this.#turn.state === "done") return;
    const said = words.status(this.#turn, this.#context.mood, now);
    if (this.#said.textContent !== said) patch(this.#said, [said]);
  }
}

export function guess(turn: Turn, width: number): number {
  const across = Math.max(20, (width - 64) / 7.4);
  const text = (item: Item) =>
    "content" in item ? item.content.reduce((sum, { block }) => {
      if (block.type !== "text") return sum + 260;
      return sum + 24 * Math.ceil(block.text.length / across) + 14 * (block.text.split("\n").length - 1);
    }, 18) : item.is === "gallery" ? 240 : item.is === "card" ? 300 : item.is === "question" ? 220 : 40;
  const { above, subthreads } = parts(turn);
  return [...above, ...subthreads].reduce((sum, item) => sum + text(item), (turn.begun ? 40 : 0) + 14);
}
