import { drawCard } from "./cards/card.ts";
import { el, icon } from "./dom.ts";
import { drawFiles, filePictures } from "./files.ts";
import { Tiles, src as pictureSrc } from "./gallery.ts";
import { type ItemView, type ViewContext, drawArtifact, drawSender, row } from "./item-view.ts";
import { type Item, type ItemOf, type Picture, type Placed, answersOf, isFile, isPending, isPicture, textsOf } from "./items.ts";
import type { Id, ReplyTo } from "./proto.ts";
import { MarkdownView, drawSaid } from "./markdown-view.ts";
import { Stamp } from "./message-meta.ts";
import { showsPart } from "./step-output.ts";
import {
  messageReplyTo,
  parseArtifactRef,
  replyHighlightWords,
  replyOpening,
  replySelection,
  replySnippet,
  replySummaryText,
} from "./replies/targets.ts";
import { fully } from "./time.ts";
import { asks, setsGoal, withoutCommand } from "./formatters.ts";

export { messageReplyTo, replyHighlightWords, replyOpening, replySelection, replySnippet, replySummaryText };

const SHORT = { chars: 300, lines: 6 };
const HIDES_AT_LEAST = { yours: 2, theirs: 60 };
const NOT_WORDS = ".md > :not(p, ul, ol, blockquote, h2, h3, h4, h5, h6)";

function replyFileLineSuffix(path: string, part: ReplyTo["part"]): string {
  if (!part || /\.(?:md|markdown|mdx)$/i.test(path)) return "";
  if (part.is === "lines" && part.from > 0) {
    return part.to > part.from ? `${part.from}-${part.to}` : String(part.from);
  }
  if (part.is === "selection" && part.from && part.from > 0) {
    return part.to && part.to > part.from ? `${part.from}-${part.to}` : String(part.from);
  }
  if (part.is === "prose" && part.line && part.line > 0) {
    return String(part.line);
  }
  return "";
}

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
  #messageId: Id | undefined;
  #seq = 0;
  #quote: HTMLButtonElement | null = null;
  #quoteKey = "";

  constructor(item: ItemOf<"message" | "said" | "reply">, context: ViewContext) {
    this.#context = context;
    this.#key = item.key;
    this.#whose = item.is !== "message" ? "agents" : item.from === "you" ? "yours" : "theirs";
    const answers = answersOf(item);
    if (this.#whose === "theirs") this.#stamp = new Stamp(context.send);
    const from = this.#stamp && item.is === "message" && (
      item.artifact
        ? el("div", { class: "from" }, el("span", { class: "mark" }, icon("artifact")), el("span", {}, ...drawArtifact(item.artifact, context.send)), this.#stamp.el)
        : el("div", { class: "from" }, el("span", { class: "mark" }, icon("heard")), el("span", {}, ...drawSender(item.sender, context.send)), this.#stamp.el)
    );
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

  replyTarget(selectedText?: string): ReplyTo | null {
    if (!this.#messageId || this.#seq <= 0 || !this.#said) return null;
    const selected = selectedText?.trim();
    if (selected) return messageReplyTo(this.#messageId, this.#seq, replySelection(selected), true);
    return messageReplyTo(this.#messageId, this.#seq, replyOpening(this.#said), false);
  }

  #renderReplyQuote(replyTo: ReplyTo | undefined, snapshotBlock: Placed | undefined) {
    if (this.#whose !== "yours" || !replyTo) {
      this.#quote?.remove();
      this.#quote = null;
      this.#quoteKey = "";
      return;
    }
    const thumbUrl = snapshotBlock ? pictureSrc({ ...snapshotBlock, key: "snapshot", by: "" }) : "";
    const key = JSON.stringify([replyTo, thumbUrl]);
    if (key === this.#quoteKey && this.#quote) return;
    this.#quoteKey = key;
    const snippet = replySummaryText(replyTo);
    if (!snippet) {
      this.#quote?.remove();
      this.#quote = null;
      return;
    }
    const title =
      replyTo.to.is === "message"
        ? "Jump to message"
        : replyTo.to.is === "block" || replyTo.to.is === "file" || replyTo.to.is === "artifact"
          ? `Open ${snippet}`
          : snippet;
    const thumb = thumbUrl ? el("img", { class: "reply-thumb" }) : null;
    if (thumb) {
      thumb.src = thumbUrl;
      thumb.alt = "";
    }
    const button = el(
      "button",
      {
        class: "reply-quote",
        title,
        label: `Replying to: ${snippet}`,
        onclick: () => {
          if (replyTo.to.is === "message" && replyTo.to.seq > 0) {
            this.#context.jumpTo(replyTo.to.seq, replyHighlightWords(replyTo));
          } else if (replyTo.to.is === "block") {
            const ref = parseArtifactRef(replyTo.to.at);
            if (ref) this.#context.openWhole(ref, true);
          } else if (replyTo.to.is === "file" && replyTo.to.path) {
            const line = replyFileLineSuffix(replyTo.to.path, replyTo.part);
            this.#context.send({
              call: "openPanel",
              name: "file",
              detail: line ? `${replyTo.to.path}:${line}` : replyTo.to.path,
              ...(this.#context.hasPanel && { inTab: true }),
            });
          } else if (replyTo.to.is === "artifact" && replyTo.to.id) {
            this.#context.send({
              call: "openPanel",
              name: "artifact",
              detail: replyTo.to.id,
              ...(this.#context.hasPanel && { inTab: true }),
            });
          }
        },
      },
      thumb,
      el("span", {}, snippet),
    );
    if (this.#quote) this.#quote.replaceWith(button);
    else this.#what.before(button);
    this.#quote = button;
  }

  #isGoal(is: boolean) {
    if (is === (this.#goal !== null)) return;
    this.#goal?.remove();
    this.#goal = is ? el("p", { class: "sets-goal" }, icon("goal"), "Goal") : null;
    if (this.#goal) this.#words.before(this.#goal);
  }

  update(item: Item) {
    const { content, ...what } = item as ItemOf<"message" | "said" | "reply">;
    this.#messageId = what.messageId;
    this.#seq = what.seq;
    const all = textsOf(content);
    const isGoal = this.#whose === "yours" && !answersOf(item) && setsGoal(all[0] ?? "");
    const texts = isGoal ? all.map((text, i) => (i ? text : withoutCommand(text))) : all;
    const replyTo = what.is === "message" ? what.replyTo : undefined;
    const hasVerifiedSnapshot =
      this.#whose === "yours" && !!replyTo?.has_snapshot && content[0]?.block.type === "image";
    const snapshotBlock = hasVerifiedSnapshot ? content[0] : undefined;
    const visibleContent = hasVerifiedSnapshot ? content.slice(1) : content;
    this.#isGoal(isGoal);
    this.#renderReplyQuote(replyTo, snapshotBlock);
    this.el.hidden = isPending(item);
    this.#said = this.el.hidden ? "" : texts.join("\n\n");
    const onReply = this.replyTarget() ? () => {
      const target = this.replyTarget();
      if (target) this.#context.send({ call: "replyTo", replyTo: target });
    } : undefined;
    this.#stamp?.show(what.at, this.#said, onReply);
    const plain = what.is === "message" && what.from === "you";
    const linkFiles = this.#whose !== "theirs";
    const { opened, keep } = this.#context;
    texts.forEach((text, i) => {
      let view = this.#texts[i];
      if (!view) {
        view = this.#texts[i] = new MarkdownView(this.#context.send, { plain, linkFiles }, { key: `${this.#key} ${i}`, opened, keep }, undefined, this.#context.mermaid);
        this.#words.append(view.el);
      }
      if (!this.el.hidden) view.update(text, what.is === "said" && what.live);
    });
    const device = this.#context.names.devices[answersOf(item)?.device ?? ""];
    this.#when = device ? `${fully(what.at)}, from ${device}` : fully(what.at);
    this.#attach(visibleContent.filter(({ block }) => block.type !== "text"));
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
      opened.add(key);
      const whole = new MarkdownView(send, {}, undefined, undefined, this.#context.mermaid);
      whole.update(question);
      node.replaceChildren(whole.el);
    };
    if (opened.has(key)) showAll();
    else {
      const more = el("button", { class: "link", onclick: () => {
        keep(node, () => {
          showAll();
          this.fit();
        });
      } }, "Show all");
      showsPart(node, () => more.isConnected && more.click());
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
