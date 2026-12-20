import { clock } from "../clock.ts";
import { el, icon, iconButton } from "../dom.ts";
import type { ViewContext } from "../item-view.ts";
import { codeBlock } from "../markdown-view.ts";
import { open as opens } from "../motion.ts";
import type { BackgroundTask, Printed } from "../proto.ts";
import { isSilent, lastOutput, latest, running } from "../words.ts";

const STOPS_WITHIN_MS = 10_000;

export class TaskRow {
  readonly el: HTMLElement;
  #context: ViewContext;
  #task: BackgroundTask;
  #printed: Printed | null = null;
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

  hear(printed: Printed) {
    const before = this.#printed?.whole;
    this.#printed = printed;
    if (!this.#output.hidden && before !== printed.whole) this.#draw();
    this.tick(clock());
  }

  tick(now: number) {
    const { since_ms: since } = this.#task;
    const isOpen = !this.#output.hidden;
    this.#time.textContent = since === undefined ? "" : running(now - since);
    this.#latest.classList.toggle("printed", !isOpen && !isSilent(this.#printed, now));
    say(this.#latest, isOpen ? "" : (latest(this.#printed, now) ?? ""));
    say(this.#when, lastOutput(this.#printed, now));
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
    const shown = this.#printed && codeBlock(this.#printed.whole, "", this.#context.send);
    this.#output.replaceChildren(this.#when, ...(shown ? [shown] : []));
  }
}

function say(where: HTMLElement, words: string) {
  if (where.textContent !== words) where.textContent = words;
}
