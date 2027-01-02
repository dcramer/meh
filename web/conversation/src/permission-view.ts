import { type IconName, el, setIcon } from "./dom.ts";
import type { Item, ItemOf } from "./items.ts";
import type { ItemView, ViewContext } from "./item-view.ts";
import { arrive } from "./motion.ts";
import type { PermissionRow } from "./proto.ts";
import { dot } from "./subthread-row.ts";

const LINES: Partial<Record<PermissionRow["stage"], IconName>> = { done: "done", declined: "close", over: "note" };

export const isWaiting = ({ stage }: PermissionRow) => !LINES[stage];

class PermissionCard {
  readonly el: HTMLElement;
  #row: PermissionRow | null = null;
  #shown = "";
  #isLine: boolean | null = null;
  #mark = el("span", { class: "mark" });
  #says = el("p", { class: "permission-says" });
  #title = el("p", { class: "permission-title" });
  #trouble = el("p", { class: "permission-says is-trouble" });
  #where = el("p", { class: "permission-says" });
  #inspectIcon = el("span", { class: "permission-inspect-icon" });
  #inspect: HTMLButtonElement;
  #decline: HTMLButtonElement;
  #review: HTMLButtonElement;
  #acts: HTMLElement;
  #words: HTMLElement;
  #box = el("div", { class: "permission" });

  constructor(send: ViewContext["send"], props: { key?: string } = {}) {
    const permission = () => this.#row!.id;
    setIcon(this.#inspectIcon, "panel");
    this.#inspect = el(
      "button",
      {
        class: "permission-inspect",
        hidden: true,
        onclick: () => {
          const artifact = this.#row?.targetArtifact;
          if (artifact) send({ call: "openPanel", name: "artifact", detail: artifact });
        },
      },
      this.#inspectIcon,
      el("span", {}, "Open artifact"),
    );
    this.#decline = el("button", { class: "button", onclick: () => send({ call: "declinePermission", permission: permission() }) }, "Not now");
    this.#review = el("button", { class: "button main", onclick: () => send({ call: "reviewPermission", permission: permission() }) }, "Review");
    this.#acts = el("div", { class: "permission-acts" }, this.#decline, this.#review);
    this.#words = el("div", { class: "permission-words" });
    this.el = el("div", { class: "entry", ...props });
    this.el.setAttribute("role", "group");
  }

  update(row: PermissionRow) {
    const shown = JSON.stringify(row);
    if (shown === this.#shown) return;
    this.#shown = shown;
    this.#row = row;
    const line = LINES[row.stage];
    if (this.#isLine !== !!line) this.#draw(!!line);
    this.el.setAttribute("aria-label", row.title);
    if (line) setIcon(this.#mark, line);
    else this.#mark.replaceChildren(...(row.stage === "waiting" ? [dot("needs-you", "Needs you")] : row.stage === "approved" ? [working()] : []));
    put(this.#says, row.says);
    put(this.#title, row.title);
    put(this.#trouble, row.trouble);
    put(this.#where, row.whereToAnswer);
    this.#inspect.hidden = !row.targetArtifact;
    this.#review.hidden = !row.canReview;
    this.#decline.hidden = !row.canDecline;
    this.#acts.hidden = !row.canReview && !row.canDecline;
  }

  #draw(isLine: boolean) {
    this.#isLine = isLine;
    this.el.classList.toggle("line", isLine);
    this.#words.replaceChildren(...(isLine ? [this.#title, this.#says] : [this.#says, this.#title, this.#trouble, this.#where, this.#inspect]));
    this.#box.replaceChildren(...(isLine ? [] : [this.#mark, this.#words, this.#acts]));
    this.el.replaceChildren(...(isLine ? [this.#mark, this.#words] : [this.#box]));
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

export class PermissionView implements ItemView {
  readonly el: HTMLElement;
  #card: PermissionCard;

  constructor(item: ItemOf<"permission">, { send }: ViewContext) {
    this.#card = new PermissionCard(send, { key: item.key });
    this.el = this.#card.el;
    this.update(item);
  }

  update(item: Item) {
    const { id, row, text } = item as ItemOf<"permission">;
    this.#card.update(row ?? { id, stage: "over", title: text, says: "", trouble: null, whereToAnswer: null, canReview: false, canDecline: false, targetArtifact: null });
  }
}

export class Permissions {
  readonly el = el("div", { class: "permissions", hidden: true });
  #send: ViewContext["send"];
  #cards = new Map<string, PermissionCard>();

  constructor(send: ViewContext["send"]) {
    this.#send = send;
  }

  update(rows: readonly PermissionRow[], news = false) {
    for (const [id, card] of this.#cards) {
      if (rows.some((row) => row.id === id)) continue;
      card.el.remove();
      this.#cards.delete(id);
    }
    rows.forEach((row, at) => {
      let card = this.#cards.get(row.id);
      const isNew = !card;
      card ??= new PermissionCard(this.#send);
      this.#cards.set(row.id, card);
      card.update(row);
      if (this.el.children[at] !== card.el) this.el.insertBefore(card.el, this.el.children[at] ?? null);
      if (isNew && news) arrive(card.el);
    });
    this.el.hidden = !rows.length;
  }
}
