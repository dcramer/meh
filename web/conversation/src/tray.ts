import { el, iconButton, name, patch } from "./dom.ts";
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
  #list = el("ul");
  #now: HTMLButtonElement;
  #changed: () => void;

  constructor(send: Send, changed: () => void) {
    this.#send = send;
    this.#changed = changed;
    this.#now = iconButton("send", "Stop and send", () => this.#stop());
    this.el = el("section", { class: "tray", label: "Waiting to be sent", hidden: true }, this.#list, this.#now);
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
      row.when(`${agent} gets this ${paused ? "when it picks up again" : running ? "after its current step" : "next"}`);
    }
    this.el.hidden = this.#rows.size === 0;
    this.#now.hidden = !running || !queue.length;
    name(this.#now, queue.length > 1 ? "Stop and send all" : "Stop and send");
    this.#now.disabled = false;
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
  #id: Id;
  #send: Send;
  #gone: () => void;
  #changed: () => void;
  #said = el("p", { class: "tray-said" });
  #note = el("p", { class: "tray-note" });
  #actions: HTMLElement;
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
    this.#edit = iconButton("edit", "Edit", () => this.#change());
    this.#remove = iconButton("remove", "Remove", () => {
      send({ call: "removeMessage", message: this.#id });
      this.#waitForLog();
    });
    const { answers } = message;
    const question = answers && el("p", { class: "tray-note" }, ...drawSaid(asks(answers.question), send));
    const words = el("div", { class: "tray-words" }, question, this.#said, this.#note);
    this.#actions = el("div", { class: "tray-actions" }, ...(answers ? [] : [this.#edit, this.#remove]));
    this.el = el("li", {}, words, this.#actions);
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
    this.#send({ call: "editMessage", message: this.#id, text });
    this.#say(text);
    this.#waitForLog();
  }
}

const textOf = (content: Block[]) => content.flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n\n");
