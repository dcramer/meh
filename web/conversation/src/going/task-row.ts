import { clock } from "../clock.ts";
import { el, icon, iconButton } from "../dom.ts";
import type { ViewContext } from "../item-view.ts";
import { codeBlock } from "../markdown-view.ts";
import { open as opens } from "../motion.ts";
import type { BackgroundTask, Live } from "../proto.ts";
import { initial, lastOutput, latestLine, running, silence, withoutColours } from "../words.ts";

export type Heard = Extract<Live, { live: "background" }>;

const LINES = 20;
const STOPS_WITHIN_MS = 10_000;

export class TaskRow {
  readonly el: HTMLElement;
  #context: ViewContext;
  #task: BackgroundTask;
  #heard: Heard | null = null;
  #time = el("span", { class: "took" });
  #title: HTMLButtonElement;
  #latest = el("span", { class: "latest-line" });
  #when = el("p");
  #output = el("div", { class: "output", hidden: true });

  constructor(task: BackgroundTask, context: ViewContext) {
    this.#task = task;
    this.#context = context;
    const mark = el("span", { class: "mark", title: "Running in the background" }, icon("background"));
    this.#title = el("button", { class: "title", title: task.subject, onclick: () => this.#toggle() }, task.subject);
    this.#title.setAttribute("aria-expanded", "false");
    const stop = iconButton("stop", `Stop ${task.subject}`, () => {
      context.send({ call: "stopTask", task: task.id });
      stop.disabled = true;
      setTimeout(() => (stop.disabled = false), STOPS_WITHIN_MS);
    });
    this.el = el("li", { class: "task" }, mark, this.#title, this.#latest, stop, this.#time, icon("opens"), this.#output);
  }

  hear(heard: Heard) {
    const { command, output } = this.#heard ?? {};
    this.#heard = heard;
    if (!this.#output.hidden && (command !== heard.command || output !== heard.output)) this.#draw();
    this.tick(clock());
  }

  tick(now: number) {
    const { since_ms: since } = this.#task;
    this.#time.textContent = since === undefined ? "" : running(now - since);
    const isOpen = !this.#output.hidden;
    const last = this.#heard?.last_output_ms ?? null;
    const silent = last === null ? "" : silence(last, now);
    const line = isOpen || silent ? "" : latestLine(this.#heard?.output ?? "");
    this.#latest.classList.toggle("printed", line !== "");
    say(this.#latest, isOpen ? "" : initial(silent) || line);
    say(this.#when, lastOutput(last, now));
  }

  #toggle() {
    this.#context.keep(this.#title, () => {
      this.#output.hidden = !this.#output.hidden;
      this.#title.setAttribute("aria-expanded", String(!this.#output.hidden));
      this.tick(clock());
      if (this.#output.hidden) return;
      this.#draw();
      opens(this.#output);
    });
  }

  #draw() {
    if (!this.#heard) return this.#output.replaceChildren(this.#when);
    const { command, output } = this.#heard;
    const lines = withoutColours(output).trimEnd().split("\n").slice(-LINES);
    const box = codeBlock([`$ ${command.trim()}`, ...lines].join("\n").trimEnd(), "", this.#context.send);
    this.#output.replaceChildren(this.#when, box);
  }
}

function say(where: HTMLElement, words: string) {
  if (where.textContent !== words) where.textContent = words;
}
