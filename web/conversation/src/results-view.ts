import { el } from "./dom.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import { type Item, type ItemOf, type Result, shownResults } from "./items.ts";
import { type Mark, SubthreadRow } from "./subthread-row.ts";
import type { Id, SubthreadEnd } from "./proto.ts";
import { Rest, SUBTHREADS_SHOWN } from "./overflow-toggle.ts";
import { took } from "./formatters.ts";

const MARKS: Record<SubthreadEnd, Mark> = { finished: "done", stopped: "stopped", failed: "failed" };

export class ResultsView implements ItemView {
  readonly el: HTMLElement;
  #list = el("ul", { class: "subthreads", label: "Subthreads" });
  #context: ViewContext;
  #rows = new Map<Id, SubthreadRow>();
  #item: ItemOf<"subthreads">;
  #rest = new Rest(() => this.#toggle());

  constructor(item: ItemOf<"subthreads">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.el = row(item, this.#list);
    this.update(item);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"subthreads">;
    const all = shownResults(this.#item);
    const isOver = all.length > SUBTHREADS_SHOWN;
    const isOpen = this.#context.opened.has(this.#key);
    const results = isOver && !isOpen ? mostTelling(all) : all;
    for (const result of results) this.#row(result).show({ title: result.title, mark: MARKS[result.end], said: result.said, project: result.now?.project ?? null, profile: result.now?.profile ?? null, device: result.now?.device ?? null, time: took(result.tookMs), pr: result.now?.pr ?? null, shown: result.shown });
    const rows = results.map((result) => this.#row(result).el);
    if (isOver) {
      this.#rest.show(`${all.length - results.length} more`, isOpen);
      rows.push(this.#rest.el);
    }
    const isSame = rows.length === this.#list.children.length && rows.every((row, i) => row === this.#list.children[i]);
    if (!isSame) this.#list.replaceChildren(...rows);
  }

  get #key(): string {
    return `results ${this.#item.key}`;
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#list, () => {
      if (!opened.delete(this.#key)) opened.add(this.#key);
      this.update(this.#item);
    });
    this.#rest.focus();
  }

  #row({ thread }: Result): SubthreadRow {
    let row = this.#rows.get(thread);
    if (!row) this.#rows.set(thread, (row = new SubthreadRow(thread, this.#context)));
    return row;
  }
}

function mostTelling(all: Result[]): Result[] {
  const failed = all.filter(({ end }) => end === "failed");
  const others = all.filter(({ end }) => end !== "failed");
  const picked = [...failed.reverse(), ...others.reverse()].slice(0, SUBTHREADS_SHOWN);
  return all.filter((result) => picked.includes(result));
}
