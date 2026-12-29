import { type Panel, nameOf, openingIcon } from "../cards/card.ts";
import { el, icon, iconButton, isNewTab } from "../dom.ts";
import { standOut } from "../lead-paragraph.ts";
import type { ItemOf } from "../items.ts";
import { MarkdownView, type Send, drawSaid } from "../markdown-view.ts";
import type { Answering, Id } from "../proto.ts";
import { looksSecret } from "../secret.ts";

export class QuestionCard {
  readonly el: HTMLElement;
  readonly id: Id;
  readonly choices: string[];
  #send: Send;
  #changed: () => void;
  #pick: number | null;
  #chosen = -1;
  #agent = "";
  #options: { button: HTMLButtonElement; about: HTMLElement }[];
  #sent = el("p", { class: "hint", hidden: true });
  #dismiss = iconButton("close", "Dismiss", () => this.#send({ call: "dismissQuestion", question: this.id }));
  readonly warning = el("div", { class: "warning", hidden: true });

  constructor(asked: ItemOf<"question">, agent: string, send: Send, panel: Panel, changed: () => void) {
    this.id = asked.id;
    this.#send = send;
    this.#changed = changed;
    this.choices = asked.choices;
    this.#pick = asked.pick;
    const { page } = asked;

    const question = new MarkdownView(send);
    question.update(asked.question);
    standOut(question.el);
    this.#options = asked.choices.map((choice, i) => {
      const about = el("span", { class: "pick" });
      const button = el(
        "button",
        { class: "option", onclick: () => this.answer(choice) },
        i < 9 ? el("kbd", {}, String(i + 1)) : el("span"),
        el("span", {}, ...drawSaid(choice, () => {}), el("span", { class: "apart" }, " "), about),
      );
      return { button, about };
    });
    this.el = el(
      "div",
      { class: "question" },
      el(
        "div",
        { class: "asking" },
        el("div", { class: "asks" }, el("span", { class: "needs-you" }), question.el, this.#dismiss),
        page && el("button", { class: "asks-about", label: `Open ${nameOf(page.block)}`, onclick: (event) => panel.openWhole(page.ref, panel.hasPanel && isNewTab(event)) }, el("span", {}, nameOf(page.block)), icon(openingIcon(panel))),
        this.#options.length > 0 && el("div", { class: "options" }, ...this.#options.map(({ button }) => button)),
      ),
      this.#sent,
      this.warning,
    );
    this.el.setAttribute("role", "group");
    this.rename(agent);
  }

  get isWarning(): boolean {
    return !this.warning.hidden;
  }

  rename(agent: string) {
    if (agent === this.#agent) return;
    this.#agent = agent;
    this.el.setAttribute("aria-label", `${agent} needs you`);
    if (!this.#sending) this.#label(null);
  }

  answer(text: string, typed?: string) {
    if (!text.trim() || this.#sending) return;
    if (!looksSecret(text)) return this.#go(text, typed);
    this.warning.replaceChildren(
      el("p", {}, "That looks like a password or a key. The agent would see it, and it would stay in this thread."),
      el("button", { class: "button", onclick: () => this.#go(text, typed) }, "Send it anyway"),
      el("button", { class: "button main", onclick: () => this.dontSend() }, "Don't send it"),
    );
    this.#warned(true);
    this.warning.querySelector<HTMLButtonElement>(".main")!.focus({ preventScroll: true });
  }

  dontSend() {
    this.#warned(false);
  }

  choose(number: number | null): HTMLElement | null {
    this.#chosen = number !== null && number <= this.choices.length ? number - 1 : -1;
    if (!this.#sending) this.#label(null);
    return this.#options[this.#chosen]?.button ?? null;
  }

  get #sending() {
    return this.el.classList.contains("sending");
  }

  #warned(on: boolean) {
    this.warning.hidden = !on;
    this.#changed();
  }

  #go(text: string, typed?: string) {
    this.#warned(false);
    this.#send({ call: "answer", question: this.id, text, typed });
  }

  sending(answer: Answering | null) {
    this.el.classList.toggle("sending", answer !== null);
    for (const button of [this.#dismiss, ...this.#options.map(({ button }) => button)]) button.disabled = answer !== null;
    this.#label(answer);
  }

  #label(sending: Answering | null) {
    const sent = sending === null ? -1 : this.choices.indexOf(sending.text);
    const goes = sending?.waits ? `${sending.waits}.` : "Sending your answer.";
    this.#sent.textContent = goes;
    this.#sent.hidden = sending === null || sent >= 0;
    for (const [i, { button, about }] of this.#options.entries()) {
      const chosen = sending === null && i === this.#chosen;
      button.classList.toggle("chosen", chosen);
      about.textContent = i === sent ? goes : chosen ? "Enter sends this" : i === this.#pick ? `${this.#agent}'s pick` : "";
    }
  }
}
