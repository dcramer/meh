import { drawCard } from "./cards.ts";
import { el } from "./dom.ts";
import { Tiles } from "./gallery.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import { type Item, type ItemOf, type Placed, isPicture } from "./items.ts";
import { MarkdownView, copyButton } from "./markdown-view.ts";
import { clock, fully } from "./time.ts";

const LINES_BEFORE_CUT = 12;

export class MessageView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #key: string;
  #words = el("div", { class: "words" });
  #texts: MarkdownView[] = [];
  #rest: Tiles | null = null;
  #drawn = 0;
  #said = "";
  #yours: boolean;

  constructor(item: ItemOf<"message" | "said" | "reply">, context: ViewContext) {
    this.#context = context;
    this.#key = item.key;
    this.#yours = item.is === "message";
    this.el = row(item, ...from(item), this.#words);
    this.el.classList.add(item.is === "message" ? "you" : "agent");
    this.el.firstElementChild!.append(copyButton(context.send, () => this.#said, "Copy message"));
    this.update(item);
  }

  update(item: Item) {
    const { content, ...what } = item as ItemOf<"message" | "said" | "reply">;
    const texts = content.flatMap(({ block }) => (block.type === "text" ? [block.text] : []));
    this.#said = texts.join("\n\n");
    const plain = what.is === "message" && what.from === "you";
    texts.forEach((text, i) => {
      let view = this.#texts[i];
      if (!view) {
        view = this.#texts[i] = new MarkdownView(this.#context.send, { plain });
        this.#words.append(view.el);
      }
      view.update(text, what.is === "said" && what.live);
    });
    const when = this.el.querySelector("time")!;
    when.textContent = clock(what.at);
    when.title = fully(what.at);
    this.#attach(content.filter(({ block }) => block.type !== "text"));
  }

  #attach(content: Placed[]) {
    if (this.#drawn === content.length) return;
    this.#drawn = content.length;
    const what = this.el.lastElementChild!;
    const pictures = content.filter(({ block }) => isPicture(block)).map((placed) => ({ ...placed, key: String(placed.ref.index), by: "" }));
    if (pictures.length) {
      this.#rest = new Tiles(this.#context);
      this.#rest.update(pictures);
      what.append(this.#rest.el);
    }
    for (const { block, ref } of content) if (!isPicture(block)) what.append(drawCard(block, ref, [], this.#context));
  }

  placed() {
    this.#cut();
    this.fit();
  }

  fit() {
    if (!this.#yours) return;
    const what = this.el.lastElementChild as HTMLElement;
    what.style.width = "";
    if (this.#rest || what.querySelector(":scope > .card, .md > :not(p)")) return;
    const range = document.createRange();
    const { left } = this.#words.getBoundingClientRect();
    const room = what.clientWidth - this.#words.clientWidth;
    const rights = [...what.querySelectorAll("p")].flatMap((line) => {
      range.selectNodeContents(line);
      return [...range.getClientRects()].map(({ right }) => right);
    });
    const width = Math.ceil(Math.max(...rights, left) - left) + room;
    if (width < what.clientWidth) what.style.width = `${width}px`;
  }

  #cut() {
    const { opened, keep } = this.#context;
    const key = `whole ${this.#key}`;
    if (!this.#yours || opened.has(key) || (this.#said.length < 300 && this.#said.split("\n").length <= LINES_BEFORE_CUT)) return;
    this.#words.classList.add("cut");
    if (this.#words.scrollHeight <= this.#words.clientHeight + 1) return this.#words.classList.remove("cut");
    const all = el("button", { class: "link", onclick: () => {
      keep(all, () => {
        opened.add(key);
        this.#words.classList.remove("cut");
      });
      all.remove();
    } }, "Show all");
    this.#words.after(all);
  }
}

function from(item: ItemOf<"message" | "said" | "reply">): Node[] {
  if (item.is !== "message") return [];
  const who = item.from === "thread" ? "From another thread" : item.duringWork ? "You" : "";
  return who ? [el("p", { class: "from" }, item.duringWork ? `${who}, while it worked` : who)] : [];
}
