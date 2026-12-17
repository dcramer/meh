import { el, icon } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { codeBlock } from "./markdown-view.ts";
import { open as opens } from "./motion.ts";
import type { Live } from "./proto.ts";
import { spent } from "./time.ts";
import type { Task } from "./turns.ts";
import { lastOutput, silence, withoutColours } from "./words.ts";

type Heard = Extract<Live, { live: "background" }>;

const LINES = 20;

export class Background {
  readonly el = el("div", { class: "background", label: "Running in the background", hidden: true });
  #context: ViewContext;
  #tasks: readonly Task[] = [];
  #count = el("span", { class: "said" });
  #countTime = el("span", { class: "took" });
  #all: HTMLButtonElement;
  #list = el("ol", { class: "steps" });
  #rows = new Map<string, Row>();
  #open = false;

  constructor(context: ViewContext) {
    this.#context = context;
    this.#all = el("button", { class: "act", onclick: () => this.#toggle() }, this.#count, this.#countTime, icon("opens"));
    const mark = el("span", { class: "mark", title: "Running in the background" }, icon("background"));
    this.el.append(el("div", { class: "entry line" }, mark, el("div", {}, this.#all, this.#list)));
  }

  update(tasks: readonly Task[]) {
    this.#tasks = tasks;
    const ids = new Set(tasks.map((task) => task.id));
    for (const [id, row] of this.#rows) {
      if (ids.has(id)) continue;
      row.el.remove();
      this.#rows.delete(id);
    }
    for (const task of tasks) {
      if (this.#rows.has(task.id)) continue;
      const row = new Row(task, this.#context);
      this.#rows.set(task.id, row);
      this.#list.append(row.el);
    }
    if (tasks.length < 2) this.#open = false;
    this.#draw();
    this.tick(Date.now());
  }

  hear(heard: Heard) {
    this.#rows.get(heard.task)?.hear(heard);
  }

  tick(now: number) {
    if (!this.#tasks.length) return;
    this.#countTime.textContent = spent(now - Math.min(...this.#tasks.map((task) => task.since)));
    for (const row of this.#rows.values()) row.tick(now);
  }

  #toggle() {
    this.#context.keep(this.#all, () => {
      this.#open = !this.#open;
      this.#draw();
      if (this.#open) opens(this.#list);
    });
  }

  #draw() {
    const several = this.#tasks.length > 1;
    this.el.hidden = !this.#tasks.length;
    this.#all.hidden = !several;
    this.#all.setAttribute("aria-expanded", String(this.#open));
    this.#count.textContent = `${this.#tasks.length} running in the background`;
    this.#list.hidden = several && !this.#open;
    this.#list.classList.toggle("inside", several);
  }
}

class Row {
  readonly el: HTMLElement;
  #context: ViewContext;
  #task: Task;
  #heard: Heard | null = null;
  #time = el("span", { class: "took" });
  #silence = el("span", { class: "took" });
  #button: HTMLButtonElement;
  #output = el("div");
  #last = el("span");
  #details: HTMLElement;

  constructor(task: Task, context: ViewContext) {
    this.#task = task;
    this.#context = context;
    const said = el("span", { class: "said", title: task.subject }, task.subject);
    this.#button = el("button", { class: "act", onclick: () => this.#toggle() }, said, this.#time, this.#silence, icon("opens"));
    this.#button.disabled = true;
    const stop = el("button", { class: "button", title: `Stop ${task.subject}`, onclick: () => {
      context.send({ call: "stopTask", task: task.id });
      stop.disabled = true;
      setTimeout(() => (stop.disabled = false), 10_000);
    } }, "Stop");
    this.#details = el("div", { class: "output", hidden: true }, el("div", { class: "last" }, this.#last, stop), this.#output);
    this.el = el("li", {}, this.#button, this.#details);
  }

  hear(heard: Heard) {
    const { command, output } = this.#heard ?? {};
    this.#heard = heard;
    if (this.#button.disabled) {
      this.#button.disabled = false;
      this.#button.setAttribute("aria-expanded", "false");
    }
    if (!this.#details.hidden && (command !== heard.command || output !== heard.output)) this.#draw();
    this.tick(Date.now());
  }

  tick(now: number) {
    this.#time.textContent = spent(now - this.#task.since);
    if (!this.#heard) return;
    const last = this.#heard.last_output_ms;
    this.#silence.textContent = silence(last ?? this.#task.since, now);
    this.#last.textContent = lastOutput(last, now);
  }

  #toggle() {
    this.#context.keep(this.#button, () => {
      this.#details.hidden = !this.#details.hidden;
      this.#button.setAttribute("aria-expanded", String(!this.#details.hidden));
      if (this.#details.hidden) return;
      this.#draw();
      opens(this.#details);
    });
  }

  #draw() {
    const { command, output } = this.#heard!;
    const lines = withoutColours(output).trimEnd().split("\n").slice(-LINES);
    const box = codeBlock([`$ ${command.trim()}`, ...lines].join("\n").trimEnd(), "", this.#context.send);
    this.#output.replaceChildren(box);
  }
}
