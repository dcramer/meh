import { clock, clockElsewhere } from "./clock.ts";
import { el } from "./dom.ts";
import { TaskRow } from "./going/task-row.ts";
import type { ViewContext } from "./item-view.ts";
import type { Going, PlacedStep } from "./items.ts";
import { slide } from "./motion.ts";
import { ARE_SHOWN, Rest, isMany } from "./rest.ts";
import { type Mark, SubthreadRow, dot } from "./subthread-row.ts";
import type { BackgroundTask, Printed, WorkflowProgress } from "./proto.ts";
import { beside, running } from "./words.ts";

const IS_OPEN = "going";

function markOf({ state, is_working, is_away }: Going): Mark {
  if (state === "needs_you") return is_working ? "needsYouAndRuns" : "needsYou";
  if (state === "later") return "later";
  return is_working || is_away ? "running" : "background";
}

export class GoingBox {
  readonly el = el("ul", { class: "going", label: "Still going", hidden: true });
  #context: ViewContext;
  #subthreads: { now: Going; row: SubthreadRow }[] = [];
  #tasks: TaskRow[] = [];
  #rest = new Rest(() => this.#toggle());

  constructor(context: ViewContext) {
    this.#context = context;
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
    const rows = (areLater: boolean) => this.#subthreads.filter(({ now }) => (now.state === "later") === areLater).map(({ row }) => row.el);
    const all = [...rows(false), ...this.#tasks.map(({ el }) => el), ...rows(true)];
    const { opened } = this.#context;
    if (!isMany(all.length)) opened.delete(IS_OPEN);
    const isOpen = opened.has(IS_OPEN);
    const shown = isMany(all.length) && !isOpen ? all.slice(0, ARE_SHOWN) : all;
    const needYou = this.#subthreads.filter(({ now }) => now.state === "needs_you").length;
    if (isMany(all.length)) this.#rest.show(`${all.length - shown.length} more`, isOpen, needYou > shown.length ? dot("needs-you", "Needs you") : null);
    const next = isMany(all.length) ? [...shown, this.#rest.el] : shown;
    const now = [...this.el.children] as HTMLElement[];
    if (next.length === now.length && next.every((node, i) => node === now[i])) return;
    slide(now.filter((node) => next.includes(node)), () => {
      for (const node of now) if (!next.includes(node)) node.remove();
      next.forEach((node, i) => this.el.children[i] !== node && this.el.insertBefore(node, this.el.children[i] ?? null));
      this.el.hidden = !next.length;
    });
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#rest.el, () => {
      if (!opened.delete(IS_OPEN)) opened.add(IS_OPEN);
      this.#arrange();
    });
    this.#rest.focus();
  }
}
