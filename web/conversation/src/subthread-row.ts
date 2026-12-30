import { badgeIcon, el, icon, isNewTab, type IconName } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { drawSaid } from "./markdown-view.ts";
import { projectIconKey, projectTile } from "./project-icon.ts";
import { toned } from "./pr-view.ts";
import type { Delivered, Id, PullRequestsDrawn, SubthreadDevice, SubthreadProfile, SubthreadProject } from "./proto.ts";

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
export type Shows = {
  title: string;
  mark: Mark;
  said: string;
  project: SubthreadProject | null;
  profile: SubthreadProfile | null;
  device: SubthreadDevice | null;
  time: string;
  pr: PullRequestsDrawn | null;
  isAway?: boolean;
  shown?: Delivered | null;
};

function parseAt(at: string): { seq: number; index: number } | null {
  const dot = at.indexOf(".");
  if (dot < 0) return null;
  const seq = Number(at.slice(0, dot));
  const index = Number(at.slice(dot + 1));
  if (!Number.isInteger(seq) || !Number.isInteger(index) || seq < 0 || index < 0) return null;
  return { seq, index };
}

function projectBadge(project: SubthreadProject): HTMLElement {
  const label = project.icon.kind === "chat" ? project.name : `Project: ${project.name}`;
  const wrap = el("span", { class: "subthread-badge", label }, projectTile(project.icon));
  wrap.setAttribute("role", "img");
  return wrap;
}

function glyphBadge(iconName: string, label: string): HTMLElement {
  const wrap = el("span", { class: "subthread-badge", label }, badgeIcon(iconName));
  wrap.setAttribute("role", "img");
  return wrap;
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
  #projectKey = "";
  #projectEl: HTMLElement | null = null;
  #iconsKey = "";
  #tailKey = "";
  #iconsEl: HTMLElement | null = null;
  #sepEl: HTMLElement | null = null;
  #tailEl: HTMLElement | null = null;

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
    this.#title.dir = "auto";
    this.#shown = el("button", { class: "file subthread-file", hidden: true, onclick: openShown });
    this.el = el("li", { class: "subthread" }, this.#mark, this.#title, this.#facts, icon("opens"), this.#said, this.#shown);
  }

  show({ title, mark, said, project, profile, device, time, pr, isAway = false, shown = null }: Shows) {
    const titleChanged = this.#title.textContent !== title;
    if (titleChanged) this.#title.textContent = title;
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
    const projectKey = project ? `${project.name}:${projectIconKey(project.icon)}` : "";
    const iconsKey = `${projectKey}|${profile?.icon ?? ""}:${profile?.name ?? ""}|${device?.icon ?? ""}:${device?.name ?? ""}`;
    const tailKey = `${time}|${pr?.icon ?? ""}:${pr?.tone ?? ""}:${pr?.words ?? ""}:${pr?.says ?? ""}`;
    const known = `${iconsKey}|${tailKey}`;
    if (titleChanged || known !== this.#known) {
      const details = [project?.name, profile?.name, device?.name, pr?.says].filter(Boolean).join(" · ");
      this.#title.title = details ? `${title}\n${details}` : title;
    }
    if (known === this.#known) return;
    this.#known = known;
    let structureChanged = false;
    if (iconsKey !== this.#iconsKey) {
      this.#iconsKey = iconsKey;
      if (projectKey !== this.#projectKey) {
        this.#projectKey = projectKey;
        this.#projectEl = project ? projectBadge(project) : null;
      }
      const icons: HTMLElement[] = [];
      if (this.#projectEl) icons.push(this.#projectEl);
      if (profile) icons.push(glyphBadge(profile.icon, profile.name));
      if (device) icons.push(glyphBadge(device.icon, device.name));
      if (icons.length) {
        if (this.#iconsEl) {
          this.#iconsEl.replaceChildren(...icons);
        } else {
          this.#iconsEl = el("span", { class: "subthread-icons" }, ...icons);
          structureChanged = true;
        }
      } else if (this.#iconsEl) {
        this.#iconsEl = null;
        structureChanged = true;
      }
    }
    if (tailKey !== this.#tailKey) {
      this.#tailKey = tailKey;
      const tail: HTMLElement[] = [];
      if (pr) tail.push(el("span", { class: "subthread-pr", label: pr.says }, toned(pr.icon as IconName, pr.tone), el("span", {}, pr.words)));
      if (time) tail.push(el("span", { class: "subthread-time" }, time));
      if (tail.length) {
        if (this.#tailEl) {
          this.#tailEl.replaceChildren(...tail);
        } else {
          this.#tailEl = el("span", { class: "subthread-tail" }, ...tail);
          structureChanged = true;
        }
      } else if (this.#tailEl) {
        this.#tailEl = null;
        structureChanged = true;
      }
    }
    if (structureChanged) {
      const parts: HTMLElement[] = [];
      if (this.#iconsEl) parts.push(this.#iconsEl);
      if (this.#iconsEl && this.#tailEl) {
        if (!this.#sepEl) {
          this.#sepEl = el("span", { class: "subthread-sep" });
          this.#sepEl.setAttribute("aria-hidden", "true");
        }
        parts.push(this.#sepEl);
      }
      if (this.#tailEl) parts.push(this.#tailEl);
      this.#facts.replaceChildren(...parts);
    }
  }
}

export function dot(kind: string, label: string): HTMLElement {
  const mark = el("span", { class: kind, label });
  mark.setAttribute("role", "img");
  return mark;
}
