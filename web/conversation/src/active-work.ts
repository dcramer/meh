import { clock, clockElsewhere } from "./clock.ts";
import { el } from "./dom.ts";
import { TaskRow } from "./active-work/task-row.ts";
import type { ViewContext } from "./item-view.ts";
import type { Going, PlacedStep } from "./items.ts";
import { slide } from "./motion.ts";
import { Rest, SUBTHREADS_SHOWN } from "./overflow-toggle.ts";
import { type Mark, SubthreadRow, dot } from "./subthread-row.ts";
import type { BackgroundTask, Printed, WorkflowProgress } from "./proto.ts";
import { beside, running } from "./formatters.ts";

const IS_OPEN = "going";

function markOf({ state, is_working }: Going): Mark {
  if (state === "needs_you") return is_working ? "needsYouAndRuns" : "needsYou";
  if (state === "later") return "later";
  return "running";
}

export class GoingBox {
  readonly el = el("div", { class: "going-box", hidden: true });
  #context: ViewContext;
  #subthreads: { now: Going; row: SubthreadRow }[] = [];
  #tasks: TaskRow[] = [];
  #list = el("ul", { class: "going", label: "Active work" });
  #rest = new Rest(() => this.#toggle());

  constructor(context: ViewContext) {
    this.#context = context;
  }

  clear() {
    this.#subthreads = [];
    this.#tasks = [];
    this.#list.replaceChildren();
    this.el.replaceChildren();
    this.el.hidden = true;
  }

  update(going: readonly Going[], tasks: readonly BackgroundTask[]) {
    const subthreads = this.#subthreads;
    this.#subthreads = going.map((now) => ({ now, row: subthreads.find((one) => one.now.thread === now.thread)?.row ?? new SubthreadRow(now.thread, this.#context) }));
    this.#tasks = this.#tasks.filter(({ id }) => tasks.some((task) => task.id === id));
    for (const task of tasks) {
      const known = this.#tasks.find(({ id }) => id === task.id);
      if (known) known.take(task);
      else this.#tasks.push(new TaskRow(task, this.#context));
    }
    this.#arrange();
    this.tick(clock());
  }

  showSteps(latestOf: (helper: string) => readonly PlacedStep[]) {
    for (const row of this.#tasks) row.show(latestOf);
  }

  hear(task: string, printed: Printed) {
    this.#tasks.find(({ id }) => id === task)?.hear(printed);
  }

  setWorkflow(task: string, progress: WorkflowProgress) {
    this.#tasks.find(({ id }) => id === task)?.setWorkflow(progress);
  }

  tick(now: number) {
    for (const { now: one, row } of this.#subthreads) {
      const isWaiting = one.state === "needs_you";
      const time = one.is_away ? "offline" : isWaiting ? "" : running(clockElsewhere() - one.began_ms);
      row.show({ title: one.title, mark: markOf(one), said: (isWaiting && one.asks) || "", project: one.project ?? "", device: one.device ?? "", facts: beside(one, time), pr: one.pr, isAway: one.is_away });
    }
    for (const row of this.#tasks) row.tick(now);
  }

  #arrange() {
    const focused = document.activeElement instanceof HTMLElement && this.el.contains(document.activeElement) ? document.activeElement : null;
    const urgent = this.#subthreads.filter(({ now }) => now.state === "needs_you");
    const working = this.#subthreads.filter(({ now }) => now.state !== "needs_you" && now.state !== "later");
    const later = this.#subthreads.filter(({ now }) => now.state === "later");
    const all = [
      ...urgent.map(({ row }) => row.el),
      ...working.map(({ row }) => row.el),
      ...this.#tasks.map(({ el }) => el),
      ...later.map(({ row }) => row.el),
    ];
    this.#arrangeList(all, urgent.length);
    if (all.length) {
      if (this.#list.parentElement !== this.el) this.el.replaceChildren(this.#list);
    } else {
      this.el.replaceChildren();
    }
    this.el.hidden = !all.length;
    if (focused && this.el.contains(focused) && document.activeElement !== focused) focused.focus({ preventScroll: true });
  }

  #arrangeList(all: HTMLElement[], needYou: number) {
    const { opened } = this.#context;
    const isOver = all.length > SUBTHREADS_SHOWN;
    if (!isOver) opened.delete(IS_OPEN);
    const isOpen = opened.has(IS_OPEN);
    const shown = isOver && !isOpen ? all.slice(0, SUBTHREADS_SHOWN) : all;
    if (isOver) this.#rest.show(`${all.length - shown.length} more`, isOpen, needYou > shown.length ? dot("needs-you", "Needs you") : null);
    const next = isOver ? [...shown, this.#rest.el] : shown;
    const now = [...this.#list.children] as HTMLElement[];
    if (next.length === now.length && next.every((node, i) => node === now[i])) return;
    slide(now.filter((node) => next.includes(node)), () => {
      for (const node of now) if (!next.includes(node)) node.remove();
      next.forEach((node, i) => this.#list.children[i] !== node && this.#list.insertBefore(node, this.#list.children[i] ?? null));
    });
  }

  #toggle() {
    const { opened, keep } = this.#context;
    const isOpening = !opened.has(IS_OPEN);
    keep(this.#rest.el, () => {
      if (isOpening) opened.add(IS_OPEN);
      else opened.delete(IS_OPEN);
      this.#arrange();
    }, isOpening);
    this.#rest.focus();
  }
}
