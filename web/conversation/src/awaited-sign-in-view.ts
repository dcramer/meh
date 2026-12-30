import { el } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { arrive } from "./motion.ts";
import type { AwaitedSignInRow } from "./proto.ts";
import { dot } from "./subthread-row.ts";

class AwaitedSignInCard {
  readonly el: HTMLElement;
  #row: AwaitedSignInRow | null = null;
  #shown = "";
  #mark = el("span", { class: "mark" });
  #says = el("p", { class: "permission-says" });
  #title = el("p", { class: "permission-title" });
  #status = el("p", { class: "permission-says" });
  #where = el("p", { class: "permission-says" });
  #act: HTMLButtonElement;
  #cancel: HTMLButtonElement;
  #acts: HTMLElement;

  constructor(send: ViewContext["send"]) {
    const owner = () => this.#row!.id;
    this.#status.setAttribute("role", "status");
    this.#status.setAttribute("aria-live", "polite");
    this.#cancel = el(
      "button",
      { class: "button", onclick: () => send({ call: "cancelAwaited", owner: owner() }) },
      "Cancel",
    );
    this.#act = el(
      "button",
      { class: "button main", onclick: () => send({ call: "connectAwaited", owner: owner() }) },
      "Sign in",
    );
    this.#acts = el("div", { class: "permission-acts" }, this.#cancel, this.#act);
    const words = el("div", { class: "permission-words" }, this.#says, this.#title, this.#status, this.#where);
    const box = el("div", { class: "permission" }, this.#mark, words, this.#acts);
    this.el = el("div", { class: "entry boxed" }, box);
    this.el.setAttribute("role", "group");
  }

  update(row: AwaitedSignInRow) {
    const shown = JSON.stringify(row);
    if (shown === this.#shown) return;
    this.#shown = shown;
    this.#row = row;
    this.el.setAttribute("aria-label", row.title);
    const busy = !!row.inProgress;
    this.#mark.replaceChildren(busy ? working() : dot("needs-you", "Needs you"));
    put(this.#says, row.says);
    put(this.#title, row.title);
    put(this.#status, row.inProgress);
    put(this.#where, busy ? null : row.elsewhere);
    this.#act.textContent = row.button;
    this.#act.hidden = busy || !row.canAct;
    this.#cancel.hidden = !busy;
    this.#acts.hidden = this.#act.hidden && this.#cancel.hidden;
  }
}

function put(node: HTMLElement, words: string | null) {
  node.textContent = words;
  node.hidden = !words;
}

function working(): HTMLElement {
  const ring = el("span", { class: "ring", label: "Working" });
  ring.setAttribute("role", "img");
  return ring;
}

export class AwaitedSignIns {
  readonly el = el("div", { class: "permissions", hidden: true });
  #send: ViewContext["send"];
  #cards = new Map<string, AwaitedSignInCard>();

  constructor(send: ViewContext["send"]) {
    this.#send = send;
  }

  update(rows: readonly AwaitedSignInRow[], news = false) {
    for (const [id, card] of this.#cards) {
      if (rows.some((row) => row.id === id)) continue;
      card.el.remove();
      this.#cards.delete(id);
    }
    rows.forEach((row, at) => {
      let card = this.#cards.get(row.id);
      const isNew = !card;
      card ??= new AwaitedSignInCard(this.#send);
      this.#cards.set(row.id, card);
      card.update(row);
      if (this.el.children[at] !== card.el) this.el.insertBefore(card.el, this.el.children[at] ?? null);
      if (isNew && news) arrive(card.el);
    });
    this.el.hidden = !rows.length;
  }
}
