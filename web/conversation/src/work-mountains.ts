import { el, make } from "./dom.ts";
import { stepParts, textOf } from "./formatters.ts";
import { type ItemOf, type PlacedStep, type Stretch, withItsOwn } from "./items.ts";

type Group = ItemOf<"steps" | "away">;
type Interval = { calls: number; last?: PlacedStep };

export function activity(groups: Group[], fromMs: number) {
  const steps = groups.flatMap((group) => group.is === "steps" ? withItsOwn(group.steps) : []);
  const skipped = groups.reduce((sum, group) => sum + (group.is === "away" ? group.calls : 0), 0);
  if (skipped) {
    const count = skipped + steps.length;
    return { bins: [{ calls: count }] as Interval[], span: 0, count };
  }
  const end = steps.reduce((end, step) => Math.max(end, step.workedMs - fromMs), 0);
  let span = 10_000;
  while (end >= span * 10) span *= 2;
  const bins: Interval[] = [];
  for (const step of steps) {
    const i = Math.max(0, Math.floor((step.workedMs - fromMs) / span));
    while (bins.length <= i) bins.push({ calls: 0 });
    const bin = bins[i]!;
    bin.calls++;
    if (!bin.last || bin.last.workedMs <= step.workedMs) bin.last = step;
  }
  return { bins, span, count: steps.length };
}

function time(ms: number) {
  return `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, "0")}`;
}

let serial = 0;
function peak(i: number, calls: number) {
  const svg = make("svg", { viewBox: "0 0 28 32", preserveAspectRatio: "none", "aria-hidden": "true" });
  if (!calls) {
    svg.append(make("path", { d: "M0 30H28", opacity: ".42" }));
    return svg;
  }
  const top = [11, 17, 12, 15, 9, 16, 14][i % 7]!;
  const height = Math.min(28, 9 + 3 * calls);
  const slope: [number, number][] = i % 3 === 0
    ? [[1, .32], [top - 5, .6], [top, 1], [top + 4, .8], [top + 6, .86], [26, .34]]
    : i % 3 === 1
    ? [[1, .42], [top - 6, .74], [top - 3, .69], [top, 1], [top + 5, .58], [25, .22]]
    : [[top - 3, .73], [top, 1], [top + 6, .49], [top + 10, .62]];
  const d = `M${i ? -6 : 0} 30` + slope.map(([x, y]) => `L${x} ${(30 - y * height).toFixed(1)}`).join("") + "L32 30";
  const id = `peak-${++serial}`;
  const clip = make("clipPath", { id });
  clip.append(make("path", { d }));
  const shade = make("g", { "clip-path": `url(#${id})` });
  const hatch = (start: number, end: number) => {
    let lines = "";
    for (let x = start; x < end; x += 2.4) lines += `M${x.toFixed(1)} 30l-14 -30`;
    return lines;
  };
  shade.append(make("path", { d: hatch(-6, top), opacity: ".25" }), make("path", { d: hatch(top, 44), opacity: ".84" }));
  svg.append(clip, make("path", { d, fill: "var(--ink)", "stroke-width": "1.35" }), shade);
  return svg;
}

export class WorkMountains {
  #tip = el("span", { class: "peak-info", hidden: true });
  readonly el = el("div", { class: "mountains", hidden: true, label: "Inspect activity" }, this.#tip);
  #data: ReturnType<typeof activity> = { bins: [], span: 0, count: 0 };
  #groups: { item: Group; rev: number }[] = [];
  #from = 0;
  #index = 0;
  #pointerX: number | null = null;

  constructor() {
    const node = this.el;
    node.tabIndex = 0;
    node.setAttribute("role", "slider");
    node.setAttribute("aria-valuemin", "1");
    const point = (event: PointerEvent) => {
      this.#pointerX = event.clientX;
      const i = this.#peakAt(event.clientX);
      if (i !== this.#index || this.#tip.hidden) this.#inspect(i);
    };
    node.onpointerdown = (event) => {
      node.focus({ preventScroll: true });
      point(event);
    };
    node.onpointermove = point;
    node.onpointerleave = (event) => { if (event.pointerType !== "touch") this.#hide(); };
    node.onfocus = () => this.#inspect(this.#index);
    node.onblur = () => this.#hide();
    node.onkeydown = (event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        this.#hide();
        node.blur();
        return;
      }
      const keys: Record<string, number> = {
        ArrowRight: this.#index + 1, ArrowUp: this.#index + 1, End: this.#data.bins.length - 1,
        ArrowLeft: this.#index - 1, ArrowDown: this.#index - 1, Home: 0,
      };
      const index = keys[event.key];
      if (index === undefined) return;
      this.#pointerX = null;
      event.preventDefault();
      event.stopPropagation();
      this.#inspect(index);
    };
  }

  #peakAt(x: number) {
    const box = this.el.getBoundingClientRect();
    return box.width ? Math.floor((x - box.left) * this.#data.bins.length / box.width) : 0;
  }

  show(stretch: Stretch, news: boolean) {
    this.el.classList.toggle("mini", stretch.settled);
    const groups = [...stretch.work].filter((item) => item.is === "steps" || item.is === "away");
    if (stretch.fromMs === this.#from && groups.length === this.#groups.length &&
        groups.every((item, i) => item === this.#groups[i]?.item && item.rev === this.#groups[i]?.rev)) return;
    this.#from = stretch.fromMs;
    this.#groups = groups.map((item) => ({ item, rev: item.rev }));
    const before = this.#data;
    const { bins, span, count } = this.#data = activity(groups, stretch.fromMs);
    this.el.hidden = !count;
    if (!count) {
      this.#hide();
      this.el.replaceChildren(this.#tip);
      return;
    }
    if (span !== before.span || bins.some((bin, i) => bin.calls !== before.bins[i]?.calls) || bins.length !== before.bins.length) {
      const grow = news && !stretch.settled && count > before.count && this.el.isConnected && !document.hidden;
      for (const [i, { calls }] of bins.entries()) {
        if (before.bins[i]?.calls === calls) continue;
        const next = peak(i, calls);
        if (grow && i === bins.length - 1) next.classList.add("growing");
        const old = this.el.children[i];
        if (old && old !== this.#tip) old.replaceWith(next);
        else this.#tip.before(next);
      }
      while (this.el.childElementCount > bins.length + 1) this.#tip.previousElementSibling!.remove();
      this.el.style.setProperty("--peaks", String(bins.length));
      this.el.setAttribute("aria-valuemax", String(bins.length));
    }
    const selection = this.#pointerX !== null ? this.#peakAt(this.#pointerX) : before.span ? this.#index : bins.length - 1;
    this.#inspect(selection, !this.#tip.hidden);
  }

  #inspect(index: number, show = true) {
    const { bins, span } = this.#data;
    const i = Math.max(0, Math.min(index, bins.length - 1));
    const bin = bins[i];
    if (!bin) return;
    const start = time(i * span);
    const end = time(i === bins.length - 1 && bin.last ? Math.max(0, bin.last.workedMs - this.#from) : (i + 1) * span);
    const calls = `${bin.calls} tool call${bin.calls === 1 ? "" : "s"}`;
    const when = span ? `${start === end ? start : start + "–" + end} · ${calls}` : calls;
    const what = bin.last ? textOf(stepParts(bin.last).what) : "";
    this.#index = i;
    this.el.setAttribute("aria-valuenow", String(i + 1));
    this.el.setAttribute("aria-valuetext", [when, what].filter(Boolean).join(", "));
    if (!show) return;
    this.el.querySelector(".inspected")?.classList.remove("inspected");
    this.el.children[i]?.classList.add("inspected");
    this.#tip.replaceChildren(el("span", {}, when), what);
    this.#tip.hidden = false;
  }

  #hide() {
    this.#pointerX = null;
    this.el.querySelector(".inspected")?.classList.remove("inspected");
    this.#tip.hidden = true;
    this.#tip.replaceChildren();
  }
}
