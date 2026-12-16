import { el, setIcon } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts, row } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";
import { MarkdownView, type Send, drawSaid } from "./markdown-view.ts";
import { arrive } from "./motion.ts";
import type { Id } from "./proto.ts";
import { looksSecret } from "./secret.ts";
import * as words from "./words.ts";

export class QuestionView implements ItemView {
  readonly el: HTMLElement;
  card: QuestionCard | null = null;
  #context: ViewContext;

  constructor(item: ItemOf<"question">, context: ViewContext) {
    this.#context = context;
    this.el = el("div", { key: item.key });
    this.update(item);
  }

  get open(): boolean {
    return this.card !== null;
  }

  update(item: Item) {
    const asked = item as ItemOf<"question">;
    const { agent, names, send } = this.#context;
    const { answer } = asked;
    if (answer === "open") {
      if (this.card) return this.card.rename(agent);
      this.card = new QuestionCard(asked, agent, send);
      return this.el.replaceChildren(row(asked, this.card.el));
    }
    const mark = el("span", { class: "mark" });
    setIcon(mark, answer !== "dropped" ? "done" : "note");
    const line = el("div", { class: "entry line" }, mark, el("div", {}, ...drawParts(words.answered({ ...asked, answer }, agent, names, Date.now()), send)));
    this.el.replaceChildren(line);
    if (this.card) arrive(line);
    this.card = null;
  }
}

const ANSWER_MS = 10_000;

export class QuestionCard {
  readonly el: HTMLElement;
  readonly choices: string[];
  #id: Id;
  #send: Send;
  #options: HTMLElement;
  #hint = el("p", { class: "hint" });
  #warning = el("div", { class: "warning", hidden: true });
  #usual: string;
  #pick = el("span", { class: "pick" });

  constructor(entry: ItemOf<"question">, agent: string, send: Send) {
    this.#id = entry.id;
    this.#send = send;
    this.choices = entry.choices;
    this.#usual = hint(entry.choices.length);
    this.#hint.textContent = this.#usual;

    const question = new MarkdownView(send);
    question.update(entry.question);
    this.#options = el("div", { class: "options" }, ...entry.choices.map((choice, i) =>
      el(
        "button",
        { class: "option", onclick: () => this.answer(choice) },
        i < 9 ? el("kbd", {}, String(i + 1)) : el("span"),
        el("span", {}, ...drawSaid(choice, () => {})),
        i === entry.pick && this.#pick,
      ),
    ));
    this.el = el(
      "div",
      { class: "question" },
      el("div", { class: "asks" }, el("span", { class: "needs-you" }), question.el),
      entry.choices.length > 0 && this.#options,
      this.#hint,
      this.#warning,
    );
    this.el.setAttribute("role", "group");
    this.rename(agent);
  }

  rename(agent: string) {
    this.el.setAttribute("aria-label", `${agent} needs you`);
    this.#pick.textContent = `${agent}'s pick`;
  }

  answer(text: string) {
    if (!text.trim() || this.#sending) return;
    if (!looksSecret(text)) return this.#go(text);
    this.#warning.replaceChildren(
      el("p", {}, "That looks like a password or a key. The agent would see it, and it would stay in this thread."),
      el("button", { class: "button", onclick: () => this.#go(text) }, "Send it anyway"),
      el("button", { class: "button main", onclick: () => this.#warned(false) }, "Don't send it"),
    );
    this.#warned(true);
    this.#warning.querySelector<HTMLButtonElement>(".main")!.focus();
  }

  get #sending() {
    return this.el.classList.contains("sending");
  }

  #warned(on: boolean) {
    this.#warning.hidden = !on;
    this.#hint.hidden = on;
  }

  #go(text: string) {
    this.#warned(false);
    this.#busy(true);
    this.#send({ call: "answer", question: this.#id, text });
    setTimeout(() => {
      if (this.el.isConnected) this.#busy(false);
    }, ANSWER_MS);
  }

  #busy(on: boolean) {
    this.el.classList.toggle("sending", on);
    for (const option of this.#options.querySelectorAll("button")) option.disabled = on;
    this.#hint.textContent = on ? "Sending your answer." : this.#usual;
  }
}

function hint(choices: number): string {
  if (choices === 0) return "Reply in your own words below.";
  const keys = Math.min(choices, 9);
  const which = keys === 1 ? "1" : `1 ${keys === 2 ? "or" : "to"} ${keys}`;
  return `Press ${which}, or reply in your own words below.`;
}
