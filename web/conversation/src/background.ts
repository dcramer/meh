import { el, icon } from "./dom.ts";
import type { BackgroundTask } from "./proto.ts";

export class Background {
  readonly el = el("div", { class: "background", label: "Running in the background", hidden: true });
  #drawn = new Map<string, HTMLElement>();

  update(tasks: readonly BackgroundTask[]) {
    const ids = new Set(tasks.map((task) => task.id));
    for (const [id, line] of this.#drawn) {
      if (ids.has(id)) continue;
      line.remove();
      this.#drawn.delete(id);
    }
    for (const task of tasks) {
      if (this.#drawn.has(task.id)) continue;
      const line = el("div", { class: "entry line" }, el("span", { class: "mark" }, icon("running")), el("div", {}, `In the background: ${task.subject}`));
      this.#drawn.set(task.id, line);
      this.el.append(line);
    }
    this.el.hidden = this.#drawn.size === 0;
  }
}
