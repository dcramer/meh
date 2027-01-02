import { el, icon, iconButton, name, patch, setIcon } from "./dom.ts";
import { src as pictureSrc } from "./gallery.ts";
import { type Send, drawSaid } from "./markdown-view.ts";
import { slide } from "./motion.ts";
import type { Goal, Id, Tell } from "./proto.ts";
import { count } from "./time.ts";
import { Drag } from "./tray/drag.ts";
import { GoalRow } from "./tray/goal.ts";
import { ReasonLine } from "./tray/status-banner.ts";
import { Sheet, type Summary } from "./tray/sheet.ts";
import { type Move, type Queued, type Unsent, moved, textOf } from "./turns.ts";
import { replySummaryText } from "./message-view.ts";
import { type Reason, asks, waitingFor } from "./formatters.ts";

export type Does = "running" | "paused" | "starting" | "idle";

const WHEN: Record<Does, string> = { running: "after its current step", paused: "when it picks up again", starting: "next", idle: "when you send again" };

type Settled = Extract<Tell, { tell: "settled" }>;

export class Tray {
  readonly el: HTMLElement;
  #send: Send;
  #rows = new Map<Id, TrayRow>();
  #queue: readonly Queued[] = [];
  #moves: Move[] = [];
  #list = el("ul");
  #sheet: Sheet;
  #goal: GoalRow | null = null;
  #card = el("div", { class: "tray-card" });
  #isSendingNow = false;
  #does: Does = "idle";
  #drag: Drag;
  #changed: () => void;
  #shown: (on: boolean) => void;
  #sendNow: (ids: Id[], shown: Id[], keepsWhatRuns: boolean) => void;
  #told = false;
  #reason = new ReasonLine();
  #explained: string | null = null;
  #enterSends: () => boolean;

  constructor(send: Send, changed: () => void, shown: (on: boolean) => void, sendNow: (ids: Id[], shown: Id[], keepsWhatRuns: boolean) => void, enterSends: () => boolean) {
    this.#sendNow = sendNow;
    this.#enterSends = enterSends;
    this.#send = send;
    this.#changed = changed;
    this.#shown = shown;
    this.#sheet = new Sheet(this.#list, () => this.sendAllNow(true), () => this.#closeSheet(), () => this.#sheetTurned());
    this.#drag = new Drag(this.#list, (node) => this.#sortable.some((row) => row.el === node && !row.isEditing), (node, next) => this.#drop(node, next), changed);
    this.el = el("section", { class: "tray", label: "Waiting to be sent", hidden: true });
    addEventListener("resize", () => {
      for (const row of this.#rows.values()) row.fit();
      this.#goal?.fit();
      this.#edited?.el.scrollIntoView({ block: "nearest" });
    });
  }

  get hasSheetOpen(): boolean {
    return this.#sheet.drawer.isOpen || !!this.#goal?.drawer?.isOpen;
  }

  get isBusy(): boolean {
    return this.#drag.isOn || this.#sheet.drawer.isOpen || !!this.#goal?.isBusy || this.#edited !== undefined;
  }

  cancel() {
    if (this.#drag.isOn) this.#drag.cancel();
    else if (this.#sheet.drawer.isOpen) this.#closeSheet();
    else if (this.#goal?.isBusy) this.#goal.cancel();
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

  get #isOneLine(): boolean {
    return !this.#enterSends();
  }


  update(queue: readonly Queued[], agent: string, does: Does) {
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
        row = new TrayRow(message, this.#send, gone, () => this.#rowChanged(), () => this.sendAllNow(true), (by) => this.#step(id, by), () => this.#pick(id), this.#enterSends);
        this.#rows.set(id, row);
      }
      row.show(message);
      row.isExplained(this.#explained);
      if (!message.unsent && !message.held) row.when(`${agent} gets this ${WHEN[does]}`);
    }
    this.#arrange();
    this.#does = does;
    this.#isSendingNow = false;
    this.#offerToSend();
    this.#show();
  }

  aims(goal: Goal | null) {
    if (goal && !this.#goal) {
      this.#goal = new GoalRow(this.#send, this.#isOneLine, () => this.#goalChanged());
      const { drawer, el } = this.#goal;
      this.#card.prepend(el);
      if (drawer) this.#card.append(drawer.away, drawer.el);
    }
    this.#goal?.show(goal);
  }

  explains(reason: Reason | null) {
    this.#reason.show(reason);
    this.#explained = reason?.who ?? null;
    for (const row of this.#rows.values()) row.isExplained(this.#explained);
    this.#show();
  }

  clear() {
    this.#drag.cancel();
    this.#rows.clear();
    this.#queue = this.#moves = [];
    this.#list.replaceChildren();
    this.#goal?.show(null);
    this.#show();
  }

  settled({ about, message, ended }: Settled) {
    if (about === "stop") {
      if (ended === "done") return;
      this.#isSendingNow = false;
      this.#offerToSend();
    } else if (about === "place") {
      if (ended === "done") return;
      this.#moves = this.#moves.filter((move) => move.message !== message);
      this.#arrange();
    } else if (message) {
      this.#rows.get(message)?.settled(about, ended);
    }
    this.#show();
  }

  #goalChanged() {
    if (this.#goal?.drawer?.isOpen && this.#sheet.drawer.isOpen) this.#closeSheet();
    this.#rowChanged();
  }

  #rowChanged() {
    this.#show();
    this.#changed();
  }

  #closeSheet() {
    this.#drag.cancel();
    for (const row of this.#rows.values()) row.finish();
    this.#clearPicked();
    this.#sheet.drawer.close();
    this.#show();
  }

  #sheetTurned() {
    if (this.#sheet.drawer.isOpen && this.#goal?.drawer?.isOpen) {
      this.#goal.cancel();
      this.#goal.drawer.close();
    }
    for (const row of this.#rows.values()) row.fit();
    this.#changed();
  }

  #pick(id: Id) {
    for (const [other, row] of this.#rows) row.setPicked(other === id && !row.isPicked);
  }

  #clearPicked() {
    for (const row of this.#rows.values()) row.setPicked(false);
  }

  #show() {
    const visible = [...this.#list.children]
      .map((node) => [...this.#rows.values()].find((row) => row.el === node))
      .filter((row): row is TrayRow => row !== undefined && !row.el.hidden);
    const isEmpty = visible.length === 0 && !this.#goal?.isShown;
    if (!this.el.firstChild) {
      const { line, drawer } = this.#sheet;
      this.#card.append(...(this.#isOneLine ? [line, drawer.away, drawer.el] : [this.#list]));
      this.el.append(this.#reason.el, this.#card);
    }
    this.#card.classList.toggle("has-both", visible.length > 0 && !!this.#goal?.isShown);
    this.#sheet.show(visible.length ? summaryOf(visible) : null);
    if (this.#isOneLine && visible.some((row) => row.isEditing)) this.#sheet.drawer.open();
    this.el.hidden = isEmpty && this.#reason.el.hidden;
    this.el.classList.toggle("alone", isEmpty);
    const on = !isEmpty;
    if (this.#told === on) return;
    this.#told = on;
    this.#shown(on);
  }

  get #going(): Queued[] {
    return this.#queue.filter(({ unsent, held }) => !unsent && !held);
  }

  sendAllNow(keepsWhatRuns: boolean) {
    if (this.#isSendingNow || !this.#going.length) return;
    this.#isSendingNow = true;
    const ids = this.#going.map(({ id }) => id);
    this.#sendNow(ids, ids.filter((id) => this.#rows.get(id)?.showsWhatGoes), keepsWhatRuns);
    this.#offerToSend();
  }

  #offerToSend() {
    const label = this.#going.length > 1 ? "Send all now" : "Send now";
    const isOffered = this.#does === "running" || this.#does === "starting";
    const isReady = this.#does === "running" && !this.#isSendingNow;
    this.#sheet.offerToSend(this.#going.length > 0 && isOffered && label, isReady);
    const isIdle = this.#does === "idle";
    for (const row of this.#rows.values()) row.offerToSend(isOffered && !this.#isOneLine && label, isReady, isIdle);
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

function summaryOf(rows: TrayRow[]): Summary {
  const all = rows.length;
  const failed = rows.filter((row) => row.isUrgent);
  if (failed.length) return { mark: "failed", all, words: `${failed.length} not sent`, preview: failed[0]!.preview };
  const paused = rows.filter((row) => row.isHeld);
  if (paused.length) return { mark: "paused", all, words: `${paused.length} paused`, preview: paused[0]!.preview };
  return { mark: "wait", all, words: `${all} queued`, preview: rows[0]!.preview };
}

class TrayRow {
  readonly el: HTMLElement;
  readonly id: Id;
  #send: Send;
  #gone: () => void;
  #changed: () => void;
  #reply = el("p", { class: "tray-reply", hidden: true });
  #said = el("p", { class: "tray-said" });
  #note = el("p", { class: "tray-note" });
  #waits = el("p", { class: "tray-note tray-waits" });
  #paused = el("p", { class: "tray-note tray-paused", hidden: true }, "Paused");
  #actions: HTMLElement;
  #mark: HTMLElement;
  #buttons: HTMLButtonElement[];
  #isAnswer: boolean;
  #unsent: Unsent | undefined;
  #text = "";
  #more = "";
  #shown = "";
  #isHeld = false;
  #isIdle = false;
  #asks = false;
  #sent: string | null = null;
  #now: HTMLButtonElement;
  #again: HTMLButtonElement;
  #edit: HTMLButtonElement;
  #delete: HTMLButtonElement;
  #field: HTMLTextAreaElement | null = null;
  #began: string | null = null;
  #enterSends: () => boolean;

  constructor(message: Queued, send: Send, gone: () => void, changed: () => void, sendNow: () => void, step: (by: -1 | 1) => void, pick: () => void, enterSends: () => boolean) {
    this.#enterSends = enterSends;
    this.id = message.id;
    this.#send = send;
    this.#gone = gone;
    this.#changed = changed;
    this.#now = iconButton("send", "Send now", sendNow);
    this.#again = iconButton("send", "Send", () => {
      this.#ask({ call: "sendNow", message: this.id });
    });
    this.#edit = iconButton("edit", "Edit", () => {
      if (this.#unsent?.goes_back && this.#unsent.not_sent !== null) this.#ask({ call: "takeBack", message: this.id });
      else this.#open(this.#text);
    });
    this.#delete = iconButton("delete", "Delete", () => {
      if (this.isEditing) this.#close();
      this.#ask({ call: "removeMessage", message: this.id });
    });
    const { answers } = message;
    this.#buttons = answers ? [this.#now] : [this.#now, this.#again, this.#edit, this.#delete];
    if (answers) this.#note.append(...drawSaid(asks(answers.question), send));
    const words = el("div", { class: "tray-words" }, this.#reply, this.#said, this.#waits, this.#note, this.#paused);
    words.addEventListener("click", (event) => {
      if (this.isEditing || (event.target instanceof Element && event.target.closest("a, button, textarea"))) return;
      pick();
    });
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

  get showsWhatGoes(): boolean {
    return !this.#isAnswer && !this.#field && this.#sent === null;
  }

  get canMove(): boolean {
    return !this.#isAnswer && !this.#unsent && !this.el.classList.contains("late");
  }

  get isUrgent(): boolean {
    return this.#unsent?.not_sent != null || this.el.classList.contains("late");
  }

  get isHeld(): boolean {
    return this.#isHeld;
  }

  get isPicked(): boolean {
    return this.el.classList.contains("picked");
  }

  setPicked(on: boolean) {
    this.el.classList.toggle("picked", on);
  }

  get preview(): string {
    return (this.#field?.value ?? this.#sent ?? this.#text).trim() || this.#more;
  }

  when(words: string) {
    if (this.#mark.title !== words) this.#mark.title = words;
  }

  isExplained(by: string | null) {
    this.#waits.classList.toggle("explained", by !== null && by === this.#unsent?.waits_for);
  }

  offerToSend(label: string | false, isReady: boolean, isIdle: boolean) {
    this.#isIdle = isIdle;
    this.#now.hidden = !label || this.#unsent !== undefined || this.#isHeld;
    this.#now.disabled = !isReady;
    if (label) name(this.#now, label);
    this.#again.hidden = this.#unsent?.not_sent == null && !this.#isHeld && !(isIdle && this.#unsent === undefined);
  }

  show({ content, seq, unsent, held = false, replyTo }: Queued) {
    const text = textOf(content);
    const now = JSON.stringify([seq, text, unsent, held, replyTo]);
    if (now === this.#shown) return;
    this.#shown = now;
    this.#text = text;
    this.#unsent = unsent;
    this.#isHeld = held;
    const hasVerifiedSnapshot = !!replyTo?.has_snapshot && content[0]?.type === "image";
    const visibleContent = hasVerifiedSnapshot ? content.slice(1) : content;
    if (replyTo) {
      this.#reply.hidden = false;
      const thumbUrl = hasVerifiedSnapshot
        ? pictureSrc({ block: content[0]!, ref: { seq: 0, index: 0 }, key: "snapshot", by: "" })
        : "";
      const thumb = thumbUrl ? el("img", { class: "reply-thumb" }) : null;
      if (thumb) {
        thumb.src = thumbUrl;
        thumb.alt = "";
      }
      this.#reply.replaceChildren(icon("reply"), ...(thumb ? [thumb] : []), el("span", {}, replySummaryText(replyTo)));
      this.el.classList.add("has-reply");
    } else {
      this.#reply.hidden = true;
      this.#reply.replaceChildren();
      this.el.classList.remove("has-reply");
    }
    const others = visibleContent.filter((block) => block.type !== "text");
    const pictures = others.filter((block) => block.type === "image").length;
    const files = others.length - pictures;
    this.#say(this.#sent ?? this.#text);
    const state = unsent?.not_sent != null ? `Not sent. ${unsent.not_sent}` : null;
    const who = unsent?.not_sent == null && !held ? unsent?.waits_for : null;
    const waits = who == null ? "" : waitingFor(who);
    this.#waits.textContent = waits;
    const more = [state, pictures && count(pictures, "image"), files && count(files, "file")].filter(Boolean).join(" · ");
    this.#more = more;
    if (!this.#isAnswer) this.#note.textContent = more;
    this.#again.hidden = unsent?.not_sent == null && !held && !(this.#isIdle && unsent === undefined);
    this.#paused.hidden = !held;
    this.el.classList.toggle("held", held);
    this.el.classList.toggle("unsent", unsent?.not_sent != null);
    setIcon(this.#mark, unsent?.not_sent != null ? "failed" : held ? "paused" : "wait");
    if (state || held || waits) this.when(state || waits || "Paused");
    this.#showBusy();
  }

  #say(text: string) {
    patch(this.#said, [text]);
  }

  get isEditing(): boolean {
    return this.#field !== null && !this.el.classList.contains("late");
  }

  cancel() {
    this.#done(null);
  }

  finish() {
    const text = this.#field?.value ?? "";
    this.#done(text.trim() && text !== this.#began ? text : null);
  }

  fit() {
    const field = this.#field;
    if (!field) return;
    const { scrollTop } = field;
    field.style.height = "0";
    field.style.height = `${field.scrollHeight}px`;
    const isAtTheEnd = field.selectionEnd === field.value.length;
    field.scrollTop = isAtTheEnd ? field.scrollHeight : scrollTop;
  }

  taken(): boolean {
    if (this.#sent !== null) return (this.el.hidden = true);
    if (!this.#field) return false;
    if (!this.el.classList.contains("late")) this.#isTooLate(this.#field);
    return true;
  }

  settled(about: Settled["about"], ended: Settled["ended"]) {
    if (about === "edit") {
      if (ended === "taken") this.taken();
      return;
    }
    const [sent, isGone] = [this.#sent, this.el.hidden];
    this.#asks = false;
    this.#sent = null;
    this.#showBusy();
    if (sent === null) return;
    if (ended === "done") return void (isGone && this.#gone());
    this.#say(this.#text);
    this.el.hidden = false;
    this.#open(sent, !isGone && ended !== "taken");
    if (isGone || ended === "taken") this.taken();
  }

  #isTooLate(field: HTMLTextAreaElement) {
    this.el.classList.add("late");
    this.#changed();
    const copy = iconButton("copy", "Copy and close", () => {
      this.#send({ call: "copy", text: field.value });
      this.#gone();
    });
    field.before(el("p", { class: "tray-note" }, "The agent already received the original message."));
    this.#actions.replaceChildren(copy, iconButton("close", "Close", this.#gone));
  }

  #ask(call: Parameters<Send>[0]) {
    this.#send(call);
    this.#asks = true;
    this.#showBusy();
  }

  #showBusy() {
    const { busy, waits_for: who } = this.#unsent ?? { busy: false, waits_for: null };
    this.el.classList.toggle("sending", this.#asks || (busy && who === null));
    this.#again.disabled = this.#edit.disabled = this.#delete.disabled = this.#asks || busy;
  }

  #open(text: string, begins = true) {
    if (begins) this.#send({ call: "beginEdit", message: this.id });
    this.setPicked(false);
    const field = (this.#field = el("textarea", { label: "Message" }));
    this.#began = begins ? text : null;
    field.value = text;
    field.rows = 1;
    field.addEventListener("input", () => this.fit());
    field.addEventListener("keydown", (event) => {
      if (event.isComposing) return;
      if (event.key === "Escape") this.cancel();
      else if (event.key === "Enter" && !event.shiftKey && this.#enterSends()) this.#done(field.value);
      else return;
      event.preventDefault();
      event.stopPropagation();
    });
    const save = iconButton("done", "Save", () => this.#done(field.value));
    this.#said.replaceWith(field);
    this.el.classList.add("open");
    this.#actions.replaceChildren(save, this.#delete);
    field.setSelectionRange(field.value.length, field.value.length);
    this.fit();
    field.focus();
    this.#changed();
  }

  #close() {
    this.#field!.replaceWith(this.#said);
    this.el.classList.remove("open");
    this.#field = null;
    this.#actions.replaceChildren(...this.#buttons);
    this.#edit.focus();
    this.#changed();
  }

  #done(text: string | null) {
    if (!this.isEditing) return;
    this.#close();
    if (text === null) return this.#send({ call: "leaveEdit", message: this.id });
    this.#sent = text;
    this.#say(text);
    this.#ask({ call: "editMessage", message: this.id, text });
  }
}
