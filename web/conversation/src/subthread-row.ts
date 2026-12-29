import { el, icon, isNewTab, type IconName } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { drawSaid } from "./markdown-view.ts";
import { toned } from "./pr-view.ts";
import type { Delivered, Id, PullRequestsDrawn } from "./proto.ts";

const MARKS = {
  needsYou: () => dot("needs-you", "Needs you"),
  needsYouAndRuns: () => dot("needs-you is-working", "Needs you, still running"),
  running: () => icon("running"),
  later: () => icon("later"),
  done: () => icon("done"),
  stopped: () => icon("stopped"),
  failed: () => dot("dot is-failed", "Failed"),
};

export type Mark = keyof typeof MARKS;
export type Shows = { title: string; mark: Mark; said: string; project: string; device: string; facts: string; pr: PullRequestsDrawn | null; isAway?: boolean; shown?: Delivered | null };

function parseAt(at: string): { seq: number; index: number } | null {
  const dot = at.indexOf(".");
  if (dot < 0) return null;
  const seq = Number(at.slice(0, dot));
  const index = Number(at.slice(dot + 1));
  if (!Number.isInteger(seq) || !Number.isInteger(index) || seq < 0 || index < 0) return null;
  return { seq, index };
}

export class SubthreadRow {
  readonly el: HTMLElement;
  #thread: Id;
  #context: ViewContext;
  #title: HTMLElement;
  #mark = el("span", { class: "mark" });
  #facts = el("span", { class: "facts" });
  #said = el("p");
  #shown: HTMLButtonElement;
  #delivery: Delivered | null = null;
  #shownKey = "";
  #drawn = "";
  #known = "";

  constructor(thread: Id, context: ViewContext) {
    this.#thread = thread;
    this.#context = context;
    const open = () => context.send({ call: "openPanel", name: "thread", detail: thread });
    const openShown = (event: MouseEvent) => {
      event.stopPropagation();
      const shown = this.#delivery;
      const at = shown ? parseAt(shown.at) : null;
      if (!shown || !at) return;
      const inTab = context.hasPanel && isNewTab(event);
      context.send({ call: "openSubthreadThing", subthread: this.#thread, at, title: shown.title, kind: shown.kind, ...(inTab && { inTab: true }) });
    };
    this.#title = el("button", { class: "title", title: "Open this subthread", onclick: open });
    this.#shown = el("button", { class: "file subthread-file", hidden: true, onclick: openShown });
    this.el = el("li", { class: "subthread" }, this.#mark, this.#title, this.#facts, icon("opens"), this.#said, this.#shown);
  }

  show({ title, mark, said, project, device, facts, pr, isAway = false, shown = null }: Shows) {
    if (this.#title.textContent !== title) this.#title.textContent = title;
    const drawn = `${mark} ${isAway} ${said}`;
    if (drawn !== this.#drawn) {
      this.#drawn = drawn;
      this.el.classList.toggle("is-away", isAway);
      this.#mark.replaceChildren(MARKS[mark]());
      this.#said.hidden = !said;
      this.#said.replaceChildren(...drawSaid(said, this.#context.send, { linkFiles: false }));
    }
    const valid = shown && parseAt(shown.at) ? shown : null;
    const shownKey = valid ? `${valid.at} ${valid.kind} ${valid.title}` : "";
    if (shownKey !== this.#shownKey) {
      this.#shownKey = shownKey;
      this.#delivery = valid;
      this.#shown.hidden = !valid;
      this.#shown.title = valid?.title ?? "";
      this.#shown.replaceChildren(...(valid ? [icon("file"), el("span", { class: "name" }, valid.title)] : []));
    }
    const known = `${project} ${device} ${facts} ${pr?.icon} ${pr?.says}`;
    if (known === this.#known) return;
    this.#known = known;
    const on = device && el("span", { class: "device" }, project ? `, ${device}` : facts ? `${device}, ` : device);
    this.#facts.replaceChildren(project, ...(on ? [on] : []), project && facts ? ", " : "", ...(pr ? [toned(pr.icon as IconName, pr.tone)] : []), facts);
    this.#facts.title = pr?.says ?? "";
  }
}

export function dot(kind: string, label: string): HTMLElement {
  const mark = el("span", { class: kind, label });
  mark.setAttribute("role", "img");
  return mark;
}
