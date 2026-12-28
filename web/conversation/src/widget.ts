import { el, icon } from "./dom.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import type { Item, ItemOf, PlacedWidget } from "./items.ts";
import { openLink } from "./links.ts";
import type { Send } from "./markdown-view.ts";
import type { Widget, WidgetBlock, WidgetRow, WidgetStat, WidgetTone } from "./proto.ts";
import { widgetTabLabels } from "./words.ts";

function toneClass(tone?: WidgetTone | null): string {
  if (tone === "good" || tone === "warn" || tone === "bad") return ` is-${tone}`;
  return "";
}

function drawStat(stat: WidgetStat): HTMLElement {
  return el(
    "div",
    { class: "widget-stat" },
    el("dt", { class: "widget-stat-label" }, stat.label),
    el(
      "dd",
      { class: `widget-stat-value${toneClass(stat.tone)}` },
      stat.value,
      stat.detail ? el("span", { class: "widget-stat-detail" }, stat.detail) : null,
    ),
  );
}

function drawRow(row: WidgetRow): HTMLElement {
  const depth = Math.min(Math.max(row.indent ?? 0, 0), 8);
  const item = el(
    "li",
    { class: "widget-row" },
    el(
      "div",
      { class: "widget-row-main" },
      row.tone && row.tone !== "unknown" ? el("span", { class: `widget-dot${toneClass(row.tone)}` }) : null,
      el(
        "div",
        { class: "widget-row-text" },
        el("span", { class: row.mono ? "widget-row-title is-mono" : "widget-row-title" }, row.title),
        row.detail ? el("span", { class: "widget-row-detail" }, row.detail) : null,
        row.body ? el("p", { class: "widget-row-body" }, row.body) : null,
      ),
    ),
    row.says ? el("span", { class: "widget-row-says" }, row.says) : null,
  );
  if (depth > 0) item.style.setProperty("--depth", String(depth));
  return item;
}

function drawBlock(block: WidgetBlock): HTMLElement | null {
  switch (block.block) {
    case "heading":
      return el("h4", { class: "widget-heading" }, block.text);
    case "text":
      return el("p", { class: "widget-text" }, block.text);
    case "quiet":
      return el("p", { class: "widget-quiet" }, block.text);
    case "stats":
      return el("dl", { class: "widget-stats" }, ...block.stats.map(drawStat));
    case "facts":
      return el(
        "dl",
        { class: "widget-facts" },
        ...block.rows.flatMap(([label, value]) => [
          el("dt", { class: "widget-fact-key" }, label),
          el("dd", { class: "widget-fact-val" }, value),
        ]),
      );
    case "rows":
      return el("ul", { class: "widget-rows" }, ...block.rows.map(drawRow));
    default:
      return null;
  }
}

export function drawWidget(widget: Widget, send: Send): HTMLElement {
  const link = widget.link && widget.link.url.startsWith("https://")
    ? el(
        "button",
        {
          class: "widget-link",
          title: widget.link.url,
          onclick: (event) => openLink(widget.link!.url, send, event),
        },
        widget.link.label,
        icon("outside"),
      )
    : null;
  const head = widget.title || link
    ? el("div", { class: "widget-head" }, widget.title ? el("span", { class: "widget-title" }, widget.title) : el("span", {}), link)
    : null;
  const blocks = widget.blocks.map(drawBlock).filter((node): node is HTMLElement => node !== null);
  return el("div", { class: "widget" }, head, el("div", { class: "widget-body" }, ...blocks));
}

export class WidgetShelfView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #item: ItemOf<"widgets">;
  #shelf = el("div", { class: "widget-shelf" });
  #tabs = el("div", { class: "widget-tabs", label: "Tool widgets" });
  #tabButtons = new Map<number, HTMLButtonElement>();
  #card = el("div", { class: "widget-shelf-card" });
  #activeSeq: number | null = null;
  #activeJson = "";
  #needsScroll = false;

  constructor(item: ItemOf<"widgets">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.#tabs.setAttribute("role", "tablist");
    this.el = row(item, this.#shelf);
    this.#draw(true);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"widgets">;
    this.#draw(false);
  }

  placed() {
    if (this.#needsScroll) this.#revealActive();
  }

  #active(): PlacedWidget | null {
    const { entries } = this.#item;
    if (!entries.length) return null;
    const picked = this.#context.pickedWidgets.get(this.#item.key);
    return (picked !== undefined ? entries.find((entry) => entry.seq === picked) : undefined) ?? entries.at(-1)!;
  }

  #revealActive() {
    this.#needsScroll = false;
    if (!this.#tabs.isConnected) return;
    const active = this.#active();
    const tab = active ? this.#tabButtons.get(active.seq) : undefined;
    tab?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  #pick(seq: number, focus = false) {
    if (this.#active()?.seq === seq) return;
    this.#context.keep(this.el, () => {
      this.#context.pickedWidgets.set(this.#item.key, seq);
      this.#draw(true);
    });
    const tab = this.#tabButtons.get(seq);
    if (focus) tab?.focus();
    tab?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  #draw(scrollToActive: boolean) {
    const { entries } = this.#item;
    const active = this.#active();
    if (!active) {
      this.#shelf.replaceChildren();
      this.#tabButtons.clear();
      this.#activeSeq = null;
      this.#activeJson = "";
      return;
    }
    const hadScroll = this.#tabs.scrollLeft;
    const activeChanged = this.#activeSeq !== active.seq;
    const hasTabs = entries.length > 1;
    if (hasTabs) {
      const labels = widgetTabLabels(entries);
      const keepSeqs = new Set(entries.map((entry) => entry.seq));
      for (const [seq, button] of this.#tabButtons) {
        if (keepSeqs.has(seq)) continue;
        button.remove();
        this.#tabButtons.delete(seq);
      }
      let cursor = this.#tabs.firstElementChild;
      entries.forEach((entry, i) => {
        const selected = entry.seq === active.seq;
        let tab = this.#tabButtons.get(entry.seq);
        if (!tab) {
          tab = el("button", { class: "widget-tab" });
          tab.setAttribute("role", "tab");
          tab.addEventListener("click", () => this.#pick(entry.seq));
          tab.addEventListener("keydown", (event) => {
            const current = this.#item.entries.findIndex((one) => one.seq === entry.seq);
            if (current < 0) return;
            let next = -1;
            if (event.key === "ArrowRight") next = (current + 1) % this.#item.entries.length;
            else if (event.key === "ArrowLeft") next = (current - 1 + this.#item.entries.length) % this.#item.entries.length;
            else if (event.key === "Home") next = 0;
            else if (event.key === "End") next = this.#item.entries.length - 1;
            if (next < 0) return;
            event.preventDefault();
            this.#pick(this.#item.entries[next]!.seq, true);
          });
          this.#tabButtons.set(entry.seq, tab);
        }
        const label = labels[i]!;
        if (tab.textContent !== label) tab.textContent = label;
        const fullTitle = entry.widget.title || label;
        if (tab.title !== fullTitle) tab.title = fullTitle;
        tab.setAttribute("aria-selected", String(selected));
        tab.tabIndex = selected ? 0 : -1;
        if (tab === cursor) cursor = cursor.nextElementSibling;
        else this.#tabs.insertBefore(tab, cursor);
      });
      if (this.#tabs.parentElement !== this.#shelf) this.#shelf.prepend(this.#tabs);
      if (!scrollToActive && !activeChanged) this.#tabs.scrollLeft = hadScroll;
    } else {
      this.#tabs.remove();
      this.#tabButtons.clear();
    }
    const nextJson = JSON.stringify(active.widget);
    if (activeChanged || nextJson !== this.#activeJson) {
      this.#activeSeq = active.seq;
      this.#activeJson = nextJson;
      this.#card.replaceChildren(drawWidget(active.widget, this.#context.send));
    }
    if (this.#card.parentElement !== this.#shelf) this.#shelf.append(this.#card);
    this.#shelf.classList.toggle("has-tabs", hasTabs);
    if (hasTabs && (scrollToActive || activeChanged)) {
      if (this.#tabs.isConnected) this.#revealActive();
      else this.#needsScroll = true;
    }
  }
}
