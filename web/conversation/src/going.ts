import { clock } from "./clock.ts";
import { el } from "./dom.ts";
import { TaskRow } from "./going/task-row.ts";
import type { ViewContext } from "./item-view.ts";
import type { Going, PlacedStep } from "./items.ts";
import { slide } from "./motion.ts";
import { ARE_SHOWN, Rest, isMany } from "./rest.ts";
import { type Mark, SubthreadRow, dot } from "./subthread-row.ts";
import type { BackgroundTask, Printed } from "./proto.ts";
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
  #subthreads = new Map<string, SubthreadRow>();
  #tasks = new Map<string, TaskRow>();
  #going: readonly Going[] = [];
  #background: readonly BackgroundTask[] = [];
  #rest = new Rest(() => this.#toggle());

  constructor(context: ViewContext) {
    this.#context = context;
  }

  update(going: readonly Going[], tasks: readonly BackgroundTask[]) {
    this.#going = going;
    drop(this.#subthreads, going.map(({ thread }) => thread));
    drop(this.#tasks, tasks.map(({ id }) => id));
    for (const { thread } of going) if (!this.#subthreads.has(thread)) this.#subthreads.set(thread, new SubthreadRow(thread, this.#context));
    for (const task of tasks) if (!this.#tasks.has(task.id)) this.#tasks.set(task.id, new TaskRow(task, this.#context));
    this.#background = tasks;
    this.#arrange();
    this.tick(clock());
  }

  showSteps(latestOf: (helper: string) => readonly PlacedStep[]) {
    for (const task of this.#background) this.#tasks.get(task.id)!.show(task, task.helper === undefined ? [] : latestOf(task.helper));
  }

  hear(task: string, printed: Printed) {
    this.#tasks.get(task)?.hear(printed);
  }

  tick(now: number) {
    for (const one of this.#going) {
      const isWaiting = one.state === "needs_you";
      const time = one.is_away ? "offline" : isWaiting ? "" : running(Date.now() - one.began_ms);
      this.#subthreads.get(one.thread)!.show({ title: one.title, mark: markOf(one), said: (isWaiting && one.asks) || "", device: one.device ?? "", facts: beside(one, time), pr: one.pr, isAway: one.is_away });
    }
    for (const row of this.#tasks.values()) row.tick(now);
  }

  #arrange() {
    const isLater = ({ state }: Going) => state === "later";
    const rows = (going: readonly Going[]) => going.map(({ thread }) => this.#subthreads.get(thread)!.el);
    const all = [...rows(this.#going.filter((one) => !isLater(one))), ...[...this.#tasks.values()].map((row) => row.el), ...rows(this.#going.filter(isLater))];
    const { opened } = this.#context;
    if (!isMany(all.length)) opened.delete(IS_OPEN);
    const isOpen = opened.has(IS_OPEN);
    const shown = isMany(all.length) && !isOpen ? all.slice(0, ARE_SHOWN) : all;
    const needYou = this.#going.filter(({ state }) => state === "needs_you").length;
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

function drop(rows: Map<string, { el: HTMLElement }>, left: string[]) {
  for (const id of rows.keys()) if (!left.includes(id)) rows.delete(id);
}
