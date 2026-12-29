import { drawCard } from "./cards/card.ts";
import { el, icon } from "./dom.ts";
import { drawFiles, filePictures } from "./files.ts";
import { Tiles } from "./gallery.ts";
import { type ItemView, type ViewContext, drawSender, row } from "./item-view.ts";
import { type Item, type ItemOf, type Picture, type Placed, answersOf, isFile, isPending, isPicture, textsOf } from "./items.ts";
import { MarkdownView, drawSaid } from "./markdown-view.ts";
import { Stamp } from "./message-meta.ts";
import { fully } from "./time.ts";
import { asks, setsGoal, withoutCommand } from "./formatters.ts";

const SHORT = { chars: 300, lines: 6 };
const HIDES_AT_LEAST = { yours: 2, theirs: 60 };
const NOT_WORDS = ".md > :not(p, ul, ol, blockquote, h2, h3, h4, h5, h6)";

const views = new WeakMap<Element, MessageView>();

export const messageAt = (node: Element | null) => views.get(node?.closest(".entry") ?? document.body) ?? null;

export function messageNear(node: Element | null): MessageView | null {
  const inTurn = [...(node?.closest(".turn")?.querySelectorAll(".entry") ?? [])];
  return messageAt(node) ?? inTurn.map(messageAt).findLast((message) => message?.said) ?? null;
}

export class MessageView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #key: string;
  #what: HTMLElement;
  #words = el("div", { class: "words" });
  #goal: HTMLElement | null = null;
  #stamp: Stamp | null = null;
  #texts: MarkdownView[] = [];
  #rest: Tiles | null = null;
  #drawn = 0;
  #said = "";
  #when = "";
  #whose: "yours" | "theirs" | "agents";
  #more: HTMLElement | null = null;

  constructor(item: ItemOf<"message" | "said" | "reply">, context: ViewContext) {
    this.#context = context;
    this.#key = item.key;
    this.#whose = item.is !== "message" ? "agents" : item.from === "you" ? "yours" : "theirs";
    const answers = answersOf(item);
    if (this.#whose === "theirs") this.#stamp = new Stamp(context.send);
    const from = this.#stamp && item.is === "message" && el("div", { class: "from" }, el("span", { class: "mark" }, icon("heard")), el("span", {}, ...drawSender(item.sender, context.send)), this.#stamp.el);
    this.el = row(item, from ?? false, answers !== null && this.#asked(answers.question), this.#words);
    this.el.classList.add({ yours: "you", theirs: "theirs", agents: "agent" }[this.#whose]);
    this.el.classList.toggle("task", item.is === "message" && !!item.isTask);
    this.#what = this.el.querySelector<HTMLElement>(".what")!;
    views.set(this.el, this);
    this.update(item);
  }

  get said(): string {
    return this.#said;
  }

  get when(): string {
    return this.#when;
  }

  #isGoal(is: boolean) {
    if (is === (this.#goal !== null)) return;
    this.#goal?.remove();
    this.#goal = is ? el("p", { class: "sets-goal" }, icon("goal"), "Goal") : null;
    if (this.#goal) this.#words.before(this.#goal);
  }

  update(item: Item) {
    const { content, ...what } = item as ItemOf<"message" | "said" | "reply">;
    const all = textsOf(content);
    const isGoal = this.#whose === "yours" && !answersOf(item) && setsGoal(all[0] ?? "");
    const texts = isGoal ? all.map((text, i) => (i ? text : withoutCommand(text))) : all;
    this.#isGoal(isGoal);
    this.el.hidden = isPending(item);
    this.#said = this.el.hidden ? "" : texts.join("\n\n");
    this.#stamp?.show(what.at, this.#said);
    const plain = what.is === "message" && what.from === "you";
    const linkFiles = this.#whose !== "theirs";
    const { opened, keep } = this.#context;
    texts.forEach((text, i) => {
      let view = this.#texts[i];
      if (!view) {
        view = this.#texts[i] = new MarkdownView(this.#context.send, { plain, linkFiles }, { key: `${this.#key} ${i}`, opened, keep });
        this.#words.append(view.el);
      }
      if (!this.el.hidden) view.update(text, what.is === "said" && what.live);
    });
    const device = this.#context.names.devices[answersOf(item)?.device ?? ""];
    this.#when = device ? `${fully(what.at)}, from ${device}` : fully(what.at);
    this.#attach(content.filter(({ block }) => block.type !== "text"));
  }

  #attach(content: Placed[]) {
    if (this.#drawn === content.length) return;
    this.#drawn = content.length;
    const what = this.#what;
    const pictures = content.filter(({ block }) => isPicture(block)).map((placed) => ({ ...placed, key: String(placed.ref.index), by: "" }));
    const files = content.map(({ block }) => block).filter(isFile);
    const linked = filePictures(files);
    if (pictures.length) {
      const look = linked.length
        ? (here: Picture[], at: number, from: HTMLElement) => this.#context.look([...here, ...linked], at, from)
        : this.#context.look;
      this.#rest = new Tiles({ ...this.#context, look });
      this.#rest.update(pictures);
      what.append(this.#rest.el, this.#rest.line);
    }
    for (const { block, ref } of content) if (!isPicture(block) && !isFile(block)) what.append(drawCard(block, ref, [], this.#context));
    if (files.length) {
      const look = (pics: Picture[], at: number, from: HTMLElement) => {
        const inline = this.#rest?.here ?? [];
        this.#context.look([...inline, ...pics], inline.length + at, from);
      };
      what.append(drawFiles(files, { send: this.#context.send, look, hasPanel: this.#context.hasPanel }));
    }
  }

  placed() {
    this.#cut();
    this.fit();
  }

  showWhole() {
    this.#context.opened.add(`whole ${this.#key}`);
    this.#words.classList.remove("cut");
    this.#words.style.maxHeight = "";
    this.#more?.remove();
  }

  fit() {
    if (this.#whose !== "yours") return;
    this.#narrow();
    if (this.#words.classList.contains("cut")) this.#endBetweenLines();
  }

  #narrow() {
    const what = this.#what;
    what.style.width = "";
    if (this.#rest || what.querySelector(":scope > .card, :scope > .files, .md > :not(p)")) return;
    const range = document.createRange();
    const { left, right } = this.#words.getBoundingClientRect();
    const room = what.clientWidth - this.#words.clientWidth;
    const widths = [...what.querySelectorAll("p")].flatMap((line) => {
      range.selectNodeContents(line);
      return [...range.getClientRects()].map((part) => (line.dir === "rtl" ? right - part.left : part.right - left));
    });
    const width = Math.ceil(Math.max(...widths, 0)) + room;
    if (width < what.clientWidth) what.style.width = `${width}px`;
  }

  #asked(question: string): HTMLElement {
    const { opened, keep, send } = this.#context;
    const key = `question ${this.#key}`;
    const short = asks(question);
    const node = el("blockquote", { class: "asked" });
    const showAll = () => {
      const whole = new MarkdownView(send);
      whole.update(question);
      node.replaceChildren(whole.el);
    };
    if (opened.has(key)) showAll();
    else {
      const more = el("button", { class: "link", onclick: () => {
        keep(node, () => {
          opened.add(key);
          showAll();
          this.fit();
        });
      } }, "Show all");
      node.append(el("p", {}, ...drawSaid(short, send), ...(short.length < question.trim().length ? [" ", more] : [])));
    }
    return node;
  }

  #endBetweenLines() {
    const words = this.#words;
    words.style.maxHeight = "";
    const { top, bottom } = words.getBoundingClientRect();
    const range = document.createRange();
    const lines = [...words.querySelectorAll("p, pre")].flatMap((block) => {
      range.selectNodeContents(block);
      return [...range.getClientRects()];
    });
    const halfIn = Math.min(...lines.filter((line) => line.top < bottom && line.bottom > bottom).map((line) => line.top));
    const last = Math.max(...lines.filter((line) => line.bottom <= halfIn + 1).map((line) => line.bottom));
    if (halfIn < Infinity && last > top) words.style.maxHeight = `${(last + halfIn) / 2 - top}px`;
  }

  #endBeforeWhatDoesntFit() {
    const { bottom } = this.#words.getBoundingClientRect();
    const isHalfIn = (block: Element) => block.previousElementSibling !== null && block.getBoundingClientRect().bottom > bottom;
    [...this.#words.querySelectorAll(NOT_WORDS)].find(isHalfIn)?.classList.add("past");
  }

  #cut() {
    const { opened, keep } = this.#context;
    const key = `whole ${this.#key}`;
    if (this.#whose === "agents" || opened.has(key)) return;
    if (this.#said.length < SHORT.chars && this.#said.split("\n").length <= SHORT.lines) return;
    this.#words.classList.add("cut");
    if (this.#words.scrollHeight < this.#words.clientHeight + HIDES_AT_LEAST[this.#whose]) return this.#words.classList.remove("cut");
    if (this.#whose === "theirs") this.#endBeforeWhatDoesntFit();
    this.#more = el("button", { class: "link", onclick: () => keep(this.#words, () => this.showWhole()) }, "Show all");
    this.#words.after(this.#more);
  }
}
