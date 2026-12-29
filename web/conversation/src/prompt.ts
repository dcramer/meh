import { QuestionCard } from "./prompt/question-card.ts";
import { SecretCard } from "./prompt/secret-card.ts";
import type { Panel } from "./cards/card.ts";
import { el, icon } from "./dom.ts";
import type { Ask } from "./items.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import type { Answering, Id } from "./proto.ts";
import type { Way } from "./scroll.ts";
import { asks } from "./formatters.ts";

export class Asking {
  readonly line: HTMLButtonElement;
  #send: Send;
  #panel: Panel;
  #changed: () => void;
  #card: QuestionCard | SecretCard | null = null;
  #said = el("span", { class: "asked" });
  #number: number | null = null;
  #going: Answering | null = null;

  constructor(send: Send, panel: Panel, goTo: () => void, changed: () => void) {
    this.#send = send;
    this.#panel = panel;
    this.#changed = changed;
    this.line = el("button", { class: "asking-line", hidden: true, onclick: goTo }, el("span", { class: "needs-you" }), this.#said, icon("down"));
  }

  get card(): QuestionCard | SecretCard | null {
    return this.#card;
  }

  get question(): QuestionCard | null {
    return this.#card instanceof QuestionCard ? this.#card : null;
  }

  get secret(): SecretCard | null {
    return this.#card instanceof SecretCard ? this.#card : null;
  }

  cardOf(asked: Ask, agent: string): QuestionCard | SecretCard {
    if (this.#card?.id === asked.id) return this.#card;
    const card = asked.is === "secret" ? new SecretCard(asked, agent, this.#send) : new QuestionCard(asked, agent, this.#send, this.#panel, this.#changed);
    this.#card = card;
    this.#said.replaceChildren(...(asked.is === "secret" ? [`${agent} needs `, el("code", {}, asked.name)] : drawSaid(asks(asked.question), () => {})));
    this.question?.choose(this.#number);
    this.sending(this.#going);
    this.#changed();
    return card;
  }

  update(asked: Ask | null, agent: string) {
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
    const choice = /^[1-9]$/.test(text) ? this.question?.choices[Number(text) - 1] : undefined;
    this.question?.answer(choice ?? text, text);
  }

  sending(going: Answering | null) {
    this.#going = going;
    const { question } = this;
    question?.sending(going?.question === question.id ? going : null);
  }

  choose(number: number | null): HTMLElement | null {
    this.#number = number;
    return this.question?.choose(number) ?? null;
  }

  secretTold(request: Id, error: string | null) {
    if (this.secret?.id === request) this.secret.told(error);
  }
}
