import { el, icon } from "./dom.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import { type Item, type ItemOf, type Subthread, type SubthreadState, stateOf, stillIn, toneOf } from "./items.ts";
import { drawSaid } from "./markdown-view.ts";
import { prIcon } from "./pr-view.ts";
import type { Id } from "./proto.ts";
import { facts } from "./words.ts";

export class SubthreadsView implements ItemView {
  readonly el: HTMLElement;
  #list: SubthreadList;

  constructor(item: ItemOf<"subthreads">, context: ViewContext) {
    this.#list = new SubthreadList(context);
    this.el = row(item, this.#list.el);
    this.update(item);
  }

  update(item: Item) {
    this.#list.update(stillIn(item as ItemOf<"subthreads">));
  }

  tick() {
    this.#list.tick(Date.now());
  }
}

export class SubthreadList {
  readonly el = el("ul", { class: "subthreads", label: "Subthreads" });
  #context: ViewContext;
  #rows = new Map<Id, Row>();

  constructor(context: ViewContext) {
    this.#context = context;
  }

  update(threads: readonly Subthread[]) {
    const now = Date.now();
    for (const [id, { el }] of this.#rows) {
      if (threads.some(({ thread }) => thread === id)) continue;
      el.remove();
      this.#rows.delete(id);
    }
    for (const thread of threads) {
      let row = this.#rows.get(thread.thread);
      if (!row) {
        row = new Row(thread, this.#context);
        this.#rows.set(thread.thread, row);
        this.el.append(row.el);
      }
      row.update(now);
    }
  }

  tick(now: number) {
    for (const row of this.#rows.values()) row.tick(now);
  }
}

class Row {
  readonly el: HTMLElement;
  #thread: Subthread;
  #context: ViewContext;
  #mark = el("span", { class: "mark" });
  #facts = el("span", { class: "facts" });
  #said = el("p");
  #drawn = "";
  #known = "";

  constructor(thread: Subthread, context: ViewContext) {
    this.#thread = thread;
    this.#context = context;
    const open = () => context.send({ call: "openPanel", name: "thread", detail: thread.thread });
    const title = el("button", { class: "title", title: "Open this subthread", onclick: open }, thread.title);
    this.el = el("li", {}, this.#mark, title, this.#facts, icon("opens"), this.#said);
  }

  update(now: number) {
    const state = stateOf(this.#thread);
    const said = state === "needs-you" ? (this.#thread.now?.asks ?? this.#thread.said) : this.#thread.said;
    const worksOn = state === "needs-you" && this.#thread.now?.is_working === true;
    const isAway = this.#thread.now?.is_away === true;
    const onlyLeftSomething = state === "running" && !isAway && this.#thread.now?.is_working === false;
    const drawn = `${state} ${worksOn} ${onlyLeftSomething} ${isAway} ${said}`;
    if (drawn !== this.#drawn) {
      this.#drawn = drawn;
      this.el.classList.toggle("is-away", isAway);
      this.#mark.replaceChildren(worksOn ? dot("needs-you is-working", "Needs you, still running") : onlyLeftSomething ? icon("background") : MARKS[state]());
      this.#said.hidden = !said;
      this.#said.replaceChildren(...drawSaid(said, this.#context.send));
    }
    this.tick(now);
  }

  tick(now: number) {
    const said = facts(this.#thread, now);
    const pr = this.#thread.now?.pr;
    const known = `${said} ${pr?.state} ${pr && toneOf(pr)}`;
    if (known === this.#known) return;
    this.#known = known;
    const at = pr ? said.indexOf(`#${pr.number}`) : -1;
    this.#facts.replaceChildren(...(pr ? [said.slice(0, at), prIcon(pr), said.slice(at)] : [said]));
  }
}

const MARKS: Record<SubthreadState, () => Element> = {
  "needs-you": () => dot("needs-you", "Needs you"),
  later: () => icon("later"),
  running: () => icon("running"),
  finished: () => icon("done"),
  stopped: () => icon("stopped"),
  failed: () => dot("dot is-failed", "Failed"),
};

function dot(kind: string, label: string): HTMLElement {
  const mark = el("span", { class: kind, label });
  mark.setAttribute("role", "img");
  return mark;
}
