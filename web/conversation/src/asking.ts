import { QuestionCard } from "./asking/card.ts";
import type { Panel } from "./cards.ts";
import { el, icon } from "./dom.ts";
import type { ItemOf } from "./items.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import type { Answering } from "./proto.ts";
import type { Way } from "./scroll.ts";
import { asks } from "./words.ts";

export class Asking {
  readonly line: HTMLButtonElement;
  #send: Send;
  #panel: Panel;
  #changed: () => void;
  #card: QuestionCard | null = null;
  #said = el("span", { class: "asked" });
  #number: number | null = null;
  #going: Answering | null = null;

  constructor(send: Send, panel: Panel, goTo: () => void, changed: () => void) {
    this.#send = send;
    this.#panel = panel;
    this.#changed = changed;
    this.line = el("button", { class: "asking-line", hidden: true, onclick: goTo }, el("span", { class: "needs-you" }), this.#said, icon("down"));
  }

  get card(): QuestionCard | null {
    return this.#card;
  }

  cardOf(asked: ItemOf<"question">, agent: string): QuestionCard {
    if (this.#card?.id === asked.id) return this.#card;
    const card = new QuestionCard(asked, agent, this.#send, this.#panel, this.#changed);
    this.#card = card;
    this.#said.replaceChildren(...drawSaid(asks(asked.question), () => {}));
    card.choose(this.#number);
    this.sending(this.#going);
    this.#changed();
    return card;
  }

  update(asked: ItemOf<"question"> | null, agent: string) {
    if (asked) return this.cardOf(asked, agent).rename(agent);
    if (!this.#card) return;
    this.#card = null;
    this.#changed();
  }

  point(way: Way | null) {
    this.line.hidden = way === null;
    this.line.classList.toggle("up", way === "up");
  }

  answer(text: string) {
    const choice = /^[1-9]$/.test(text) ? this.#card?.choices[Number(text) - 1] : undefined;
    this.#card?.answer(choice ?? text, text);
  }

  sending(going: Answering | null) {
    this.#going = going;
    this.#card?.sending(going?.question === this.#card.id ? going : null);
  }

  choose(number: number | null): HTMLElement | null {
    this.#number = number;
    return this.#card?.choose(number) ?? null;
  }
}
