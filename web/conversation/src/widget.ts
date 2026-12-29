import { el, icon } from "./dom.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import type { Item, ItemOf, PlacedWidget } from "./items.ts";
import { linked } from "./links.ts";
import { type Send, copyButton } from "./markdown-view.ts";
import { drawNotNow } from "./media-store.ts";
import type { Widget, WidgetRow, WidgetStat, WidgetTone } from "./proto.ts";
import { ARE_SHOWN, isMany } from "./overflow-toggle.ts";
import { drawStepOutput } from "./step-output.ts";
import { widgetTabLabels } from "./formatters.ts";

const SEARCH_THRESHOLD = 8;

function toneClass(tone?: WidgetTone | null): string {
  if (tone === "good" || tone === "warn" || tone === "bad") return ` is-${tone}`;
  return "";
}

function isNumericStat(value: string): boolean {
  return /^[+-]?[$€£¥]?\d/.test(value.trim());
}

function drawStat(stat: WidgetStat): HTMLElement {
  const numeric = isNumericStat(stat.value);
  const dot = stat.tone && stat.tone !== "unknown" ? el("span", { class: `widget-dot${toneClass(stat.tone)}` }) : null;
  return el(
    "div",
    { class: "widget-stat" },
    el("dt", { class: "widget-stat-label" }, stat.label),
    el(
      "dd",
      { class: numeric ? "widget-stat-value" : "widget-stat-value is-word" },
      dot,
      el("span", {}, stat.value),
      stat.detail ? el("span", { class: "widget-stat-detail" }, `· ${stat.detail}`) : null,
    ),
  );
}

function drawSays(says: string): HTMLElement {
  const sep = says.indexOf(" · ");
  if (sep > 0) {
    return el(
      "span",
      { class: "widget-row-says" },
      el("span", {}, says.slice(0, sep)),
      el("span", { class: "widget-row-says-sub" }, says.slice(sep + 3)),
    );
  }
  return el("span", { class: "widget-row-says" }, says);
}

function drawRow(item: WidgetRow, hasMarks: boolean, send: Send): HTMLElement {
  const depth = Math.min(Math.max(item.indent ?? 0, 0), 8);
  const hasUrl = !!item.url && item.url.startsWith("https://");
  const isMono = !!item.mono;
  const mark = hasMarks
    ? el(
        "span",
        { class: "widget-row-mark" },
        item.tone && item.tone !== "unknown" ? el("span", { class: `widget-dot${toneClass(item.tone)}` }) : null,
      )
    : null;
  const title = el("span", { class: isMono ? "widget-row-title is-mono" : "widget-row-title", title: item.title }, item.title);
  const detail = item.detail ? el("span", { class: "widget-row-detail", title: item.detail }, item.detail) : null;
  const body = item.body ? el("p", { class: "widget-row-body" }, item.body) : null;
  const main = isMono && !body
    ? el("div", { class: "widget-row-inline" }, title, detail)
    : el("div", { class: "widget-row-text" }, title, detail, body);
  const tail = item.says || hasUrl
    ? el("div", { class: "widget-row-tail" }, item.says ? drawSays(item.says) : null, hasUrl ? icon("outside") : null)
    : null;
  const classes = `widget-row${hasUrl ? " is-link" : ""}${isMono ? " is-mono-row" : ""}`;
  const inner = hasUrl
    ? linked(el("button", { class: classes, title: item.url }, mark, main, tail), item.url!, send)
    : el("div", { class: classes }, mark, main, tail);
  if (depth > 0) inner.style.setProperty("--depth", String(depth));
  return el("li", { class: "widget-row-item" }, inner);
}

function drawFacts(rows: [string, string][], code: string[] | undefined, send: Send, expanded: boolean): { node: HTMLElement; hiddenCount: number } {
  const codeSet = new Set(code ?? []);
  const canFold = !expanded && isMany(rows.length);
  const shown = canFold ? rows.slice(0, ARE_SHOWN) : rows;
  const hiddenCount = canFold ? rows.length - ARE_SHOWN : 0;
  const list = el(
    "dl",
    { class: "widget-facts" },
    ...shown.map(([label, value]) => {
      const isCode = codeSet.has(label);
      const copy = isCode ? copyButton(() => send({ call: "copy", text: value }), `Copy ${label}`) : el("span", { class: "widget-fact-pad" });
      return el(
        "div",
        { class: "widget-fact" },
        el("dt", { class: "widget-fact-key", title: label }, label),
        el("dd", { class: isCode ? "widget-fact-val is-code" : "widget-fact-val" }, value),
        copy,
      );
    }),
  );
  return { node: list, hiddenCount };
}

function drawRows(rows: WidgetRow[], send: Send, expanded: boolean): { node: HTMLElement; hiddenCount: number } {
  const canFold = !expanded && isMany(rows.length);
  const shown = canFold ? rows.slice(0, ARE_SHOWN) : rows;
  const hiddenCount = canFold ? rows.length - ARE_SHOWN : 0;
  const hasMarks = shown.some((one) => !!one.tone && one.tone !== "unknown");
  const list = el(
    "ul",
    { class: hasMarks ? "widget-rows has-marks" : "widget-rows" },
    ...shown.map((one) => drawRow(one, hasMarks, send)),
  );
  return { node: list, hiddenCount };
}

export interface DrawWidgetOptions {
  expanded?: boolean;
  raw?: HTMLElement | null;
  rawOpen?: boolean;
  onToggleExpand?: () => void;
  onToggleRaw?: () => void;
}

export function widgetCanFold(widget: Widget): boolean {
  return widget.blocks.some((block) => (block.block === "rows" || block.block === "facts") && isMany(block.rows.length));
}

export function drawWidget(widget: Widget, send: Send, options: DrawWidgetOptions = {}): HTMLElement {
  const { expanded = false, raw = null, rawOpen = false, onToggleExpand, onToggleRaw } = options;
  const canFold = widgetCanFold(widget);
  const isFull = expanded || !canFold;
  const link = widget.link && widget.link.url.startsWith("https://")
    ? linked(
        el("button", { class: "widget-link", title: widget.link.label, label: widget.link.label }, icon("outside")),
        widget.link.url,
        send,
      )
    : null;
  const head = widget.title || link
    ? el(
        "div",
        { class: "widget-head" },
        widget.title ? el("div", { class: "widget-title", title: widget.title }, widget.title) : el("div", {}),
        link,
      )
    : null;
  const bodyChildren: HTMLElement[] = [];
  let hiddenCount = 0;
  if (rawOpen && raw) {
    bodyChildren.push(raw);
  } else {
    for (const block of widget.blocks) {
      switch (block.block) {
        case "heading":
          bodyChildren.push(el("h4", { class: "widget-heading" }, block.text));
          break;
        case "text":
          bodyChildren.push(el("p", { class: "widget-text" }, block.text));
          break;
        case "quiet":
          bodyChildren.push(el("p", { class: "widget-quiet" }, block.text));
          break;
        case "stats":
          bodyChildren.push(el("dl", { class: "widget-stats" }, ...block.stats.map(drawStat)));
          break;
        case "facts": {
          const built = drawFacts(block.rows, block.code, send, expanded);
          hiddenCount += built.hiddenCount;
          bodyChildren.push(built.node);
          break;
        }
        case "rows": {
          const built = drawRows(block.rows, send, expanded);
          hiddenCount += built.hiddenCount;
          bodyChildren.push(built.node);
          break;
        }
        default:
          break;
      }
    }
  }
  const expandButton = !rawOpen && canFold && onToggleExpand
    ? el(
        "button",
        { class: "widget-foot-btn", onclick: onToggleExpand },
        expanded ? "Show fewer" : `Show ${hiddenCount} more`,
      )
    : null;
  if (expandButton) expandButton.setAttribute("aria-expanded", String(expanded));
  const rawButton = onToggleRaw
    ? el("button", { class: "widget-foot-btn widget-raw-toggle", onclick: onToggleRaw }, rawOpen ? "Show widget" : "Original output")
    : null;
  const foot = expandButton || rawButton
    ? el("div", { class: "widget-foot" }, el("div", {}, expandButton), rawButton)
    : null;
  return el("div", { class: isFull ? "widget is-expanded" : "widget" }, head, el("div", { class: "widget-body" }, ...bodyChildren), foot);
}

export class WidgetShelfView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #item: ItemOf<"widgets">;
  #shelf = el("div", { class: "widget-shelf" });
  #switcher = el("div", { class: "widget-switcher" });
  #prev: HTMLButtonElement;
  #trigger: HTMLButtonElement;
  #triggerLabel = el("span", { class: "widget-switcher-label" });
  #triggerCount = el("span", { class: "widget-switcher-count" });
  #next: HTMLButtonElement;
  #picker = el("div", { class: "widget-picker", hidden: true });
  #pickerSearch: HTMLInputElement;
  #pickerList = el("ul", { class: "widget-picker-list" });
  #card = el("div", { class: "widget-shelf-card" });
  #cardKey = "";
  #pickerOpen = false;
  #pickerQuery = "";
  #releasePicker: (() => void) | null = null;
  #failedRaw = new Set<number>();
  #onOutsideClick = (event: MouseEvent) => {
    if (!this.#shelf.isConnected) {
      this.#setPickerOpen(false);
      return;
    }
    if (!this.#pickerOpen) return;
    const target = event.target;
    if (target instanceof Node && !this.#shelf.contains(target)) this.#closePicker(false);
  };
  #onPickerKeyDown = (event: KeyboardEvent) => {
    if (!this.#shelf.isConnected) {
      this.#setPickerOpen(false);
      return;
    }
    if (!this.#pickerOpen) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const options = [...this.#pickerList.querySelectorAll<HTMLButtonElement>(".widget-picker-option")];
    if (!options.length) return;
    const active = document.activeElement;
    if (!this.#picker.contains(active) && active !== this.#trigger) return;
    event.preventDefault();
    const index = options.indexOf(active as HTMLButtonElement);
    const next = event.key === "ArrowDown"
      ? (index < 0 ? 0 : (index + 1) % options.length)
      : (index < 0 ? options.length - 1 : (index - 1 + options.length) % options.length);
    options[next]!.focus();
  };

  constructor(item: ItemOf<"widgets">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.#prev = el("button", { class: "widget-nav", label: "Previous widget", title: "Previous widget", onclick: () => this.#step(-1) }, icon("left"));
    this.#next = el("button", { class: "widget-nav", label: "Next widget", title: "Next widget", onclick: () => this.#step(1) }, icon("right"));
    this.#trigger = el(
      "button",
      { class: "widget-picker-trigger", onclick: () => this.#togglePicker() },
      this.#triggerLabel,
      this.#triggerCount,
      icon("opens"),
    );
    this.#trigger.setAttribute("aria-haspopup", "listbox");
    this.#trigger.setAttribute("aria-expanded", "false");
    for (const control of [this.#prev, this.#trigger, this.#next]) {
      control.addEventListener("keydown", (event) => this.#onSwitcherKey(event));
    }
    this.#switcher.append(this.#prev, this.#trigger, this.#next);
    this.#pickerSearch = el("input", { class: "widget-picker-search", label: "Filter widgets" });
    this.#pickerSearch.type = "search";
    this.#pickerSearch.placeholder = "Filter widgets…";
    this.#pickerSearch.addEventListener("input", () => {
      this.#pickerQuery = this.#pickerSearch.value;
      this.#drawPickerList();
    });
    this.#pickerSearch.addEventListener("keydown", (event) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      this.#closePicker(true);
    });
    this.#pickerList.setAttribute("role", "listbox");
    this.#picker.append(this.#pickerSearch, this.#pickerList);
    this.el = row(item, this.#shelf);
    this.#draw();
  }

  update(item: Item) {
    this.#item = item as ItemOf<"widgets">;
    this.#draw();
  }

  #activeIndex(): number {
    const { entries } = this.#item;
    if (!entries.length) return -1;
    const picked = this.#context.pickedWidgets.get(this.#item.key);
    if (picked !== undefined) {
      const at = entries.findIndex((entry) => entry.seq === picked);
      if (at >= 0) return at;
    }
    return entries.length - 1;
  }

  #active(): PlacedWidget | null {
    const at = this.#activeIndex();
    return at >= 0 ? this.#item.entries[at]! : null;
  }

  #pinActive() {
    const active = this.#active();
    if (active) this.#context.pickedWidgets.set(this.#item.key, active.seq);
  }

  #step(delta: number) {
    const at = this.#activeIndex();
    if (at < 0) return;
    const next = at + delta;
    if (next < 0 || next >= this.#item.entries.length) return;
    this.#pick(this.#item.entries[next]!.seq);
  }

  #onSwitcherKey(event: KeyboardEvent) {
    const { entries } = this.#item;
    if (entries.length < 2) return;
    const at = this.#activeIndex();
    if (event.key === "ArrowLeft" && at > 0) {
      event.preventDefault();
      this.#pick(entries[at - 1]!.seq);
    } else if (event.key === "ArrowRight" && at < entries.length - 1) {
      event.preventDefault();
      this.#pick(entries[at + 1]!.seq);
    } else if (event.key === "Home" && at !== 0) {
      event.preventDefault();
      this.#pick(entries[0]!.seq);
    } else if (event.key === "End" && at !== entries.length - 1) {
      event.preventDefault();
      this.#pick(entries.at(-1)!.seq);
    }
  }

  #pick(seq: number, focusTrigger = false) {
    const focusedNav = document.activeElement === this.#prev || document.activeElement === this.#next ? (document.activeElement as HTMLButtonElement) : null;
    this.#context.pickedWidgets.set(this.#item.key, seq);
    if (this.#pickerOpen) this.#setPickerOpen(false);
    this.#context.keep(this.el, () => this.#draw());
    if (focusTrigger || (focusedNav && focusedNav.disabled)) this.#trigger.focus({ preventScroll: true });
  }

  #togglePicker() {
    this.#pinActive();
    this.#setPickerOpen(!this.#pickerOpen);
    this.#context.keep(this.el, () => this.#draw());
    if (this.#pickerOpen) {
      if (!this.#pickerSearch.hidden) this.#pickerSearch.focus();
      else this.#pickerList.querySelector<HTMLButtonElement>("[aria-selected='true']")?.focus();
    }
  }

  #closePicker(focusTrigger: boolean) {
    if (!this.#pickerOpen) return;
    this.#setPickerOpen(false);
    this.#context.keep(this.el, () => this.#draw());
    if (focusTrigger && this.#trigger.isConnected) this.#trigger.focus({ preventScroll: true });
  }

  #setPickerOpen(open: boolean) {
    if (this.#pickerOpen === open) return;
    this.#pickerOpen = open;
    if (!open) this.#pickerQuery = "";
    if (open) {
      this.#releasePicker = this.#context.openPicker(() => this.#closePicker(true));
      document.addEventListener("click", this.#onOutsideClick);
      document.addEventListener("keydown", this.#onPickerKeyDown);
    } else {
      const release = this.#releasePicker;
      this.#releasePicker = null;
      release?.();
      document.removeEventListener("click", this.#onOutsideClick);
      document.removeEventListener("keydown", this.#onPickerKeyDown);
    }
  }

  #expandKey(seq: number): string {
    return `widget-open ${this.#item.key} ${seq}`;
  }

  #rawKey(seq: number): string {
    return `widget-raw ${this.#item.key} ${seq}`;
  }

  #toggleExpand(seq: number) {
    this.#pinActive();
    const key = this.#expandKey(seq);
    this.#context.keep(this.el, () => {
      if (this.#context.opened.has(key)) this.#context.opened.delete(key);
      else this.#context.opened.add(key);
      this.#draw();
    });
    this.#card.querySelector<HTMLButtonElement>(".widget-foot-btn[aria-expanded]")?.focus({ preventScroll: true });
  }

  #toggleRaw(seq: number) {
    this.#pinActive();
    const key = this.#rawKey(seq);
    const opening = !this.#context.opened.has(key);
    this.#failedRaw.delete(seq);
    this.#context.keep(this.el, () => {
      if (opening) this.#context.opened.add(key);
      else this.#context.opened.delete(key);
      this.#draw();
    });
    this.#card.querySelector<HTMLButtonElement>(".widget-raw-toggle")?.focus({ preventScroll: true });
    if (opening) this.#ensureRaw(seq);
  }

  #ensureRaw(seq: number) {
    if (this.#context.wholeSteps.get(seq)) return;
    this.#context.wholeSteps.bring(seq, (came) => {
      if (!came) this.#failedRaw.add(seq);
      else this.#failedRaw.delete(seq);
      if (this.#active()?.seq !== seq || !this.#context.opened.has(this.#rawKey(seq))) return;
      const hadRawFocus = document.activeElement instanceof HTMLElement
        && document.activeElement.classList.contains("widget-raw-toggle")
        && this.#card.contains(document.activeElement);
      this.#context.keep(this.el, () => this.#draw());
      if (hadRawFocus) this.#card.querySelector<HTMLButtonElement>(".widget-raw-toggle")?.focus({ preventScroll: true });
    });
  }

  #rawState(seq: number, rawOpen: boolean): string {
    if (!rawOpen) return "off";
    const fetched = this.#context.wholeSteps.get(seq);
    if (fetched) return `step:${JSON.stringify(fetched.step)}`;
    return this.#failedRaw.has(seq) ? "failed" : "loading";
  }

  #drawRawBody(seq: number): HTMLElement {
    const fetched = this.#context.wholeSteps.get(seq);
    if (fetched) return drawStepOutput(fetched.step, `widget ${seq}`, seq, this.#context);
    if (this.#failedRaw.has(seq)) {
      return el("p", { class: "widget-quiet" }, ...drawNotNow(() => {
        this.#failedRaw.delete(seq);
        this.#draw();
        this.#ensureRaw(seq);
      }));
    }
    this.#ensureRaw(seq);
    return el("p", { class: "widget-quiet on-its-way" }, "Loading.");
  }

  #drawPickerList() {
    const { entries } = this.#item;
    const active = this.#active();
    const focusedSeq = document.activeElement instanceof HTMLButtonElement && this.#pickerList.contains(document.activeElement)
      ? document.activeElement.dataset.seq
      : undefined;
    const labels = widgetTabLabels(entries);
    const query = this.#pickerQuery.trim().toLowerCase();
    const items: HTMLElement[] = [];
    let refocus: HTMLButtonElement | null = null;
    entries.forEach((entry, i) => {
      const fullTitle = (entry.widget.title ?? "").trim() || labels[i]!;
      const label = labels[i]!;
      if (query && !fullTitle.toLowerCase().includes(query) && !label.toLowerCase().includes(query)) return;
      const selected = active?.seq === entry.seq;
      const option = el(
        "button",
        {
          class: "widget-picker-option",
          title: fullTitle,
          onclick: () => this.#pick(entry.seq, true),
        },
        el("span", { class: "widget-picker-option-title" }, fullTitle),
        el("span", { class: "widget-picker-option-index" }, `${i + 1}/${entries.length}`),
      );
      option.dataset.seq = String(entry.seq);
      option.setAttribute("role", "option");
      option.setAttribute("aria-selected", String(selected));
      if (focusedSeq !== undefined && option.dataset.seq === focusedSeq) refocus = option;
      items.push(el("li", {}, option));
    });
    if (!items.length) {
      items.push(el("li", { class: "widget-picker-empty" }, "No matching widgets."));
    }
    this.#pickerList.replaceChildren(...items);
    if (refocus) (refocus as HTMLButtonElement).focus({ preventScroll: true });
  }

  #draw() {
    const { entries } = this.#item;
    const at = this.#activeIndex();
    const active = at >= 0 ? entries[at]! : null;
    if (!active) {
      this.#setPickerOpen(false);
      this.#shelf.replaceChildren();
      this.#cardKey = "";
      return;
    }
    const multi = entries.length > 1;
    if (multi) {
      const labels = widgetTabLabels(entries);
      this.#prev.disabled = at <= 0;
      this.#next.disabled = at >= entries.length - 1;
      this.#triggerLabel.textContent = labels[at]!;
      this.#triggerCount.textContent = `${at + 1} of ${entries.length}`;
      this.#trigger.title = active.widget.title || labels[at]!;
      this.#trigger.setAttribute("aria-expanded", String(this.#pickerOpen));
      if (this.#switcher.parentElement !== this.#shelf) this.#shelf.prepend(this.#switcher);
      this.#picker.hidden = !this.#pickerOpen;
      if (this.#pickerOpen) {
        const searchable = entries.length > SEARCH_THRESHOLD;
        this.#pickerSearch.hidden = !searchable;
        if (this.#pickerSearch.value !== this.#pickerQuery) this.#pickerSearch.value = this.#pickerQuery;
        this.#drawPickerList();
        if (this.#picker.parentElement !== this.#shelf) this.#switcher.after(this.#picker);
      } else {
        this.#picker.remove();
      }
    } else {
      this.#setPickerOpen(false);
      this.#switcher.remove();
      this.#picker.remove();
    }
    const expanded = this.#context.opened.has(this.#expandKey(active.seq));
    const rawOpen = this.#context.opened.has(this.#rawKey(active.seq));
    const rawState = this.#rawState(active.seq, rawOpen);
    const nextKey = `${active.seq}|${expanded ? 1 : 0}|${rawState}|${JSON.stringify(active.widget)}`;
    if (nextKey !== this.#cardKey) {
      this.#cardKey = nextKey;
      const raw = rawOpen ? this.#drawRawBody(active.seq) : null;
      const card = drawWidget(active.widget, this.#context.send, {
        expanded,
        raw,
        rawOpen,
        onToggleExpand: () => this.#toggleExpand(active.seq),
        onToggleRaw: () => this.#toggleRaw(active.seq),
      });
      this.#card.replaceChildren(card);
    }
    if (this.#card.parentElement !== this.#shelf) this.#shelf.append(this.#card);
    this.#shelf.classList.toggle("has-switcher", multi);
  }
}
