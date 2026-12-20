import { el, icon } from "./dom.ts";
import type { ItemOf, Placed } from "./items.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import { arrive, slide } from "./motion.ts";
import type { Id } from "./proto.ts";
import { QuestionCard } from "./question.ts";
import { count } from "./time.ts";
import { asks } from "./words.ts";

export class Dock {
  #sheet = el("div", { class: "dock-sheet" });
  readonly el = el("section", { class: "dock", hidden: true }, this.#sheet);
  #above: HTMLElement[];
  #send: Send;
  #open: (page: Placed) => void;
  #resized: (full: number, seen: number) => void;
  #changed: () => void;
  #card: QuestionCard | null = null;
  #said = el("span", { class: "asked" });
  #choices = el("span", { class: "many" });
  #line = el("button", { class: "dock-line", onclick: () => this.#hold(true) }, el("span", { class: "needs-you" }), this.#said, this.#choices, icon("opens"));
  #fold = el("button", { class: "dock-fold", title: "Fold the question", onclick: () => this.#hold(false) }, icon("opens"));
  #following = true;
  #isOverPage = false;
  #held = false;
  #number: number | null = null;
  #going: { question: Id; text: string } | null = null;
  #sizes = new ResizeObserver(() => this.#measure());

  constructor(above: HTMLElement[], send: Send, open: (page: Placed) => void, resized: (full: number, seen: number) => void, changed: () => void) {
    this.#above = above;
    this.#send = send;
    this.#open = open;
    this.#resized = resized;
    this.#changed = changed;
    this.#sizes.observe(this.el);
  }

  get isOpen(): boolean {
    return this.#card !== null;
  }

  get isWarning(): boolean {
    return this.#card?.isWarning ?? false;
  }

  dontSend() {
    this.#card?.dontSend();
  }

  update(asked: ItemOf<"question"> | null, agent: string, news: boolean) {
    if (asked && this.#card?.id === asked.id) return this.#card.rename(agent);
    if (!asked && !this.#card) return;
    if (this.#card) this.#sizes.unobserve(this.#card.el);
    this.#held = false;
    this.#card = asked && new QuestionCard(asked, agent, this.#send, this.#open, () => this.#show());
    if (asked && this.#card) {
      this.#said.replaceChildren(...drawSaid(asks(asked.question), () => {}));
      this.#choices.textContent = asked.choices.length ? count(asked.choices.length, "choice") : "";
      this.#sheet.replaceChildren(this.#line, this.#card.el, this.#fold);
      this.#sizes.observe(this.#card.el);
      this.choose(this.#number);
      this.sending(this.#going);
      if (news) arrive(this.#card.el);
    } else this.#sheet.replaceChildren();
    this.#place();
  }

  follow(following: boolean) {
    if (following) this.#held = false;
    this.#following = following;
    this.#show();
  }

  overPage(on: boolean) {
    this.#isOverPage = on;
    this.#held = false;
    this.#show();
  }

  answer(text: string) {
    const choice = /^[1-9]$/.test(text) ? this.#card?.choices[Number(text) - 1] : undefined;
    this.#card?.answer(choice ?? text, text);
  }

  sending(going: { question: Id; text: string } | null) {
    this.#going = going;
    this.#card?.sending(going?.question === this.#card.id ? going.text : null);
  }

  choose(number: number | null) {
    this.#number = number;
    if (this.#card?.choose(number)) this.#hold(true);
  }

  get #canFold(): boolean {
    return !this.#following || this.#isOverPage;
  }

  get #isFolded(): boolean {
    return this.#canFold && !this.#held && !this.isWarning;
  }

  #hold(on: boolean) {
    this.#held = on;
    this.#show();
  }

  #show() {
    if (this.#isFolded === this.el.classList.contains("folded")) this.#place();
    else slide([this.#sheet, ...this.#above], () => this.#place());
  }

  #place() {
    this.el.hidden = !this.#card;
    this.el.classList.toggle("folded", this.#isFolded);
    this.#line.hidden = !this.#isFolded;
    this.#fold.hidden = this.#isFolded || !this.#canFold;
    this.#measure();
    this.#changed();
  }

  #measure() {
    this.#resized(this.#card?.el.offsetHeight ?? 0, this.#card ? this.el.offsetHeight : 0);
  }
}
