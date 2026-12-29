import { el, icon, iconButton } from "../dom.ts";
import type { Send } from "../markdown-view.ts";
import type { Goal } from "../proto.ts";
import { setAgo } from "../formatters.ts";
import { Drawer } from "./drawer.ts";

const LONGEST = 4096;

export class GoalRow {
  readonly el: HTMLElement;
  readonly drawer: Drawer | null = null;
  #send: Send;
  #changed: () => void;
  #goal: Goal | null = null;
  #shown = "";
  #field: HTMLTextAreaElement | null = null;
  #before = "";
  #mark = el("span", { class: "mark" });
  #said = el("p", { class: "tray-said" });
  #note = el("p", { class: "tray-note" });
  #resume: HTMLButtonElement;
  #whole = el("p", { class: "goal-whole" });
  #about = el("p", { class: "goal-about" });
  #words: HTMLElement;
  #actions: HTMLElement;
  #edit: HTMLButtonElement;
  #buttons: HTMLButtonElement[];

  constructor(send: Send, isOneLine: boolean, changed: () => void) {
    this.#send = send;
    this.#changed = changed;
    this.#resume = el("button", { class: "button", onclick: () => this.#ask("resumeGoal") }, "Resume");
    const label = el("span", { class: "goal-label" }, "Goal");
    if (!isOneLine) label.setAttribute("aria-hidden", "true");
    const head = el("div", { class: "goal-line" }, label, this.#said);
    const line = el("div", { class: "tray-words" }, head, this.#note);
    if (!isOneLine) {
      this.#words = line;
      this.#edit = iconButton("edit", "Edit the goal", () => this.#open());
      this.#buttons = [this.#resume, this.#edit, iconButton("close", "Clear the goal", () => this.#ask("clearGoal"))];
      this.#actions = el("div", { class: "tray-actions" }, ...this.#buttons);
      this.el = el("div", { class: "goal", hidden: true }, this.#mark, line, this.#actions);
      this.el.setAttribute("role", "group");
      this.el.setAttribute("aria-label", "Goal");
      return;
    }
    const button = el("button", { class: "goal", hidden: true, onclick: () => this.drawer!.open() }, this.#mark, line, icon("opens"));
    this.#resume.classList.add("main");
    this.#edit = el("button", { class: "button", onclick: () => this.#open() }, "Edit");
    this.#buttons = [el("button", { class: "button", onclick: () => this.#ask("clearGoal") }, "Clear"), this.#edit, this.#resume];
    this.#actions = el("div", { class: "goal-actions" }, ...this.#buttons);
    this.#words = el("div", { class: "goal-words" }, this.#whole, this.#about);
    this.el = button;
    this.drawer = new Drawer("Goal", button, el("header", {}, el("h2", {}, "Goal")), el("div", { class: "goal-sheet" }, this.#words, this.#actions), () => this.cancel(), changed);
  }

  get isShown(): boolean {
    return this.#goal !== null;
  }

  get isBusy(): boolean {
    return this.#field !== null || !!this.drawer?.isOpen;
  }

  show(goal: Goal | null) {
    const now = JSON.stringify(goal);
    if (now === this.#shown) return this.#tellTime();
    this.#shown = now;
    if (this.#field && goal?.id !== this.#goal?.id) this.#close();
    this.#goal = goal;
    this.el.hidden = !goal;
    if (!goal) {
      this.drawer?.close();
      return this.#changed();
    }
    const { text, note, needs_you, can_resume } = goal;
    this.el.classList.toggle("has-note", note !== null);
    this.el.classList.toggle("can-resume", can_resume);
    this.#mark.replaceChildren(needs_you ? el("span", { class: "needs-you" }) : icon("goal"));
    this.#said.textContent = this.#whole.textContent = text;
    this.#note.textContent = note ?? "";
    this.#resume.hidden = !can_resume;
    this.#tellTime();
    this.#changed();
  }

  cancel() {
    if (this.#field) this.#close();
    else this.drawer?.close();
  }

  fit() {
    const field = this.#field;
    if (!field) return;
    field.style.height = "0";
    field.style.height = `${field.scrollHeight}px`;
  }

  #tellTime() {
    if (!this.#goal) return;
    const about = setAgo(this.#goal, Date.now());
    if (!this.drawer) this.#said.title = about;
    this.#about.textContent = this.#goal.note ?? about;
  }

  #ask(call: "resumeGoal" | "clearGoal") {
    if (this.#field) this.#close();
    this.drawer?.close();
    if (this.#goal) this.#send({ call, goal: this.#goal.id });
  }

  #open() {
    const field = (this.#field = el("textarea", { label: "Goal" }));
    field.value = this.#before = this.#goal!.text;
    field.rows = 1;
    field.maxLength = LONGEST;
    field.addEventListener("input", () => this.fit());
    field.addEventListener("keydown", (event) => {
      if (event.isComposing) return;
      if (event.key === "Escape") this.#close();
      else if (event.key === "Enter" && !event.shiftKey && !this.drawer) this.#save();
      else return;
      event.preventDefault();
      event.stopPropagation();
    });
    this.el.classList.add("open");
    if (this.drawer) {
      this.#words.replaceChildren(field);
      this.#actions.replaceChildren(el("button", { class: "button", onclick: () => this.#close() }, "Cancel"), el("button", { class: "button main", onclick: () => this.#save() }, "Save"));
    } else {
      this.#said.replaceWith(field);
      this.#actions.replaceChildren(iconButton("done", "Save", () => this.#save()), this.#buttons.at(-1)!);
    }
    field.setSelectionRange(field.value.length, field.value.length);
    this.fit();
    field.focus();
    this.#changed();
  }

  #close() {
    const field = this.#field!;
    const { activeElement: focused } = document;
    const hadFocus = document.hasFocus() && (field === focused || this.#actions.contains(focused));
    this.#field = null;
    this.el.classList.remove("open");
    if (this.drawer) this.#words.replaceChildren(this.#whole, this.#about);
    else field.replaceWith(this.#said);
    this.#actions.replaceChildren(...this.#buttons);
    if (hadFocus) this.#edit.focus({ preventScroll: true });
    this.#changed();
  }

  #save() {
    const text = this.#field!.value.trim();
    const goal = this.#goal!;
    this.#close();
    this.drawer?.close();
    if (text && text !== this.#before) this.#send({ call: "editGoal", goal: goal.id, text });
  }
}
