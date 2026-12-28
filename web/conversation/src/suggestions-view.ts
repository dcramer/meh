import { el, icon, iconButton } from "./dom.ts";
import { type ItemView, type ViewContext, drawThread, row } from "./item-view.ts";
import type { Item, ItemOf, Suggested } from "./items.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import type { Id } from "./proto.ts";

const ACT_MS = 10_000;

export class SuggestionsView implements ItemView {
  readonly el: HTMLElement;
  #send: Send;
  #list = el("ul");
  #rows = new Map<Id, Row>();
  #all = el("button", { class: "button", onclick: () => this.#startAll() }, "Start all");

  constructor(item: ItemOf<"suggestions">, { send }: ViewContext) {
    this.#send = send;
    const card = el("div", { class: "suggestions", label: "Suggested threads" }, el("div", { class: "head" }, el("span", {}, "Suggested"), this.#all), this.#list);
    card.setAttribute("role", "group");
    this.el = row(item, card);
    this.update(item);
  }

  update(item: Item) {
    const { all } = item as ItemOf<"suggestions">;
    for (const [id, { el }] of this.#rows) {
      if (all.some((one) => one.id === id)) continue;
      el.remove();
      this.#rows.delete(id);
    }
    for (const one of all) {
      let row = this.#rows.get(one.id);
      if (!row) {
        row = new Row(one, this.#send);
        this.#rows.set(one.id, row);
        this.#list.append(row.el);
      }
      if (one.started) row.started(one.started);
    }
    this.#all.hidden = this.#open.length < 2;
  }

  get #open(): Row[] {
    return [...this.#rows.values()].filter(({ isOpen }) => isOpen);
  }

  #startAll() {
    for (const row of this.#open) row.start();
  }
}

class Row {
  readonly el: HTMLElement;
  isOpen = true;
  #one: Suggested;
  #send: Send;
  #start = el("button", { class: "button", onclick: () => this.start() });
  #here = el("button", { class: "button", onclick: () => this.#act("here") }, "Do it here");
  #dismiss = iconButton("close", "Dismiss", () => this.#act("dismiss"));

  constructor(one: Suggested, send: Send) {
    this.#one = one;
    this.#send = send;
    this.#start.textContent = this.#starts;
    if (one.project) this.#start.title = this.#starts;
    this.el = el(
      "li",
      {},
      el("div", { class: "noticed" }, el("span", { class: "title" }, one.title), el("p", {}, ...drawSaid(one.why, send))),
      el("div", { class: "acts" }, this.#start, ...(one.project ? [] : [this.#here]), this.#dismiss),
    );
  }

  get #starts(): string {
    if (this.#one.project) {
      return this.#one.subthread ? `Start subthread in ${this.#one.project.name}` : `Start in ${this.#one.project.name}`;
    }
    return this.#one.subthread ? "Start subthread" : "Start thread";
  }

  start() {
    this.#act("start");
  }

  started(thread: Id) {
    if (!this.isOpen) return;
    this.isOpen = false;
    this.el.className = "started";
    const prefix = this.#one.subthread ? "Started subthread " : "Started ";
    this.el.replaceChildren(icon("told"), el("span", {}, prefix, drawThread({ thread, title: this.#one.title }, this.#send), this.#one.project ? ` in ${this.#one.project.name}` : ""));
  }

  #act(act: "start" | "here" | "dismiss") {
    if (this.#start.disabled) return;
    this.#busy(true, act);
    this.#send({ call: "suggestion", suggestion: this.#one.id, act });
    setTimeout(() => this.#busy(false, act), ACT_MS);
  }

  #busy(on: boolean, act: "start" | "here" | "dismiss") {
    for (const button of [this.#start, this.#here, this.#dismiss]) button.disabled = on;
    if (act === "start") this.#start.textContent = on ? "Starting" : this.#starts;
  }
}
