import { clock } from "./clock.ts";
import { el, icon, isNewTab, patch } from "./dom.ts";
import { TALLEST_IN_WORK_PX, Tiles } from "./gallery.ts";
import { type ItemView, type ViewContext, drawParts } from "./item-view.ts";
import { type Item, type ItemOf, type Picture, type PlacedStep, isRunning, withItsOwn } from "./items.ts";
import { type Send } from "./markdown-view.ts";
import { drawNotNow } from "./media-store.ts";
import { open as opens } from "./motion.ts";
import type { Block, Step, Widget } from "./proto.ts";
import { drawStepBody, showsPart } from "./step-output.ts";
import { spent } from "./time.ts";
import { drawWidget } from "./widget.ts";
import * as words from "./formatters.ts";

const shownTime = (ms: number | null) => (ms !== null && ms >= 1000 ? spent(ms) : "");

const isGoing = (step: PlacedStep) => withItsOwn([step]).some(isRunning);

function timeOf(step: PlacedStep, now: number): string {
  const spans = withItsOwn([step]).flatMap(({ began, took }) => (began === null ? [] : [{ began, ended: began + (took ?? 0) }]));
  if (!spans.length) return shownTime(step.took);
  const ended = isGoing(step) ? now : Math.max(...spans.map((span) => span.ended));
  return shownTime(ended - Math.min(...spans.map((span) => span.began)));
}

const openKey = ({ id }: PlacedStep) => `step ${id}`;
const diffKey = ({ id }: PlacedStep) => `diff ${id}`;

export const showDiffHere = (step: PlacedStep, opened: Set<string>) => opened.add(diffKey(step));

type ShownStep = PlacedStep & { isGroup?: boolean };

const holding = (id: string, subject: string, its: PlacedStep[]): ShownStep => ({ id, action: "other", subject, status: "done", seq: 0, began: null, took: null, pictures: [], its });

const shownSteps = ({ key, helper, name, steps }: ItemOf<"steps">): ShownStep[] => (helper === null ? steps : [holding(`${helper} from ${key}`, name, steps)]);

const canGroup = ({ helper, steps }: ItemOf<"steps">) => helper === null && steps.length > 1;

const groupOf = ({ key, steps }: ItemOf<"steps">): ShownStep => ({ ...holding(`group ${key}`, "", steps), isGroup: true });

const openable = (item: ItemOf<"steps">): ShownStep[] => (canGroup(item) ? [groupOf(item)] : shownSteps(item));

export const isOpened = (item: ItemOf<"steps">, opened: Set<string>) => withItsOwn(openable(item)).some((step) => opened.has(openKey(step)));

export const close = (item: ItemOf<"steps">, opened: Set<string>) => closeAll(openable(item), opened);

function closeAll(steps: PlacedStep[], opened: Set<string>) {
  for (const step of withItsOwn(steps)) {
    opened.delete(openKey(step));
    opened.delete(diffKey(step));
  }
}

export const openTo = (id: string, item: ItemOf<"steps">, opened: Set<string>) => openAmong(id, openable(item), opened);

function openAmong(id: string, steps: PlacedStep[], opened: Set<string>): boolean {
  return steps.some((step) => {
    const isOnTheWay = step.id === id || openAmong(id, step.its, opened);
    if (isOnTheWay && !opensChanges(step, opened)) opened.add(openKey(step));
    return isOnTheWay;
  });
}

export class StepsView implements ItemView {
  readonly el: HTMLElement;
  #list: StepList;
  #isGrouped: boolean;

  constructor(item: ItemOf<"steps">, context: ViewContext, isAmongNotes: boolean) {
    this.#isGrouped = isAmongNotes && !item.steps.some(isGoing);
    this.#list = new StepList(context);
    this.el = el("div", { class: "entry did", key: item.key }, this.#list.el);
    this.update(item);
  }

  update(item: Item) {
    const steps = item as ItemOf<"steps">;
    this.#list.show(this.#isGrouped && canGroup(steps) ? [groupOf(steps)] : shownSteps(steps));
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

  show(steps: ShownStep[]) {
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

  constructor(context: ViewContext, tag: "li" | "div" = "li") {
    this.#tiles = new Tiles(context, undefined, TALLEST_IN_WORK_PX);
    this.el = el(tag, { class: "gallery" }, this.#tiles.el, this.#tiles.line);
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
  #step!: ShownStep;
  #said = el("span", { class: "said" });
  #time = el("span", { class: "took" });
  #ring = el("span", { class: "mark" }, icon("running"));
  #button: HTMLButtonElement;
  #its: StepList | null = null;
  #pictures: Pictures | null = null;
  #details: HTMLElement | null = null;
  #seq = 0;

  constructor(context: ViewContext) {
    this.#context = context;
    this.#button = el("button", { class: "step-line", onclick: (event) => this.#act(event) }, this.#said, this.#time, this.#ring, icon("opens"));
    this.el = el("li", {}, this.#button);
  }

  #act(event: MouseEvent) {
    const path = opensChanges(this.#step, this.#context.opened);
    if (path !== null) return openEdited(path, event, this.#context);
    this.#toggle();
  }

  #toggle() {
    const { opened, keep } = this.#context;
    const step = this.#step;
    const isOpen = opened.has(openKey(step));
    keep(this.#button, () => {
      if (isOpen) closeAll([step], opened);
      else opened.add(openKey(step));
      this.show(step);
      if (this.#its) opens(this.#its.el);
      if (this.#details) opens(this.#details);
    }, !isOpen && isGoing(step));
  }

  show(step: ShownStep) {
    this.#step = step;
    const { what, end } = step.isGroup ? words.stepGroup(step.its) : words.stepParts(step);
    patch(this.#said, [...drawParts(what, this.#context.send), ...(end ? [el("span", { class: "end" }, end)] : [])]);
    this.el.className = isGoing(step) ? "now" : step.isGroup ? "group" : "";
    this.#ring.hidden = !isGoing(step);
    const direct = opensChanges(step, this.#context.opened);
    this.el.dataset.step = step.id;
    const canExpand = direct === null && (step.its.length > 0 || printsSomething(step));
    const open = canExpand && this.#context.opened.has(openKey(step));
    this.#button.disabled = direct === null && !canExpand;
    if (direct !== null) this.#button.title = direct;
    else this.#button.removeAttribute("title");
    if (canExpand) this.#button.setAttribute("aria-expanded", String(open));
    else this.#button.removeAttribute("aria-expanded");
    this.#showIts(open);
    this.#showPictures(step.isGroup && !open ? step.its.flatMap(({ pictures }) => pictures) : []);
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

  #showPictures(pictures: Picture[]) {
    if (!pictures.length) {
      this.#pictures?.el.remove();
      this.#pictures = null;
      return;
    }
    if (!this.#pictures) this.#button.after((this.#pictures = new Pictures(this.#context, "div")).el);
    this.#pictures.show(pictures);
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

const opensChanges = (step: PlacedStep, opened: Set<string>) => (opened.has(diffKey(step)) ? null : directEditPath(step));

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

function drawDetails(
  step: PlacedStep,
  whole: Step | null,
  widget: Widget | undefined,
  showRaw: boolean,
  toggleRaw: () => void,
  context: ViewContext,
): HTMLElement {
  if (widget && !showRaw) {
    const toggle = el("button", { class: "widget-foot-btn", onclick: toggleRaw }, "Original output");
    const drawn = el("div", { class: "output" }, drawWidget(widget, context.send, { expanded: true }), el("div", { class: "widget-step-foot" }, toggle));
    return showsPart(drawn, toggleRaw);
  }
  const { send } = context;
  const files = (step.files ?? []).map((file) => {
    const outside = words.isOutsidePath(file.path);
    const open = el("button", { class: "link", title: file.path, onclick: (event) => openEdited(file.path, event, context) }, outside ? "Open file" : "Open changes");
    return el("p", { class: "edited" }, el("code", {}, file.path), ...drawParts(words.lines([file]), send), " ", open);
  });
  const back = widget ? el("div", { class: "widget-step-foot" }, el("button", { class: "widget-foot-btn", onclick: toggleRaw }, "Show widget")) : null;
  return el("div", { class: "output" }, back, ...files, ...drawStepBody(step, whole, step.id, step.seq, context));
}
