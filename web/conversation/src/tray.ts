import { el, icon, iconButton, name, patch, setIcon } from "./dom.ts";
import { drawSender } from "./item-view.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import { slide } from "./motion.ts";
import type { Id, Sender } from "./proto.ts";
import { count } from "./time.ts";
import { Drag } from "./tray/drag.ts";
import { type Move, type Queued, type Unsent, moved, textOf } from "./turns.ts";
import { asks, introduction } from "./words.ts";

const TRY_AGAIN_MS = 10_000;

export class Tray {
  readonly el: HTMLElement;
  #send: Send;
  #rows = new Map<Id, TrayRow>();
  #queue: readonly Queued[] = [];
  #moves: Move[] = [];
  #list = el("ul");
  #isStopping = false;
  #isRunning = false;
  #drag: Drag;
  #changed: () => void;
  #shown: (on: boolean) => void;

  constructor(send: Send, changed: () => void, shown: (on: boolean) => void) {
    this.#send = send;
    this.#changed = changed;
    this.#shown = shown;
    this.#drag = new Drag(this.#list, (node) => this.#sortable.some((row) => row.el === node && !row.isEditing), (node, next) => this.#drop(node, next), changed);
    this.el = el("section", { class: "tray", label: "Waiting to be sent", hidden: true }, this.#list);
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
        row = new TrayRow(message, this.#send, gone, this.#changed, () => this.#stop(), (by) => this.#step(id, by));
        this.#rows.set(id, row);
      }
      row.show(message);
      if (!message.unsent && !message.held) row.when(`${agent} gets this ${paused ? "when it picks up again" : running ? "after its current step" : "next"}`);
    }
    this.#arrange();
    this.#isRunning = running;
    this.#isStopping = false;
    this.#offerToSend();
    this.#show();
  }

  clear() {
    this.#drag.cancel();
    for (const row of this.#rows.values()) row.leave();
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
    this.#isStopping = true;
    this.#offerToSend();
    setTimeout(() => {
      this.#isStopping = false;
      this.#offerToSend();
    }, TRY_AGAIN_MS);
  }

  #offerToSend() {
    const taken = this.#queue.filter(({ unsent, held }) => !unsent && !held);
    const label = taken.length > 1 ? "Stop and send all" : "Stop and send";
    for (const row of this.#rows.values()) row.offerToSend(this.#isRunning && label, !this.#isStopping);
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
    const sortable = this.#sortable;
    for (const row of this.#rows.values()) row.el.classList.toggle("movable", sortable.includes(row));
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
  #paused = el("p", { class: "tray-note tray-paused", hidden: true }, "Paused");
  #actions: HTMLElement;
  #mark: HTMLElement;
  #buttons: HTMLButtonElement[];
  #plain: boolean;
  #isAnswer: boolean;
  #sender: Sender | undefined;
  #unsent: Unsent | undefined;
  #text = "";
  #shown = "";
  #isHeld = false;
  #heldToEdit = false;
  #asksToHold: ReturnType<typeof setTimeout> | undefined;
  #onceHeld: (() => void) | null = null;
  #now: HTMLButtonElement;
  #again: HTMLButtonElement;
  #edit: HTMLButtonElement;
  #remove: HTMLButtonElement;
  #field: HTMLTextAreaElement | null = null;
  #waiting: ReturnType<typeof setTimeout> | undefined;

  constructor(message: Queued, send: Send, gone: () => void, changed: () => void, stop: () => void, step: (by: -1 | 1) => void) {
    this.id = message.id;
    this.#send = send;
    this.#gone = gone;
    this.#changed = changed;
    this.#plain = message.from === "you";
    this.#sender = message.sender;
    this.#now = iconButton("send", "Stop and send", stop);
    this.#again = iconButton("send", "Send", () => {
      send({ call: "sendNow", message: this.id });
      this.#waitForLog();
    });
    this.#edit = iconButton("edit", "Edit", () => {
      if (!this.#unsent?.goes_back || this.#unsent.not_sent === null) {
        this.#hold();
        return this.#change();
      }
      send({ call: "takeBack", message: this.id });
      this.#waitForLog();
    });
    this.#remove = iconButton("remove", "Remove", () => {
      send({ call: "removeMessage", message: this.id });
      this.#waitForLog();
    });
    const { answers } = message;
    this.#buttons = answers ? [this.#now] : [this.#now, this.#again, this.#edit, this.#remove];
    if (answers) this.#note.append(...drawSaid(asks(answers.question), send));
    const words = el("div", { class: "tray-words" }, this.#said, this.#note, this.#paused);
    this.#actions = el("div", { class: "tray-actions" }, ...this.#buttons);
    this.#isAnswer = answers !== undefined;
    const grip = el("button", { class: "grip", title: "Drag to move. Or press ↑ or ↓", label: "Move" }, icon("grip"));
    grip.addEventListener("keydown", (event) => {
      if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
      event.preventDefault();
      event.stopPropagation();
      step(event.key === "ArrowUp" ? -1 : 1);
    });
    this.#mark = el("span", { class: "mark" }, icon("wait"));
    this.el = el("li", {}, this.#mark, !answers && grip, words, this.#actions);
  }

  get canMove(): boolean {
    return !this.#isAnswer && !this.#unsent && !this.el.classList.contains("late");
  }

  when(words: string) {
    if (this.#mark.title !== words) this.#mark.title = words;
  }

  offerToSend(label: string | false, isReady: boolean) {
    this.#now.hidden = !label || this.#unsent !== undefined || this.#isHeld;
    this.#now.disabled = !isReady;
    if (label) name(this.#now, label);
  }

  show({ content, seq, unsent, held = false }: Queued) {
    const text = textOf(content);
    const now = JSON.stringify([seq, text, unsent, held]);
    if (now === this.#shown) return;
    this.#shown = now;
    this.#text = text;
    this.#unsent = unsent;
    this.#isHeld = held;
    const others = content.filter((block) => block.type !== "text");
    const pictures = others.filter((block) => block.type === "image").length;
    const files = others.length - pictures;
    this.#say(this.#text);
    const state = unsent?.not_sent != null ? `Not sent. ${unsent.not_sent}` : held ? null : unsent?.waits;
    const more = [state, pictures && count(pictures, "image"), files && count(files, "file")].filter(Boolean).join(" · ");
    const from = this.#plain ? [] : drawSender(this.#sender, this.#send);
    if (!this.#isAnswer) this.#note.replaceChildren(...from, from.length && more ? " · " : "", more);
    this.#waitForLog(false);
    this.#again.hidden = unsent?.not_sent == null && !held;
    this.#paused.hidden = !held;
    this.el.classList.toggle("held", held);
    this.el.classList.toggle("unsent", unsent?.not_sent != null);
    setIcon(this.#mark, unsent?.not_sent != null ? "failed" : held ? "paused" : "wait");
    if (state || held) this.when(state || "Paused");
    if (held) this.#isNowHeld();
    else if (this.isEditing) this.#hold();
    if (!unsent?.busy) return;
    this.#holdOn();
    this.el.classList.toggle("sending", !unsent.waits);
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
    field.before(el("p", { class: "tray-note" }, "Too late, the agent already took this one."));
    this.#actions.replaceChildren(copy, iconButton("remove", "Close", this.#gone));
    return true;
  }

  leave() {
    clearTimeout(this.#asksToHold);
    clearTimeout(this.#waiting);
  }

  #hold() {
    this.#onceHeld = null;
    if (this.#isHeld) return;
    this.#heldToEdit = true;
    if (this.#asksToHold !== undefined) return;
    this.#send({ call: "holdMessage", message: this.id, held: true });
    this.#asksToHold = setTimeout(() => this.#isNowHeld(), TRY_AGAIN_MS);
  }

  #isNowHeld() {
    clearTimeout(this.#asksToHold);
    this.#asksToHold = undefined;
    const next = this.#onceHeld;
    this.#onceHeld = null;
    next?.();
  }

  #afterHolding(next: () => void) {
    if (this.#asksToHold === undefined) next();
    else this.#onceHeld = next;
  }

  #waitForLog(on = true) {
    clearTimeout(this.#waiting);
    this.#holdOn(on);
    if (!on) return;
    this.#waiting = setTimeout(() => {
      this.#say(this.#text);
      this.#waitForLog(false);
    }, TRY_AGAIN_MS);
  }

  #holdOn(on = true) {
    this.el.classList.toggle("sending", on);
    this.#again.disabled = this.#edit.disabled = this.#remove.disabled = on;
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
    const save = iconButton("send", "Send", () => this.#done(field.value));
    const cancel = iconButton("remove", "Cancel", () => this.cancel());
    this.#said.replaceWith(field);
    this.el.classList.add("open");
    this.#actions.replaceChildren(save, cancel);
    fit();
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
    this.#changed();
  }

  #done(text: string | null) {
    if (!this.isEditing) return;
    this.#field!.replaceWith(this.#said);
    this.el.classList.remove("open");
    this.#field = null;
    this.#actions.replaceChildren(...this.#buttons);
    this.#edit.focus();
    this.#changed();
    const wasHeldToEdit = this.#heldToEdit;
    this.#heldToEdit = false;
    if (text === null) {
      if (wasHeldToEdit) this.#afterHolding(() => this.#send({ call: "holdMessage", message: this.id, held: false }));
      return;
    }
    this.#sending(text);
    this.#afterHolding(() => {
      if (text === this.#text && !this.#isHeld) return this.#waitForLog(false);
      this.#send({ call: "editMessage", message: this.id, text: text.trim() && (this.#sender ? introduction(this.#sender) : "") + text });
      this.#sending(text);
    });
  }

  #sending(text: string) {
    this.#say(text);
    this.#waitForLog();
  }
}
