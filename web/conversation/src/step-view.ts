import { cut, drawValue } from "./cards.ts";
import { clock } from "./clock.ts";
import { el, icon, patch } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts } from "./item-view.ts";
import { type Item, type ItemOf, type PlacedStep, isRunning } from "./items.ts";
import { type Send, codeBlock, diff } from "./markdown-view.ts";
import { drawNotNow } from "./missing.ts";
import { open as opens } from "./motion.ts";
import type { Step } from "./proto.ts";
import { spent } from "./time.ts";
import * as words from "./words.ts";

const shownTime = (ms: number | null) => (ms !== null && ms >= 1000 ? spent(ms) : "");

const timeOf = (step: PlacedStep, now: number) => shownTime(isRunning(step) && step.began !== null ? now - step.began : step.took);

export class StepsView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #item: ItemOf<"steps">;
  #said = el("span", { class: "said" });
  #sentence: HTMLButtonElement;
  #list = el("ol", { class: "steps" });
  #rows = new Map<string, StepRow>();

  constructor(item: ItemOf<"steps">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.#sentence = el("button", { class: "step-line", onclick: () => this.#toggle() }, this.#said, icon("opens"));
    this.el = el("div", { class: "entry did", key: item.key }, this.#sentence, this.#list);
    this.update(item);
  }

  get #key() {
    return `steps ${this.#item.key}`;
  }

  update(item: Item) {
    this.#item = item as ItemOf<"steps">;
    this.#draw();
  }

  tick(now: number) {
    for (const row of this.#rows.values()) row.tick(now);
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#sentence, () => {
      if (opened.delete(this.#key)) for (const step of this.#item.steps) opened.delete(`step ${step.id}`);
      else opened.add(this.#key);
      this.#draw();
      if (opened.has(this.#key)) opens(this.#list);
    });
  }

  #draw() {
    const { steps, helper } = this.#item;
    const { opened, send } = this.#context;
    const all = opened.has(this.#key);
    const past = all || helper ? steps : steps.filter((step) => !isRunning(step));
    const alone = steps.length === 1 && !helper;
    const rows = steps.filter((step) => all || (alone && !isRunning(step)) || opened.has(`step ${step.id}`));

    this.#sentence.hidden = alone || !past.length;
    this.el.hidden = this.#sentence.hidden && !rows.length;
    if (!this.#sentence.hidden) {
      patch(this.#said, drawParts(words.stepsSentence(past, helper), send));
      this.#sentence.setAttribute("aria-expanded", String(all));
    }
    this.#place(rows);
  }

  #place(steps: PlacedStep[]) {
    const wanted = new Set(steps.map((step) => step.id));
    const spare = [...this.#rows].filter(([id]) => !wanted.has(id));
    let at = this.#list.firstElementChild;
    for (const step of steps) {
      let row = this.#rows.get(step.id);
      if (!row) {
        const [id, free] = spare.shift() ?? [];
        if (id) this.#rows.delete(id);
        row = free ?? new StepRow(this.#context, () => this.#draw());
        this.#rows.set(step.id, row);
      }
      row.show(step);
      if (row.el === at) at = at.nextElementSibling;
      else this.#list.insertBefore(row.el, at);
    }
    for (const [id, row] of spare) {
      row.el.remove();
      this.#rows.delete(id);
    }
  }
}

export function drawCells(step: PlacedStep, now: number, send: Send): HTMLElement {
  const { verb, what, end } = words.stepCells(step);
  const said = el("span", { class: "said" }, el("span", { class: "told", title: step.subject }, ...drawParts(what, send)), end && el("span", { class: "told" }, end));
  return el("li", { class: isRunning(step) ? "now" : "" }, el("span", {}, verb), said, el("span", { class: "took" }, timeOf(step, now)));
}

class StepRow {
  readonly el: HTMLElement;
  #context: ViewContext;
  #step!: PlacedStep;
  #said = el("span", { class: "said" });
  #time = el("span", { class: "took" });
  #button: HTMLButtonElement;
  #details: HTMLElement | null = null;
  #seq = 0;

  constructor(context: ViewContext, changed: () => void) {
    this.#context = context;
    this.#button = el("button", { class: "step-line", onclick: () => {
      const key = `step ${this.#step.id}`;
      context.keep(this.#button, () => {
        if (!context.opened.delete(key)) context.opened.add(key);
        changed();
        if (this.#details) opens(this.#details);
      });
    } }, this.#said, icon("opens"), this.#time);
    this.el = el("li", {}, this.#button);
  }

  show(step: PlacedStep) {
    this.#step = step;
    patch(this.#said, drawParts(words.stepLine(step), this.#context.send));
    this.el.className = isRunning(step) ? "now" : "";
    const can = canOpen(step);
    const open = can && this.#context.opened.has(`step ${step.id}`);
    this.#button.disabled = !can;
    if (can) this.#button.setAttribute("aria-expanded", String(open));
    else this.#button.removeAttribute("aria-expanded");
    if (!open) {
      this.#details?.remove();
      this.#details = null;
    } else if (!this.#details || this.#seq !== step.seq) {
      this.#seq = step.seq;
      this.#drawDetails();
    }
    this.tick(clock());
  }

  #drawDetails(failed = false) {
    const step = this.#step;
    const { wholeSteps, keep } = this.#context;
    const whole = step.brief ? wholeSteps.get(step.seq) : step;
    const details = drawDetails(step, whole ?? null, this.#context);
    if (!whole) details.append(failed ? el("p", {}, ...drawNotNow(() => this.#drawDetails())) : el("p", { class: "on-its-way" }, "Loading."));
    if (this.#details) this.#details.replaceWith(details);
    else this.el.append(details);
    this.#details = details;
    if (whole || failed) return;
    wholeSteps.bring(step.seq, (came) => {
      if (this.#details === details && this.#seq === step.seq) keep(this.#button, () => this.#drawDetails(!came), true);
    });
  }

  tick(now: number) {
    const said = timeOf(this.#step, now);
    if (this.#time.textContent !== said) this.#time.textContent = said;
  }
}

function canOpen(step: PlacedStep): boolean {
  return step.action === "run" || !!step.files?.length || !!step.brief;
}

const LINES_AT_FIRST = 20;

function drawDetails(step: PlacedStep, whole: Step | null, context: ViewContext): HTMLElement {
  const { send } = context;
  const code = words.exitCode(step);
  const text = words.withoutColours(whole ? words.output(whole) : "").replace(/^Exit code \d+\n?/, code === null ? "$&" : "").trimEnd();
  const values = (whole?.brief?.is_gone ? [] : (whole?.result ?? [])).flatMap((block) => (block.type === "structured" ? [drawValue(block.value)] : []));
  const files = (step.files ?? []).map((file) => {
    const open = el("button", { class: "link", title: file.path, onclick: () => send({ call: "openPanel", name: "changes", detail: file.path }) }, "Open changes");
    return el("p", { class: "edited" }, el("code", {}, file.path), ...drawParts(words.lines([file]), send), " ", open);
  });
  const command = `$ ${(whole ?? step).subject.trim()}${whole?.brief?.is_cut ? "…" : ""}`;
  const missing = whole && words.missing(whole);
  const shown = step.action === "run" ? drawOutput(command, text, step.id, context)
    : !text ? null
    : step.action === "edit" && /^@@ /m.test(text) ? diff(cut(text))
    : drawOutput("", text, step.id, context);
  return el("div", { class: "output" }, ...files, shown, missing && el("p", {}, missing), code !== null && words.testResult(step) && el("p", {}, `It ended with ${words.withCode(code)}.`), ...values);
}

function drawOutput(command: string, text: string, id: string, { send, opened }: ViewContext): HTMLElement {
  const lines = text.split("\n");
  const key = `all ${id}`;
  const end = command !== "";
  const long = lines.length > LINES_AT_FIRST && !opened.has(key);
  const some = long ? (end ? lines.slice(-LINES_AT_FIRST) : lines.slice(0, LINES_AT_FIRST)).join("\n") : text;
  const say = (words: string) => [command, words].filter(Boolean).join("\n");
  const box = codeBlock(say(some), "", send);
  if (!long) return box;
  const more = el("button", { class: "link", onclick: () => {
    opened.add(key);
    const all = codeBlock(say(text), "", send);
    const pre = all.firstElementChild!;
    (pre as HTMLElement).style.maxHeight = `${box.firstElementChild!.clientHeight}px`;
    box.replaceWith(all);
    if (end) pre.scrollTop = pre.scrollHeight;
    more.replaceWith();
    (pre as HTMLElement).focus({ preventScroll: true });
  } }, `Show all ${lines.length} lines`);
  return el("div", {}, box, more);
}
