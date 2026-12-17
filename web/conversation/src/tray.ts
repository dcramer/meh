import { el, icon, iconButton, name, patch } from "./dom.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import { slide } from "./motion.ts";
import type { Block, Id } from "./proto.ts";
import { count } from "./time.ts";
import { Drag } from "./tray/drag.ts";
import { type Move, type Queued, moved } from "./turns.ts";
import { asks } from "./words.ts";

const TRY_AGAIN_MS = 10_000;

export class Tray {
  readonly el: HTMLElement;
  #send: Send;
  #rows = new Map<Id, TrayRow>();
  #queue: readonly Queued[] = [];
  #moves: Move[] = [];
  #list = el("ul");
  #now: HTMLButtonElement;
  #drag: Drag;
  #changed: () => void;
  #shown: (on: boolean) => void;

  constructor(send: Send, changed: () => void, shown: (on: boolean) => void) {
    this.#send = send;
    this.#changed = changed;
    this.#shown = shown;
    this.#now = iconButton("send", "Stop and send", () => this.#stop());
    this.#drag = new Drag(this.#list, (node) => this.#sortable.some((row) => row.el === node && !row.isEditing), (node, next) => this.#drop(node, next), changed);
    this.el = el("section", { class: "tray", label: "Waiting to be sent", hidden: true }, this.#list, this.#now);
  }

  get isBusy(): boolean {
    return this.#drag.isOn || this.#edited !== undefined;
  }

  cancel() {
    if (this.#drag.isOn) this.#drag.cancel();
    else this.#edited?.cancel();
  }

  get #edited(): TrayRow | undefined {
    const rows = [...this.#rows.values()].filter((row) => row.isEditing);
    return rows.find((row) => row.el.contains(document.activeElement)) ?? rows.at(-1);
  }

  get #sortable(): TrayRow[] {
    const rows = [...this.#list.children].flatMap((node) => [...this.#rows.values()].filter((row) => row.el === node && row.canMove));
    return rows.length > 1 ? rows : [];
  }

  update(queue: readonly Queued[], agent: string, running: boolean, paused: boolean) {
    const isSame = queue.length === this.#queue.length && queue.every(({ id, seq }, i) => id === this.#queue[i]!.id && seq === this.#queue[i]!.seq);
    if (!isSame) this.#drag.cancel();
    this.#queue = queue.map((message) => ({ ...message }));
    const ids = new Set(queue.map((message) => message.id));
    for (const [id, row] of this.#rows) {
      if (ids.has(id) || row.taken()) continue;
      row.el.remove();
      this.#rows.delete(id);
    }
    for (const message of queue) {
      const { id } = message;
      let row = this.#rows.get(id);
      if (!row) {
        const gone = () => {
          this.#rows.get(id)?.el.remove();
          this.#rows.delete(id);
          this.#show();
        };
        row = new TrayRow(message, this.#send, gone, this.#changed, (by) => this.#step(id, by));
        this.#rows.set(id, row);
      }
      row.show(message);
      row.when(`${agent} gets this ${paused ? "when it picks up again" : running ? "after its current step" : "next"}`);
    }
    this.#arrange();
    this.#now.hidden = !running || !queue.length;
    name(this.#now, queue.length > 1 ? "Stop and send all" : "Stop and send");
    this.#now.disabled = false;
    this.#show();
  }

  clear() {
    this.#drag.cancel();
    this.#rows.clear();
    this.#queue = this.#moves = [];
    this.#list.replaceChildren();
    this.#show();
  }

  #show() {
    const isEmpty = this.#rows.size === 0;
    if (this.el.hidden === isEmpty) return;
    this.el.hidden = isEmpty;
    this.#shown(!isEmpty);
  }

  #stop() {
    this.#send({ call: "stopAndSend" });
    this.#now.disabled = true;
    setTimeout(() => (this.#now.disabled = false), TRY_AGAIN_MS);
  }

  #drop(node: HTMLElement, next: Element | null) {
    const rows = [...this.#rows.values()];
    let after = next;
    while (after && !rows.some((row) => row.el === after && row.canMove)) after = after.nextElementSibling;
    const message = rows.find((row) => row.el === node)!.id;
    this.#move({ message, before: rows.find((row) => row.el === after)?.id ?? null });
  }

  #step(id: Id, by: -1 | 1) {
    const rows = this.#sortable;
    const at = rows.findIndex((row) => row.id === id);
    if (at < 0 || !rows[at + by]) return;
    this.#move({ message: id, before: rows[by < 0 ? at - 1 : at + 2]?.id ?? null });
  }

  #move(move: Move) {
    this.#moves = [...this.#moves, move];
    this.#send({ call: "moveMessage", ...move });
    this.#arrange();
    setTimeout(() => {
      if (!this.#moves.includes(move)) return;
      this.#moves = this.#moves.filter((one) => one !== move);
      this.#arrange();
    }, TRY_AGAIN_MS);
  }

  #arrange() {
    const queued = (id: Id | null) => id === null || this.#queue.some((message) => message.id === id);
    this.#moves = this.#moves.filter(({ message, before }) => queued(message) && queued(before));
    while (this.#moves[0] && isInOrder(this.#queue, moved(this.#queue, this.#moves[0]))) this.#moves.shift();
    const order = this.#moves.reduce<readonly Queued[]>(moved, this.#queue).map(({ id }) => this.#rows.get(id)!.el);
    const there = [...this.#list.children].filter((node) => order.includes(node as HTMLElement));
    const place = () => {
      const focused = document.activeElement;
      const late = this.#list.children.length - there.length;
      order.forEach((node, i) => {
        const at = this.#list.children[late + i] ?? null;
        if (at !== node) this.#list.insertBefore(node, at);
      });
      if (focused instanceof HTMLElement && this.#list.contains(focused)) focused.focus({ preventScroll: true });
    };
    const isMoving = there.some((node, i) => node !== order.filter((one) => there.includes(one))[i]);
    if (isMoving && !this.#drag.isOn) slide(there as HTMLElement[], place);
    else place();
    this.#list.classList.toggle("sortable", this.#sortable.length > 0);
  }
}

const isInOrder = (queue: readonly Queued[], wanted: readonly Queued[]) => queue.every(({ id }, i) => id === wanted[i]!.id);

class TrayRow {
  readonly el: HTMLElement;
  readonly id: Id;
  #send: Send;
  #gone: () => void;
  #changed: () => void;
  #said = el("p", { class: "tray-said" });
  #note = el("p", { class: "tray-note" });
  #actions: HTMLElement;
  #plain: boolean;
  #isAnswer: boolean;
  #isSending = false;
  #text = "";
  #seq = -1;
  #edit: HTMLButtonElement;
  #remove: HTMLButtonElement;
  #field: HTMLTextAreaElement | null = null;
  #again: ReturnType<typeof setTimeout> | undefined;

  constructor(message: Queued, send: Send, gone: () => void, changed: () => void, step: (by: -1 | 1) => void) {
    this.id = message.id;
    this.#send = send;
    this.#gone = gone;
    this.#changed = changed;
    this.#plain = message.from === "you";
    this.#edit = iconButton("edit", "Edit", () => this.#change());
    this.#remove = iconButton("remove", "Remove", () => {
      send({ call: "removeMessage", message: this.id });
      this.#waitForLog();
    });
    const { answers } = message;
    const question = answers && el("p", { class: "tray-note" }, ...drawSaid(asks(answers.question), send));
    const words = el("div", { class: "tray-words" }, question, this.#said, this.#note);
    this.#actions = el("div", { class: "tray-actions" }, ...(answers ? [] : [this.#edit, this.#remove]));
    this.#isAnswer = answers !== undefined;
    const grip = el("button", { class: "grip", title: "Drag to move. Or press ↑ or ↓", label: "Move" }, icon("grip"));
    grip.addEventListener("keydown", (event) => {
      if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
      event.preventDefault();
      event.stopPropagation();
      step(event.key === "ArrowUp" ? -1 : 1);
    });
    this.el = el("li", {}, !answers && grip, words, this.#actions);
  }

  get canMove(): boolean {
    return !this.#isAnswer && !this.#isSending && !this.el.classList.contains("late");
  }

  when(words: string) {
    if (this.#said.title !== words) this.#said.title = words;
  }

  show({ content, seq, isSending = false }: Queued) {
    if (seq === this.#seq) return;
    this.#seq = seq;
    this.#text = textOf(content);
    const others = content.filter((block) => block.type !== "text");
    const pictures = others.filter((block) => block.type === "image").length;
    const files = others.length - pictures;
    this.#say(this.#text);
    this.#note.textContent = [!this.#plain && "From another thread", pictures && count(pictures, "image"), files && count(files, "file")].filter(Boolean).join(" · ");
    this.#waitForLog(false);
    this.#isSending = isSending;
    if (isSending) this.#holdOn();
  }

  #say(text: string) {
    patch(this.#said, this.#plain ? [text] : drawSaid(text, this.#send));
  }

  get isEditing(): boolean {
    return this.#field !== null && !this.el.classList.contains("late");
  }

  cancel() {
    this.#done(null);
  }

  taken(): boolean {
    if (!this.#field) return false;
    const field = this.#field;
    if (this.el.classList.contains("late")) return true;
    this.el.classList.add("late");
    this.#changed();
    const copy = iconButton("copy", "Copy and close", () => {
      this.#send({ call: "copy", text: field.value });
      this.#gone();
    });
    field.before(el("p", { class: "tray-note" }, "The agent took this before you saved it."));
    this.#actions.replaceChildren(copy, iconButton("remove", "Close", this.#gone));
    return true;
  }

  #waitForLog(on = true) {
    clearTimeout(this.#again);
    this.#holdOn(on);
    if (!on) return;
    this.#again = setTimeout(() => {
      this.#say(this.#text);
      this.#waitForLog(false);
    }, TRY_AGAIN_MS);
  }

  #holdOn(on = true) {
    this.el.classList.toggle("sending", on);
    this.#edit.disabled = this.#remove.disabled = on;
  }

  #change() {
    const field = (this.#field = el("textarea", { label: "Message" }));
    field.value = this.#text;
    field.rows = 1;
    const fit = () => {
      field.style.height = "0";
      field.style.height = `${field.scrollHeight}px`;
    };
    field.addEventListener("input", fit);
    field.addEventListener("keydown", (event) => {
      if (event.isComposing) return;
      if (event.key === "Escape") this.cancel();
      else if (event.key === "Enter" && !event.shiftKey) this.#done(field.value);
      else return;
      event.preventDefault();
      event.stopPropagation();
    });
    const save = iconButton("done", "Save", () => this.#done(field.value));
    const cancel = iconButton("remove", "Cancel", () => this.cancel());
    this.#said.replaceWith(field);
    this.#actions.replaceChildren(save, cancel);
    fit();
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
    this.#changed();
  }

  #done(text: string | null) {
    if (!this.isEditing) return;
    this.#field!.replaceWith(this.#said);
    this.#field = null;
    this.#actions.replaceChildren(this.#edit, this.#remove);
    this.#edit.focus();
    this.#changed();
    if (text === null || text === this.#text) return;
    this.#send({ call: "editMessage", message: this.id, text });
    this.#say(text);
    this.#waitForLog();
  }
}

const textOf = (content: Block[]) => content.flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n\n");
