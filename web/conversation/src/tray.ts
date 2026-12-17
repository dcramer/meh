import { el, patch } from "./dom.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import type { Block, Id } from "./proto.ts";
import { count } from "./time.ts";
import type { Queued } from "./turns.ts";
import { asks } from "./words.ts";

const TRY_AGAIN_MS = 10_000;

export class Tray {
  readonly el: HTMLElement;
  #send: Send;
  #rows = new Map<Id, TrayRow>();
  #title = el("p");
  #list = el("ul");
  #head: HTMLElement;
  #now: HTMLButtonElement;
  #changed: () => void;

  constructor(send: Send, changed: () => void) {
    this.#send = send;
    this.#changed = changed;
    this.#now = el("button", { class: "link", onclick: () => this.#stop() }, "Stop and send");
    this.#head = el("div", { class: "tray-head" }, this.#title);
    this.el = el("section", { class: "tray", label: "Waiting to be sent", hidden: true }, this.#head, this.#list);
  }

  get isEditing(): boolean {
    return this.#edited !== undefined;
  }

  cancelEdit() {
    this.#edited?.cancel();
  }

  get #edited(): TrayRow | undefined {
    const rows = [...this.#rows.values()].filter((row) => row.isEditing);
    return rows.find((row) => row.el.contains(document.activeElement)) ?? rows.at(-1);
  }

  update(queue: readonly Queued[], agent: string, running: boolean, paused: boolean) {
    const ids = new Set(queue.map((message) => message.id));
    for (const [id, row] of this.#rows) {
      if (ids.has(id) || row.taken()) continue;
      row.el.remove();
      this.#rows.delete(id);
    }
    for (const message of queue) {
      let row = this.#rows.get(message.id);
      if (!row) {
        const { id } = message;
        const gone = () => {
          this.#rows.get(id)?.el.remove();
          this.#rows.delete(id);
          this.el.hidden = this.#rows.size === 0;
        };
        row = new TrayRow(message, this.#send, gone, this.#changed);
        this.#rows.set(id, row);
        this.#list.append(row.el);
      }
      row.show(message);
    }
    this.el.hidden = this.#rows.size === 0;
    if (!queue.length) return;
    const them = queue.length > 1 ? "these" : "this";
    this.#title.textContent = `${agent} gets ${them} ${paused ? "when it picks up again" : running ? "after its current step" : "next"}.`;
    this.#now.hidden = !running;
    this.#now.disabled = false;
    const place = queue.length > 1 ? this.#head : this.#rows.get(queue[0]!.id)!.actions;
    if (this.#now.parentElement !== place) place.append(this.#now);
  }

  clear() {
    this.#rows.clear();
    this.#list.replaceChildren();
    this.el.hidden = true;
  }

  #stop() {
    this.#send({ call: "stopAndSend" });
    this.#now.disabled = true;
    setTimeout(() => (this.#now.disabled = false), TRY_AGAIN_MS);
  }
}

class TrayRow {
  readonly el: HTMLElement;
  readonly actions: HTMLElement;
  #id: Id;
  #send: Send;
  #gone: () => void;
  #changed: () => void;
  #words = el("span");
  #with = el("span", { class: "with" });
  #from: HTMLElement;
  #line: HTMLElement;
  #plain: boolean;
  #text = "";
  #seq = -1;
  #edit: HTMLButtonElement;
  #remove: HTMLButtonElement;
  #field: HTMLTextAreaElement | null = null;
  #again: ReturnType<typeof setTimeout> | undefined;

  constructor(message: Queued, send: Send, gone: () => void, changed: () => void) {
    this.#id = message.id;
    this.#send = send;
    this.#gone = gone;
    this.#changed = changed;
    this.#plain = message.from === "you";
    this.#edit = el("button", { class: "link", onclick: () => this.#change() }, "Edit");
    this.#remove = el("button", { class: "link", onclick: () => {
      send({ call: "removeMessage", message: this.#id });
      this.#waitForLog();
    } }, "Remove");
    const { answers } = message;
    this.#from = el("p", { class: "from", hidden: this.#plain && !answers }, ...(answers ? drawSaid(asks(answers.question), send) : ["From another thread"]));
    this.actions = el("div", { class: "tray-actions" }, ...(answers ? [] : [this.#edit, this.#remove]));
    this.#line = el("div", { class: "tray-line" }, this.#from, el("div", { class: "tray-words" }, el("p", { class: "tray-said" }, this.#words, this.#with)), this.actions);
    this.el = el("li", {}, this.#line);
  }

  show({ content, seq, isSending = false }: Queued) {
    if (seq === this.#seq) return;
    this.#seq = seq;
    this.#text = textOf(content);
    const others = content.filter((block) => block.type !== "text");
    const pictures = others.filter((block) => block.type === "image").length;
    const files = others.length - pictures;
    const with_ = [pictures && count(pictures, "image"), files && count(files, "file")].filter(Boolean).join(" and ");
    this.#say(this.#text);
    this.#with.textContent = !with_ ? "" : this.#text ? ` With ${with_}.` : initial(with_);
    this.#waitForLog(false);
    if (isSending) this.#holdOn();
  }

  #say(text: string) {
    patch(this.#words, this.#plain ? [text] : drawSaid(text, this.#send));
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
    const copy = el("button", { class: "button", onclick: () => {
      this.#send({ call: "copy", text: field.value });
      this.#gone();
    } }, "Copy and close");
    const close = el("button", { class: "button", onclick: this.#gone }, "Close");
    this.el.replaceChildren(el("p", { class: "from" }, "The agent took this before you saved it."), field, el("div", { class: "tray-actions" }, copy, close));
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
    const save = el("button", { class: "button main", onclick: () => this.#done(field.value) }, "Save");
    const cancel = el("button", { class: "button", onclick: () => this.#done(null) }, "Cancel");
    this.#line.hidden = true;
    this.el.append(el("div", { class: "tray-edit" }, field, el("div", { class: "tray-actions" }, save, cancel)));
    fit();
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
    this.#changed();
  }

  #done(text: string | null) {
    if (this.el.classList.contains("late")) return;
    this.#field = null;
    this.el.lastElementChild!.remove();
    this.#line.hidden = false;
    this.#edit.focus();
    this.#changed();
    if (text === null || text === this.#text) return;
    this.#send({ call: "editMessage", message: this.#id, text });
    this.#say(text);
    this.#waitForLog();
  }
}

const initial = (words: string) => words.charAt(0).toUpperCase() + words.slice(1);
const textOf = (content: Block[]) => content.flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n\n");
