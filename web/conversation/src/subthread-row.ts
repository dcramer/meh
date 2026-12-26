import { el, icon, type IconName } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { drawSaid } from "./markdown-view.ts";
import { toned } from "./pr-view.ts";
import type { Id, PullRequestsDrawn } from "./proto.ts";

const MARKS = {
  needsYou: () => dot("needs-you", "Needs you"),
  needsYouAndRuns: () => dot("needs-you is-working", "Needs you, still running"),
  running: () => icon("running"),
  background: () => icon("background"),
  later: () => icon("later"),
  done: () => icon("done"),
  stopped: () => icon("stopped"),
  failed: () => dot("dot is-failed", "Failed"),
};

export type Mark = keyof typeof MARKS;
export type Shows = { title: string; mark: Mark; said: string; project: string; device: string; facts: string; pr: PullRequestsDrawn | null; isAway?: boolean };

export class SubthreadRow {
  readonly el: HTMLElement;
  #context: ViewContext;
  #title: HTMLElement;
  #mark = el("span", { class: "mark" });
  #facts = el("span", { class: "facts" });
  #said = el("p");
  #drawn = "";
  #known = "";

  constructor(thread: Id, context: ViewContext) {
    this.#context = context;
    const open = () => context.send({ call: "openPanel", name: "thread", detail: thread });
    this.#title = el("button", { class: "title", title: "Open this subthread", onclick: open });
    this.el = el("li", { class: "subthread" }, this.#mark, this.#title, this.#facts, icon("opens"), this.#said);
  }

  show({ title, mark, said, project, device, facts, pr, isAway = false }: Shows) {
    if (this.#title.textContent !== title) this.#title.textContent = title;
    const drawn = `${mark} ${isAway} ${said}`;
    if (drawn !== this.#drawn) {
      this.#drawn = drawn;
      this.el.classList.toggle("is-away", isAway);
      this.#mark.replaceChildren(MARKS[mark]());
      this.#said.hidden = !said;
      this.#said.replaceChildren(...drawSaid(said, this.#context.send, { linkFiles: false }));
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
