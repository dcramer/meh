import { el, icon } from "./dom.ts";
import { spent } from "./time.ts";
import type { Task } from "./turns.ts";

export class Background {
  readonly el = el("div", { class: "background", label: "Running in the background", hidden: true });
  #tasks: readonly Task[] = [];
  #count = el("span", { class: "said" });
  #countTime = el("span", { class: "took" });
  #all = el("button", { class: "act", onclick: () => this.#toggle() }, this.#count, this.#countTime, icon("opens"));
  #line = el("div", { class: "entry line", title: "Running in the background" }, el("span", { class: "mark" }, icon("background")));
  #said = el("div");
  #list = el("ol", { class: "steps" });
  #rows = new Map<string, Row>();
  #open = false;

  constructor() {
    this.#line.append(this.#said);
    this.#said.append(this.#all, this.#list);
    this.el.append(this.#line);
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
      const row = new Row(task);
      this.#rows.set(task.id, row);
      this.#list.append(row.el);
    }
    if (tasks.length < 2) this.#open = false;
    this.#draw();
    this.tick(Date.now());
  }

  tick(now: number) {
    const [first] = this.#tasks;
    if (!first) return;
    this.#countTime.textContent = spent(now - Math.min(...this.#tasks.map((task) => task.since)));
    for (const row of this.#rows.values()) row.tick(now);
  }

  #toggle() {
    this.#open = !this.#open;
    this.#draw();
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
  #since: number;
  #time = el("span", { class: "took" });

  constructor(task: Task) {
    this.#since = task.since;
    this.el = el("li", {}, el("span", { class: "act" }, el("span", { class: "said", title: task.subject }, task.subject), this.#time));
  }

  tick(now: number) {
    this.#time.textContent = spent(now - this.#since);
  }
}
