import { IN_THREAD } from "./cards/component.ts";
import { drawValue } from "./cards/data.ts";
import { cut } from "./cards/words.ts";
import { clock } from "./clock.ts";
import { el, icon, isNewTab, patch } from "./dom.ts";
import { TALLEST_IN_WORK_PX, Tiles } from "./gallery.ts";
import { type ItemView, type ViewContext, drawParts } from "./item-view.ts";
import { type Item, type ItemOf, type Picture, type PlacedStep, isRunning, withItsOwn } from "./items.ts";
import { linked } from "./links.ts";
import { target } from "./markdown.ts";
import { type Send, codeBlock, diff } from "./markdown-view.ts";
import { drawNotNow } from "./missing.ts";
import { open as opens } from "./motion.ts";
import type { Block, Step, Widget } from "./proto.ts";
import { spent } from "./time.ts";
import { drawWidget } from "./widget.ts";
import * as words from "./words.ts";

const shownTime = (ms: number | null) => (ms !== null && ms >= 1000 ? spent(ms) : "");

const isGoing = (step: PlacedStep) => withItsOwn([step]).some(isRunning);

function timeOf(step: PlacedStep, now: number): string {
  const spans = withItsOwn([step]).flatMap(({ began, took }) => (began === null ? [] : [{ began, ended: began + (took ?? 0) }]));
  if (!spans.length) return shownTime(step.took);
  const ended = isGoing(step) ? now : Math.max(...spans.map((span) => span.ended));
  return shownTime(ended - Math.min(...spans.map((span) => span.began)));
}

const openKey = ({ id }: PlacedStep) => `step ${id}`;

export const isOpened = (steps: PlacedStep[], opened: Set<string>) => withItsOwn(steps).some((step) => opened.has(openKey(step)));

export function close(steps: PlacedStep[], opened: Set<string>) {
  for (const step of withItsOwn(steps)) opened.delete(openKey(step));
}

export function openTo(id: string, steps: PlacedStep[], opened: Set<string>): boolean {
  return steps.some((step) => {
    const isOnTheWay = step.id === id || openTo(id, step.its, opened);
    if (isOnTheWay && !directEditPath(step)) opened.add(openKey(step));
    return isOnTheWay;
  });
}

export const shownSteps = ({ key, helper, name, steps }: ItemOf<"steps">): PlacedStep[] =>
  helper === null ? steps : [{ id: `${helper} from ${key}`, action: "other", subject: name, status: "done", seq: 0, began: null, took: null, pictures: [], its: steps }];

export class StepsView implements ItemView {
  readonly el: HTMLElement;
  #list: StepList;

  constructor(item: ItemOf<"steps">, context: ViewContext) {
    this.#list = new StepList(context);
    this.el = el("div", { class: "entry did", key: item.key }, this.#list.el);
    this.update(item);
  }

  update(item: Item) {
    this.#list.show(shownSteps(item as ItemOf<"steps">));
  }

  tick(now: number) {
    this.#list.tick(now);
  }
}

class StepList {
  readonly el = el("ol", { class: "steps" });
  #context: ViewContext;
  #rows = new Map<string, StepRow>();
  #pictures = new Map<string, Pictures>();

  constructor(context: ViewContext) {
    this.#context = context;
  }

  show(steps: PlacedStep[]) {
    const nodes: HTMLElement[] = [];
    const pictures = new Map<string, Pictures>();
    let first = "";
    let together: Picture[] = [];
    for (const [i, step] of steps.entries()) {
      let row = this.#rows.get(step.id);
      if (!row) this.#rows.set(step.id, (row = new StepRow(this.#context)));
      row.show(step);
      nodes.push(row.el);
      if (!step.pictures.length) continue;
      if (!together.length) first = step.id;
      together.push(...step.pictures);
      if (steps[i + 1]?.pictures.length) continue;
      const shown = this.#pictures.get(first) ?? new Pictures(this.#context);
      shown.show(together);
      pictures.set(first, shown);
      nodes.push(shown.el);
      together = [];
    }
    this.#pictures = pictures;
    const wanted = new Set(nodes);
    for (const node of [...this.el.children]) if (!wanted.has(node as HTMLElement)) node.remove();
    nodes.forEach((node, i) => {
      if (this.el.children[i] !== node) this.el.insertBefore(node, this.el.children[i] ?? null);
    });
  }

  tick(now: number) {
    for (const row of this.#rows.values()) row.tick(now);
  }
}

class Pictures {
  readonly el: HTMLElement;
  #tiles: Tiles;

  constructor(context: ViewContext) {
    this.#tiles = new Tiles(context, undefined, TALLEST_IN_WORK_PX);
    this.el = el("li", { class: "gallery" }, this.#tiles.el, this.#tiles.line);
  }

  show(pictures: Picture[]) {
    this.#tiles.update(pictures);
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
  #ring = el("span", { class: "mark" }, icon("running"));
  #button: HTMLButtonElement;
  #its: StepList | null = null;
  #details: HTMLElement | null = null;
  #seq = 0;

  constructor(context: ViewContext) {
    this.#context = context;
    this.#button = el("button", { class: "step-line", onclick: (event) => this.#act(event) }, this.#said, this.#time, this.#ring, icon("opens"));
    this.el = el("li", {}, this.#button);
  }

  #act(event: MouseEvent) {
    const path = directEditPath(this.#step);
    if (path !== null) return openEdited(path, event, this.#context);
    this.#toggle();
  }

  #toggle() {
    const { opened, keep } = this.#context;
    const step = this.#step;
    const isOpen = opened.has(openKey(step));
    keep(this.#button, () => {
      if (isOpen) close([step], opened);
      else opened.add(openKey(step));
      this.show(step);
      if (this.#its) opens(this.#its.el);
      if (this.#details) opens(this.#details);
    }, !isOpen && isGoing(step));
  }

  show(step: PlacedStep) {
    this.#step = step;
    const { what, end } = words.stepParts(step);
    patch(this.#said, [...drawParts(what, this.#context.send), ...(end ? [el("span", { class: "end" }, end)] : [])]);
    this.el.className = isGoing(step) ? "now" : "";
    this.#ring.hidden = !isGoing(step);
    const direct = directEditPath(step);
    const canExpand = direct === null && (step.its.length > 0 || printsSomething(step));
    const open = canExpand && this.#context.opened.has(openKey(step));
    this.#button.disabled = direct === null && !canExpand;
    if (direct !== null) this.#button.title = direct;
    else this.#button.removeAttribute("title");
    if (canExpand) this.#button.setAttribute("aria-expanded", String(open));
    else this.#button.removeAttribute("aria-expanded");
    this.#showIts(open);
    if (!open || !printsSomething(step)) {
      this.#details?.remove();
      this.#details = null;
    } else if (!this.#details || this.#seq !== step.seq) {
      this.#seq = step.seq;
      this.#drawDetails();
    }
    this.tick(clock());
  }

  #showIts(open: boolean) {
    const { its } = this.#step;
    if (!open || !its.length) {
      this.#its?.el.remove();
      this.#its = null;
      return;
    }
    if (!this.#its) this.#button.after((this.#its = new StepList(this.#context)).el);
    this.#its.show(its);
  }

  #drawDetails(failed = false) {
    const step = this.#step;
    const { wholeSteps, keep } = this.#context;
    const fetched = wholeSteps.get(step.seq);
    const needsWhole = !!step.brief || (!!step.mcp && step.status !== "running");
    const whole = fetched ? fetched.step : step.brief ? null : step;
    const widget = fetched?.widget;
    const rawKey = `raw ${step.id}`;
    const showRaw = this.#context.opened.has(rawKey);
    const details = drawDetails(step, whole, widget, showRaw, () => {
      keep(this.#button, () => {
        if (this.#context.opened.has(rawKey)) this.#context.opened.delete(rawKey);
        else this.#context.opened.add(rawKey);
        this.#drawDetails();
      }, true);
    }, this.#context);
    if (!whole) details.append(failed ? el("p", {}, ...drawNotNow(() => this.#drawDetails())) : el("p", { class: "on-its-way" }, "Loading."));
    if (this.#details) this.#details.replaceWith(details);
    else this.el.append(details);
    this.#details = details;
    if (fetched || !needsWhole || failed) return;
    wholeSteps.bring(step.seq, (came) => {
      if (this.#details === details && this.#seq === step.seq) keep(this.#button, () => this.#drawDetails(!came), true);
    });
  }

  tick(now: number) {
    const said = timeOf(this.#step, now);
    if (this.#time.textContent !== said) this.#time.textContent = said;
    this.#its?.tick(now);
  }
}

function directEditPath(step: PlacedStep): string | null {
  if (step.action !== "edit" || step.status === "failed" || step.its.length) return null;
  const paths = [...new Set(step.files?.map(({ path }) => path))];
  return paths.length === 1 ? paths[0]! : null;
}

function openEdited(path: string, event: MouseEvent, { hasPanel, send }: ViewContext) {
  const outside = words.isOutsidePath(path);
  const inTab = hasPanel && isNewTab(event);
  send({ call: "openPanel", name: outside ? "file" : "changes", detail: path, ...(inTab && { inTab: true }) });
}

const hasDetailBlock = (result: Block[] | undefined): boolean =>
  !!result?.some((block) => (block.type === "text" ? !!block.text.trim() : block.type === "structured" || block.type === "resource_link"));

function printsSomething(step: PlacedStep): boolean {
  return step.action === "run" || !!step.files?.length || !!step.brief || (step.status !== "running" && (hasDetailBlock(step.result) || (!!step.mcp && !!step.result?.length)));
}

const shortLinkName = (block: Extract<Block, { type: "resource_link" }>): string => {
  const name = block.name.trim();
  if (name && !/^(?:file:|\/|~[/\\]|[a-z]:[/\\])/i.test(name)) return name;
  const raw = name || block.uri;
  const part = raw.split(/[?#]/)[0]!.replace(/[/\\]+$/, "").split(/[/\\]/).pop() || raw;
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
};

function drawResourceLink(block: Extract<Block, { type: "resource_link" }>, send: Send): HTMLElement {
  const to = target(block.uri);
  if (to && "url" in to) {
    const label = block.name.trim() || words.address(to.url);
    return el("p", { class: "step-link" }, linked(el("button", { class: "link" }, label), to.url, send));
  }
  return el("p", { class: "step-link" }, el("code", {}, shortLinkName(block)));
}

const LINES_AT_FIRST = 20;

function drawDetails(
  step: PlacedStep,
  whole: Step | null,
  widget: Widget | undefined,
  showRaw: boolean,
  toggleRaw: () => void,
  context: ViewContext,
): HTMLElement {
  if (widget && !showRaw) {
    const toggle = el("button", { class: "link widget-toggle", onclick: toggleRaw }, "Original output");
    return el("div", { class: "output" }, drawWidget(widget, context.send), el("div", { class: "widget-foot" }, toggle));
  }
  const { send } = context;
  const code = words.exitCode(step);
  const text = words.withoutColours(whole ? words.output(whole) : "").replace(/^Exit code \d+\n?/, code === null ? "$&" : "").trimEnd();
  const values = (whole?.brief?.is_gone ? [] : (whole?.result ?? [])).flatMap((block) => (block.type === "structured" ? [drawValue(block.value, IN_THREAD)] : []));
  const links = ((whole ?? step).result ?? []).flatMap((block) => (block.type === "resource_link" ? [drawResourceLink(block, send)] : []));
  const files = (step.files ?? []).map((file) => {
    const outside = words.isOutsidePath(file.path);
    const open = el("button", { class: "link", title: file.path, onclick: (event) => openEdited(file.path, event, context) }, outside ? "Open file" : "Open changes");
    return el("p", { class: "edited" }, el("code", {}, file.path), ...drawParts(words.lines([file]), send), " ", open);
  });
  const command = `$ ${(whole ?? step).subject.trim()}${whole?.brief?.is_cut ? "…" : ""}`;
  const missing = whole && words.missing(whole);
  const shown = step.action === "run" ? drawOutput(command, text, step.id, context)
    : !text ? null
    : step.action === "edit" && /^@@ /m.test(text) ? diff(cut(text, IN_THREAD))
    : drawOutput("", text, step.id, context);
  const back = widget ? el("div", { class: "widget-foot" }, el("button", { class: "link widget-toggle", onclick: toggleRaw }, "Show widget")) : null;
  return el("div", { class: "output" }, back, ...files, shown, missing && el("p", {}, missing), code !== null && words.testResult(step) && el("p", {}, `It ended with ${words.withCode(code)}.`), ...values, ...links);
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
    const pre = all.querySelector("pre")!;
    pre.style.maxHeight = `${box.querySelector("pre")!.clientHeight}px`;
    box.replaceWith(all);
    if (end) pre.scrollTop = pre.scrollHeight;
    more.replaceWith();
    pre.focus({ preventScroll: true });
  } }, `Show all ${lines.length} lines`);
  return el("div", {}, box, more);
}
