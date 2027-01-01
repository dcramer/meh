import { el, icon, type IconName } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { open as opens } from "./motion.ts";
import type { Id, WaitingItem, WaitingKind, WaitLink, WaitTarget } from "./proto.ts";
import { waitingLine, waitingSummary, waitingTime, waitingTooltip } from "./formatters.ts";

const IS_OPEN = "waits";

const ICONS: Record<WaitingKind, IconName | "later"> = {
  pr: "git-pull-request",
  build: "run",
  timer: "wait",
  thread: "later",
  event: "zap",
};

function appendLinkedTitles(into: HTMLElement, links: readonly WaitLink[], send: ViewContext["send"]) {
  links.forEach((one, index) => {
    if (index > 0) into.append(index === links.length - 1 ? " and " : ", ");
    const btn = el("button", { class: "link", onclick: () => openTarget(one.target, send) }, one.label);
    into.append('"', btn, '"');
  });
}

function openTarget(target: WaitTarget, send: ViewContext["send"]) {
  if (target.is === "thread") send({ call: "openPanel", name: "thread", detail: target.thread });
  else send({ call: "openLink", url: target.url });
}

function cancelIds(ids: readonly Id[], button: HTMLButtonElement, send: ViewContext["send"]) {
  for (const wait of ids) send({ call: "cancelWait", wait });
  button.disabled = true;
  setTimeout(() => (button.disabled = false), 10_000);
}

export class Waits {
  readonly el = el("div", { class: "waits", hidden: true });
  #context: ViewContext;
  #items: readonly WaitingItem[] = [];
  #shown = "";
  #summaryText = el("span");
  #summaryButton: HTMLButtonElement;
  #cancelAll: HTMLButtonElement;
  #summary: HTMLElement;
  #drawer = el("ul", { class: "waits-drawer", label: "Waiting" });

  constructor(context: ViewContext) {
    this.#context = context;
    this.#summaryButton = el("button", { class: "act", onclick: () => this.#toggle() }, this.#summaryText, icon("opens"));
    this.#cancelAll = el("button", { class: "wait-act", onclick: () => this.#cancelEvery() }, "Cancel all");
    this.#summary = el("div", { class: "entry line waits-summary" }, el("span", { class: "mark" }, icon("later")), this.#summaryButton, this.#cancelAll);
  }

  update(items: readonly WaitingItem[]) {
    this.#items = items;
    if (items.length < 2) this.#context.opened.delete(IS_OPEN);
    const isOpen = this.#context.opened.has(IS_OPEN);
    const key = `${isOpen} ${JSON.stringify(items)}`;
    if (key === this.#shown) return;
    this.#shown = key;
    this.#draw();
  }

  #draw() {
    const items = this.#items;
    if (!items.length) {
      this.el.replaceChildren();
      this.el.hidden = true;
      return;
    }
    const now = Date.now();
    this.el.hidden = false;
    if (items.length === 1) {
      this.el.replaceChildren(this.#drawSingle(items[0]!, now));
      return;
    }
    const isOpen = this.#context.opened.has(IS_OPEN);
    this.#summaryText.textContent = waitingSummary(items.length);
    this.#summaryButton.setAttribute("aria-expanded", String(isOpen));
    const hasCancellable = items.some((item) => item.ids.length > 0);
    this.#cancelAll.hidden = !hasCancellable;
    this.#cancelAll.disabled = false;
    const children: HTMLElement[] = [this.#summary];
    if (isOpen) {
      this.#drawer.replaceChildren(...items.map((item) => this.#drawRow(item, now)));
      children.push(this.#drawer);
    } else {
      this.#drawer.replaceChildren();
    }
    this.el.replaceChildren(...children);
  }

  #drawSingle(item: WaitingItem, now: number): HTMLElement {
    const { before, link, after } = waitingLine(item, now);
    const body = el("div", {});
    if (item.links && item.links.length > 0) {
      body.append("Waiting for ");
      appendLinkedTitles(body, item.links, this.#context.send);
      const time = waitingTime(item, now);
      body.append(time ? `, ${time}.` : ".");
    } else if (link && item.target) {
      const target = item.target;
      const anchor = el("button", { class: "link", onclick: () => openTarget(target, this.#context.send) }, link);
      body.append(before, anchor, after);
    } else {
      body.append(before);
    }
    const parts: (HTMLElement | null)[] = [el("span", { class: "mark" }, icon("later")), body];
    if (item.ids.length > 0) {
      const cancel = el("button", {
        class: "wait-act",
        title: `Stop waiting for ${item.label}`,
        onclick: () => cancelIds(item.ids, cancel, this.#context.send),
      }, "Cancel");
      parts.push(cancel);
    }
    const tooltip = waitingTooltip(item, now);
    return el("div", { class: "entry line wait-single", ...(tooltip && { title: tooltip }) }, ...parts);
  }

  #drawRow(item: WaitingItem, now: number): HTMLElement {
    let label: HTMLElement;
    if (item.links && item.links.length > 0) {
      label = el("span", { class: "wait-label" });
      appendLinkedTitles(label, item.links, this.#context.send);
    } else if (item.target) {
      label = el("button", { class: "wait-label is-link", onclick: () => openTarget(item.target!, this.#context.send) }, item.label);
    } else {
      label = el("span", { class: "wait-label" }, item.label);
    }
    const time = waitingTime(item, now);
    const facts = el("span", { class: "wait-time" }, time);
    let cancel: HTMLElement;
    if (item.ids.length > 0) {
      const btn = el("button", {
        class: "wait-cancel",
        title: `Stop waiting for ${item.label}`,
        label: `Stop waiting for ${item.label}`,
        onclick: () => cancelIds(item.ids, btn, this.#context.send),
      }, icon("close"));
      cancel = btn;
    } else {
      cancel = el("span", { class: "wait-cancel-gap" });
    }
    const tooltip = waitingTooltip(item, now);
    return el("li", { class: `wait-row${item.target ? " has-link" : ""}`, ...(tooltip && { title: tooltip }) }, el("span", { class: "mark" }, icon(ICONS[item.kind])), label, facts, cancel);
  }

  #toggle() {
    const { opened, keep } = this.#context;
    const isOpening = !opened.has(IS_OPEN);
    keep(this.#summaryButton, () => {
      if (isOpening) opened.add(IS_OPEN);
      else opened.delete(IS_OPEN);
      this.#shown = "";
      this.#draw();
      if (isOpening && this.#drawer.isConnected) opens(this.#drawer);
    }, isOpening);
    this.#summaryButton.focus();
  }

  #cancelEvery() {
    const ids = this.#items.flatMap((item) => item.ids);
    if (!ids.length) return;
    cancelIds(ids, this.#cancelAll, this.#context.send);
  }
}
