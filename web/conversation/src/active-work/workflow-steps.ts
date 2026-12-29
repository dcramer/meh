import { clock } from "../clock.ts";
import { el, icon, patch } from "../dom.ts";
import { type ViewContext, drawParts } from "../item-view.ts";
import type { WorkflowAgent, WorkflowProgress, WorkflowStep } from "../proto.ts";
import { ARE_SHOWN, isMany } from "../overflow-toggle.ts";
import { count } from "../time.ts";
import { agentActivity, modelName, running } from "../formatters.ts";

type Mark = Parameters<typeof icon>[0];
type Row = { key?: string; mark?: Mark; name: string; detail?: Node[]; time?: string; isOpen?: boolean; is?: string };

export class WorkflowSteps {
  readonly el: HTMLElement;
  #context: ViewContext;
  #progress: WorkflowProgress | null = null;
  #opened = new Map<string, boolean>();
  #tallest = 0;

  constructor(context: ViewContext) {
    this.#context = context;
    this.el = el("ol", { class: "workflow", onclick: ({ target }) => {
      const button = (target as Element).closest<HTMLElement>("button[data-key]");
      if (button) this.#toggle(button);
    } });
  }

  show(progress: WorkflowProgress, now: number) {
    this.#progress = progress;
    this.draw(now);
  }

  draw(now: number) {
    if (!this.#progress) return;
    const { activeElement } = document;
    const focused = activeElement instanceof HTMLElement && this.el.contains(activeElement) ? activeElement.dataset.key : undefined;
    patch(this.el, this.#progress.steps.flatMap((step, at) => this.#drawStep(step, `${at}`, now)));
    if (focused !== undefined && !this.el.contains(document.activeElement)) (this.#button(focused) ?? this.#button(focused.split("/")[0]!))?.focus();
    this.#tallest = Math.max(this.#tallest, this.el.offsetHeight);
    this.el.style.minHeight = `${this.#tallest}px`;
  }

  #button(key: string): HTMLElement | undefined {
    return [...this.el.querySelectorAll<HTMLElement>("button")].find((button) => button.dataset.key === key);
  }

  #toggle(button: HTMLElement) {
    const key = button.dataset.key!;
    this.#context.keep(button, () => {
      this.#opened.set(key, button.getAttribute("aria-expanded") !== "true");
      this.#tallest = 0;
      this.el.style.minHeight = "";
      this.draw(clock());
    });
  }

  #drawStep(step: WorkflowStep, key: string, now: number): HTMLElement[] {
    const { name, total, done, failed, is_over: isOver = false } = step;
    if (!total) return [drawRow({ mark: "pending", name, detail: [text(isOver ? "Skipped" : "Not started")], is: "over" })];
    const isOpen = this.#opened.get(key) ?? done < total;
    const counted = isOver ? count(total, "agent") : `${done} of ${total} done`;
    const detail = [text(failed ? `${counted}, ${failed} failed` : counted)];
    const head = drawRow({ key, mark: !isOver ? "doing" : failed === total ? "failed" : "done", name, detail, time: time(step, now), isOpen, is: isOver ? "over" : "" });
    return isOpen ? [head, ...this.#drawAgents(step, key, now)] : [head];
  }

  #drawAgents({ agents, total, done, failed: broke, running: run }: WorkflowStep, key: string, now: number): HTMLElement[] {
    const which = (status: WorkflowAgent["status"]) => agents.filter((agent) => agent.status === status);
    const [active, failed, finished] = [which("running"), which("failed"), which("done")];
    const draw = (all: WorkflowAgent[]) => all.flatMap((agent) => this.#drawAgent(agent, `${key}/${agent.id}`, now));
    const fold = (what: string, name: string, all: WorkflowAgent[], of: number, mark?: Mark): HTMLElement[] => {
      if (!of) return [];
      const its = `${key}/${what}`;
      const isOpen = this.#opened.get(its) ?? false;
      const head = drawRow({ key: all.length ? its : undefined, mark, name, isOpen, is: "agent over" });
      const missing = of - all.length;
      return isOpen ? [head, ...draw(all), ...(missing > 0 && all.length ? [drawRow({ name: `${missing} more`, is: "agent over" })] : [])] : [head];
    };
    const shown = isMany(run) ? active.slice(0, ARE_SHOWN) : active;
    const waiting = total - done - run;
    return [
      ...draw(shown),
      ...fold("running", `${run - shown.length} more running`, active.slice(shown.length), run - shown.length),
      ...(waiting > 0 ? [drawRow({ mark: "pending", name: `${waiting} not started`, is: "agent over" })] : []),
      ...draw(failed),
      ...fold("done", `${done - broke} done`, finished, done - broke, "done"),
    ];
  }

  #drawAgent(agent: WorkflowAgent, key: string, now: number): HTMLElement[] {
    const { send, profile, names } = this.#context;
    const { status, prompt, activity, model } = agent;
    const active = status === "running";
    const isOpen = active && (this.#opened.get(key) ?? false);
    const by = model ? modelName(model, profile, names) : "";
    const doing = activity ? drawParts(agentActivity(activity), send) : [];
    const mark = active ? "doing" : status === "failed" ? "failed" : "done";
    const row = drawRow({ key: active && (by || prompt || activity) ? key : undefined, mark, name: agent.name, detail: active && !isOpen ? doing : [text(by)], time: time(agent, now), isOpen, is: active ? "agent" : "agent over" });
    if (!isOpen) return [row];
    const told = [prompt && el("p", { class: "prompt" }, prompt), doing.length > 0 && el("p", {}, ...doing)];
    return [row, el("li", { class: "about" }, ...told)];
  }
}

const text = (words: string) => document.createTextNode(words);

const time = ({ began_ms: began, ended_ms: ended }: WorkflowStep | WorkflowAgent, now: number) => (began === undefined ? "" : running((ended ?? now) - began));

function drawRow({ key, mark, name, detail = [], time = "", isOpen = false, is = "" }: Row): HTMLElement {
  const title = key === undefined ? el("span", { class: "name", title: name }, name) : el("button", { class: "name", title: name, key }, name);
  if (key !== undefined) title.setAttribute("aria-expanded", String(isOpen));
  return el("li", { class: is }, el("span", { class: "mark" }, mark && icon(mark)), title, el("span", { class: "activity" }, ...detail), el("span", { class: "took" }, time), key !== undefined && icon("opens"));
}
