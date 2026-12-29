import { clock } from "../clock.ts";
import { el, icon, patch, setIcon } from "../dom.ts";
import { type ViewContext, drawParts } from "../item-view.ts";
import type { PlacedStep } from "../items.ts";
import { open as opens } from "../motion.ts";
import type { BackgroundTask, Printed, WorkflowProgress } from "../proto.ts";
import { drawCells } from "../step-view.ts";
import { lastOutput, lastStep, latest, running, stepLine } from "../formatters.ts";
import { WorkflowSteps } from "./workflow-steps.ts";

const STOPS_WITHIN_MS = 10_000;

export class TaskRow {
  readonly el: HTMLElement;
  #context: ViewContext;
  #task: BackgroundTask;
  #printed: Printed | null = null;
  #progress: WorkflowProgress | null = null;
  #steps: readonly PlacedStep[] = [];
  #mark: HTMLElement;
  #time = el("span", { class: "took" });
  #title: HTMLButtonElement;
  #latest = el("span", { class: "latest-line" });
  #when = el("span");
  #did = el("ol", { class: "steps in-columns" });
  #workflow: WorkflowSteps;
  #detail = el("div", { class: "detail" });
  #command = el("code", { class: "command" });
  #earlier = el("span");
  #last = el("span", { class: "last" });
  #tail = el("pre", { class: "tail" }, el("code", {}, this.#earlier, this.#last));
  #output: HTMLElement;

  constructor(task: BackgroundTask, context: ViewContext) {
    this.#task = task;
    this.#context = context;
    this.#workflow = new WorkflowSteps(context);
    this.#mark = el("span", { class: "mark", title: "Running in the background" });
    setIcon(this.#mark, task.helper === undefined ? "run" : "background");
    this.#title = el("button", { class: "title", title: task.subject, onclick: () => this.#toggle() }, task.subject);
    this.#title.setAttribute("aria-expanded", "false");
    this.#tail.tabIndex = 0;
    const bar = el("div", { class: "bar" }, this.#when, this.#stopButton());
    this.#output = el("div", { class: "output", hidden: true }, bar, this.#detail);
    this.el = el("li", { class: "task" }, this.#mark, this.#title, this.#latest, this.#time, icon("opens"), this.#output);
  }

  get id(): string {
    return this.#task.id;
  }

  get isOpen(): boolean {
    return !this.#output.hidden;
  }

  take(task: BackgroundTask) {
    this.#task = task;
  }

  show(latestOf: (helper: string) => readonly PlacedStep[]) {
    const { helper } = this.#task;
    this.#steps = helper === undefined ? [] : latestOf(helper);
    this.tick(clock());
  }

  hear(printed: Printed) {
    this.#printed = printed;
    this.#drawPrinted();
    this.tick(clock());
  }

  setWorkflow(progress: WorkflowProgress) {
    this.#progress = progress;
    if (this.#workflow.el.parentElement !== this.#detail) this.#detail.replaceChildren(this.#workflow.el);
    this.tick(clock());
  }

  tick(now: number) {
    const { since_ms: since, helper } = this.#task;
    const progress = this.#progress;
    const isOpen = !this.#output.hidden;
    const isCommand = helper === undefined && !progress;
    say(this.#time, since === undefined ? "" : running(now - since));
    setIcon(this.#mark, isCommand ? "run" : "background");
    this.el.classList.toggle("is-command", isCommand);
    this.el.classList.toggle("is-workflow", !!progress);
    this.el.classList.toggle("is-agents", !!(progress || helper));
    this.#detail.hidden = !(progress || helper || this.#printed);
    patch(this.#latest, isOpen ? [] : this.#latestThing(now));
    say(this.#when, progress ? progress.running : helper ? lastStep(this.#steps, now) : lastOutput(this.#printed, now));
    if (isOpen && progress) this.#workflow.show(progress, now);
    else if (isOpen && helper) this.#drawSteps(now);
  }

  #latestThing(now: number): (Node | string)[] {
    const { step, count } = this.#progress ?? {};
    if (step && count) return [el("span", { class: "of-step" }, `${step}, `), count];
    const last = this.#steps.at(-1);
    if (last) return drawParts(stepLine(last), this.#context.send);
    const said = latest(this.#printed, now);
    return said ? [said] : [];
  }

  #stopButton(): HTMLButtonElement {
    const { id, subject } = this.#task;
    const stop = el("button", { class: "button", label: `Stop ${subject}`, onclick: () => {
      this.#context.send({ call: "stopTask", task: id });
      stop.disabled = true;
      stop.textContent = "Stopping";
      setTimeout(() => {
        stop.disabled = false;
        stop.textContent = "Stop";
      }, STOPS_WITHIN_MS);
    } }, "Stop");
    return stop;
  }

  #toggle() {
    this.#context.keep(this.#title, () => {
      this.#output.hidden = !this.#output.hidden;
      this.#title.setAttribute("aria-expanded", String(!this.#output.hidden));
      this.#drawPrinted();
      this.tick(clock());
      if (!this.#output.hidden) opens(this.#output);
    });
  }

  #drawPrinted() {
    if (this.#output.hidden || !this.#printed || this.#progress || this.#task.helper) return;
    const { command, output } = this.#printed;
    const lastLine = output.lastIndexOf("\n") + 1;
    say(this.#command, command ?? "");
    say(this.#earlier, output.slice(0, lastLine));
    say(this.#last, output.slice(lastLine));
    this.#command.title = command ?? "";
    this.#command.hidden = command === null;
    this.#tail.hidden = !output;
    if (this.#tail.parentElement !== this.#detail) this.#detail.replaceChildren(this.#command, this.#tail);
  }

  #drawSteps(now: number) {
    patch(this.#did, this.#steps.map((step) => drawCells(step, now, this.#context.send)));
    if (this.#did.parentElement !== this.#detail) this.#detail.replaceChildren(this.#did);
  }
}

function say(where: HTMLElement, words: string) {
  if (where.textContent !== words) where.textContent = words;
}
