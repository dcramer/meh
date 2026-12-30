import { el } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { arrive } from "./motion.ts";
import type { AutomationFindingRow } from "./proto.ts";
import { dot } from "./subthread-row.ts";
import { clockOn } from "./time.ts";

class AutomationFindingCard {
  readonly el: HTMLElement;
  #row: AutomationFindingRow | null = null;
  #shown = "";
  #mark = el("span", { class: "mark" });
  #name = el("span", { class: "automation-finding-name" });
  #time = el("span", { class: "automation-finding-time" });
  #summary = el("p", { class: "automation-finding-summary" });
  #open: HTMLButtonElement;
  #discuss: HTMLButtonElement;
  #dismiss: HTMLButtonElement;
  #secondary: HTMLButtonElement;
  #acts: HTMLElement;

  constructor(send: ViewContext["send"]) {
    this.#open = el(
      "button",
      {
        class: "button",
        onclick: () => {
          const thread = this.#row?.threadId;
          if (thread) send({ call: "openAutomationRun", runThread: thread });
        },
      },
      "Open run ›",
    );
    this.#discuss = el(
      "button",
      {
        class: "button quiet",
        onclick: () => {
          if (this.#row) send({ call: "discussAutomationFinding", run: this.#row.id });
        },
      },
      "Discuss",
    );
    this.#dismiss = el(
      "button",
      {
        class: "button quiet",
        onclick: () => {
          if (this.#row) send({ call: "dismissAutomationFinding", run: this.#row.id });
        },
      },
      "Dismiss",
    );
    this.#secondary = el(
      "button",
      {
        class: "button quiet",
        onclick: () => {
          const row = this.#row;
          if (!row) return;
          if (row.isPaused || row.isError) send({ call: "editAutomation", automation: row.automationId });
          else send({ call: "pauseAutomation", automation: row.automationId });
        },
      },
      "Pause",
    );
    this.#acts = el("div", { class: "automation-finding-acts" }, this.#open, this.#discuss, this.#dismiss, this.#secondary);
    const head = el("div", { class: "automation-finding-head" }, this.#name, this.#time);
    const body = el("div", { class: "automation-finding-body" }, head, this.#summary, this.#acts);
    const box = el("div", { class: "automation-finding" }, this.#mark, body);
    this.el = el("div", { class: "entry boxed" }, box);
    this.el.setAttribute("role", "group");
  }

  update(row: AutomationFindingRow) {
    const shown = JSON.stringify(row);
    if (shown === this.#shown) return;
    this.#shown = shown;
    this.#row = row;
    this.el.setAttribute("aria-label", `${row.automationName}: ${row.summary}`);
    this.#mark.replaceChildren(
      row.isError ? dot("dot is-failed", row.statusLabel) : dot("dot is-news", row.statusLabel),
    );
    this.#name.textContent = row.automationName;
    this.#time.textContent = row.atMs > 0 ? clockOn(row.atMs, Date.now()) : "";
    this.#summary.textContent = row.summary;
    this.#open.hidden = !row.threadId;
    this.#dismiss.hidden = !row.canDismiss;
    this.#secondary.hidden = !row.canManage;
    this.#secondary.textContent = row.isPaused || row.isError ? "Edit" : "Pause";
  }
}

export class AutomationFindings {
  readonly el = el("div", { class: "automation-findings", hidden: true });
  #send: ViewContext["send"];
  #cards = new Map<string, AutomationFindingCard>();

  constructor(send: ViewContext["send"]) {
    this.#send = send;
  }

  update(rows: readonly AutomationFindingRow[], news = false) {
    for (const [id, card] of this.#cards) {
      if (rows.some((row) => row.id === id)) continue;
      card.el.remove();
      this.#cards.delete(id);
    }
    rows.forEach((row, at) => {
      let card = this.#cards.get(row.id);
      const isNew = !card;
      card ??= new AutomationFindingCard(this.#send);
      this.#cards.set(row.id, card);
      card.update(row);
      if (this.el.children[at] !== card.el) this.el.insertBefore(card.el, this.el.children[at] ?? null);
      if (isNew && news) arrive(card.el);
    });
    this.el.hidden = !rows.length;
  }
}
