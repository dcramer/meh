import { el, setIcon } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";
import { MarkdownView, type Send, drawSaid } from "./markdown-view.ts";
import type { Id } from "./proto.ts";
import { looksSecret } from "./secret.ts";
import * as words from "./words.ts";

export class AnsweredView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;

  constructor(item: ItemOf<"question">, context: ViewContext) {
    this.#context = context;
    this.el = el("div", { class: "entry line", key: item.key });
    this.update(item);
  }

  update(item: Item) {
    const asked = item as ItemOf<"question">;
    const { answer } = asked;
    if (answer === "open") return;
    const { agent, names, send } = this.#context;
    const mark = el("span", { class: "mark" });
    setIcon(mark, answer !== "dropped" ? "done" : "note");
    this.el.replaceChildren(mark, el("div", {}, ...drawParts(words.answered({ ...asked, answer }, agent, names, Date.now()), send)));
  }
}

const ANSWER_MS = 10_000;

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
  #sent = el("p", { class: "hint", hidden: true }, "Sending your answer.");
  #warning = el("div", { class: "warning", hidden: true });

  constructor(asked: ItemOf<"question">, agent: string, send: Send, changed: () => void) {
    this.id = asked.id;
    this.#send = send;
    this.#changed = changed;
    this.choices = asked.choices;
    this.#pick = asked.pick;

    const question = new MarkdownView(send);
    question.update(asked.question);
    this.#options = asked.choices.map((choice, i) => {
      const about = el("span", { class: "pick" });
      const button = el(
        "button",
        { class: "option", onclick: () => this.answer(choice) },
        i < 9 ? el("kbd", {}, String(i + 1)) : el("span"),
        el("span", {}, ...drawSaid(choice, () => {})),
        about,
      );
      return { button, about };
    });
    this.el = el(
      "div",
      { class: "question" },
      el(
        "div",
        { class: "asking" },
        el("div", { class: "asks" }, el("span", { class: "needs-you" }), question.el),
        this.#options.length > 0 && el("div", { class: "options" }, ...this.#options.map(({ button }) => button)),
      ),
      this.#sent,
      this.#warning,
    );
    this.el.setAttribute("role", "group");
    this.rename(agent);
  }

  get isWarning(): boolean {
    return !this.#warning.hidden;
  }

  rename(agent: string) {
    if (agent === this.#agent) return;
    this.#agent = agent;
    this.el.setAttribute("aria-label", `${agent} needs you`);
    if (!this.#sending) this.#label(null);
  }

  answer(text: string) {
    if (!text.trim() || this.#sending) return;
    if (!looksSecret(text)) return this.#go(text);
    this.#warning.replaceChildren(
      el("p", {}, "That looks like a password or a key. The agent would see it, and it would stay in this thread."),
      el("button", { class: "button", onclick: () => this.#go(text) }, "Send it anyway"),
      el("button", { class: "button main", onclick: () => this.dontSend() }, "Don't send it"),
    );
    this.#warned(true);
    this.#warning.querySelector<HTMLButtonElement>(".main")!.focus();
  }

  dontSend() {
    this.#warned(false);
  }

  choose(number: number | null): boolean {
    this.#chosen = number !== null && number <= this.choices.length ? number - 1 : -1;
    if (!this.#sending) this.#label(null);
    return this.#chosen >= 0;
  }

  get #sending() {
    return this.el.classList.contains("sending");
  }

  #warned(on: boolean) {
    this.#warning.hidden = !on;
    this.#changed();
  }

  #go(text: string) {
    this.#warned(false);
    this.#busy(text);
    this.#send({ call: "answer", question: this.id, text });
    setTimeout(() => {
      if (this.el.isConnected) this.#busy(null);
    }, ANSWER_MS);
  }

  #busy(text: string | null) {
    this.el.classList.toggle("sending", text !== null);
    for (const { button } of this.#options) button.disabled = text !== null;
    this.#label(text);
  }

  #label(sending: string | null) {
    const sent = sending === null ? -1 : this.choices.indexOf(sending);
    this.#sent.hidden = sending === null || sent >= 0;
    for (const [i, { button, about }] of this.#options.entries()) {
      const chosen = sending === null && i === this.#chosen;
      button.classList.toggle("chosen", chosen);
      about.textContent = i === sent ? "Sending your answer." : chosen ? "Enter sends this" : i === this.#pick ? `${this.#agent}'s pick` : "";
    }
  }
}
