import { clock } from "./clock.ts";
import { el, icon } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { codeBlock } from "./markdown-view.ts";
import { open as opens } from "./motion.ts";
import type { Live } from "./proto.ts";
import { spent } from "./time.ts";
import type { Task } from "./turns.ts";
import { initial, lastOutput, latestLine, silence, withoutColours } from "./words.ts";

type Heard = Extract<Live, { live: "background" }>;

const LINES = 20;
const STOPS_WITHIN_MS = 10_000;

export class Background {
  readonly el = el("ul", { class: "background", label: "Running in the background", hidden: true });
  #context: ViewContext;
  #rows = new Map<string, Row>();

  constructor(context: ViewContext) {
    this.#context = context;
  }

  update(tasks: readonly Task[]) {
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
      this.el.append(row.el);
    }
    this.el.hidden = !tasks.length;
    this.tick(clock());
  }

  hear(heard: Heard) {
    this.#rows.get(heard.task)?.hear(heard);
  }

  tick(now: number) {
    for (const row of this.#rows.values()) row.tick(now);
  }
}

class Row {
  readonly el: HTMLElement;
  #context: ViewContext;
  #task: Task;
  #heard: Heard | null = null;
  #time = el("span", { class: "took" });
  #button: HTMLButtonElement;
  #latest = el("p", { hidden: true });
  #output = el("div", { class: "output", hidden: true });

  constructor(task: Task, context: ViewContext) {
    this.#task = task;
    this.#context = context;
    const mark = el("span", { class: "mark", title: "Running in the background" }, icon("background"));
    const said = el("span", { class: "said", title: task.subject }, task.subject);
    this.#button = el("button", { class: "act", onclick: () => this.#toggle() }, said, icon("opens"));
    this.#button.disabled = true;
    const stop = el("button", { class: "button", title: `Stop ${task.subject}`, onclick: () => {
      context.send({ call: "stopTask", task: task.id });
      stop.disabled = true;
      setTimeout(() => (stop.disabled = false), STOPS_WITHIN_MS);
    } }, "Stop");
    this.el = el("li", {}, mark, this.#button, this.#time, stop, this.#latest, this.#output);
  }

  hear(heard: Heard) {
    const { command, output } = this.#heard ?? {};
    this.#heard = heard;
    if (this.#button.disabled) {
      this.#button.disabled = false;
      this.#button.setAttribute("aria-expanded", "false");
    }
    if (!this.#output.hidden && (command !== heard.command || output !== heard.output)) this.#draw();
    this.tick(clock());
  }

  tick(now: number) {
    this.#time.textContent = spent(now - this.#task.since);
    if (!this.#heard) return;
    const { output, last_output_ms: last } = this.#heard;
    const silent = silence(last ?? this.#task.since, now);
    const line = this.#output.hidden && !silent ? latestLine(output) : "";
    const said = line || (this.#output.hidden && silent ? initial(silent) : lastOutput(last, now));
    this.#latest.hidden = false;
    this.#latest.classList.toggle("printed", line !== "");
    if (this.#latest.textContent !== said) this.#latest.textContent = said;
  }

  #toggle() {
    this.#context.keep(this.#button, () => {
      this.#output.hidden = !this.#output.hidden;
      this.#button.setAttribute("aria-expanded", String(!this.#output.hidden));
      this.tick(clock());
      if (this.#output.hidden) return;
      this.#draw();
      opens(this.#output);
    });
  }

  #draw() {
    const { command, output } = this.#heard!;
    const lines = withoutColours(output).trimEnd().split("\n").slice(-LINES);
    const box = codeBlock([`$ ${command.trim()}`, ...lines].join("\n").trimEnd(), "", this.#context.send);
    this.#output.replaceChildren(box);
  }
}
