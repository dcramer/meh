import { el, icon } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { drawSaid } from "./markdown-view.ts";
import { prIcon } from "./pr-view.ts";
import type { Id, PullRequest } from "./proto.ts";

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
export type Shows = { title: string; mark: Mark; said: string; device: string; facts: string; pr: PullRequest | null; isAway?: boolean };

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

  show({ title, mark, said, device, facts, pr, isAway = false }: Shows) {
    if (this.#title.textContent !== title) this.#title.textContent = title;
    const drawn = `${mark} ${isAway} ${said}`;
    if (drawn !== this.#drawn) {
      this.#drawn = drawn;
      this.el.classList.toggle("is-away", isAway);
      this.#mark.replaceChildren(MARKS[mark]());
      this.#said.hidden = !said;
      this.#said.replaceChildren(...drawSaid(said, this.#context.send));
    }
    const known = `${device} ${facts} ${pr?.state} ${pr?.status}`;
    if (known === this.#known) return;
    this.#known = known;
    const at = pr ? facts.indexOf(`#${pr.number}`) : -1;
    const on = device && el("span", { class: "device" }, facts ? `${device}, ` : device);
    this.#facts.replaceChildren(...(on ? [on] : []), ...(pr ? [facts.slice(0, at), prIcon(pr), facts.slice(at)] : [facts]));
  }
}

export function dot(kind: string, label: string): HTMLElement {
  const mark = el("span", { class: kind, label });
  mark.setAttribute("role", "img");
  return mark;
}
