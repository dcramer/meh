import type { Frames } from "./cards/iframe-registry.ts";
import type { MermaidContext } from "./mermaid/view.ts";
import type { Asking } from "./prompt.ts";
import type { Asks, WholeSteps } from "./request-cache.ts";
import type { ArtifactMessageOrigin, Block, BlockRef, ConversationView, GalleryItem, Names, PullRequest, Sender } from "./proto.ts";
import { type ArtifactLinkBlock, artifactIdOf, isArtifactCardBlock } from "./artifact-card.ts";
import { cardThatOpens, drawCard } from "./cards/card.ts";
import { type IconName, el, icon, patch, setIcon } from "./dom.ts";
import { drawFiles } from "./files.ts";
import { type Item, type ItemOf, type Picture, isTimer, needsFix } from "./items.ts";
import { goesOutside, linked, openLink } from "./links.ts";
import { target } from "./markdown.ts";
import { type Send, drawLink, drawSaid } from "./markdown-view.ts";
import { prIcon } from "./pr-view.ts";
import { ARE_SHOWN, Rest, isMany } from "./overflow-toggle.ts";
import { clockOn } from "./time.ts";
import * as words from "./formatters.ts";

export interface ViewContext {
  send: Send;
  frames: Frames;
  mermaid?: MermaidContext;
  readonly hasPanel: boolean;
  readonly names: Names;
  readonly profile: string;
  readonly agent: string;
  readonly view: ConversationView;
  readonly mood: words.Mood;
  readonly wholeSteps: WholeSteps;
  readonly wholeTurns: Asks<true>;
  readonly asking: Asking;
  opened: Set<string>;
  pickedWidgets: Map<string, number>;
  openPicker(close: () => void): () => void;
  keep(node: Element, change: () => void, isGrowing?: boolean): void;
  reading(node: Element): boolean;
  openWhole(ref: BlockRef, inTab?: boolean): void;
  openGallery(items: GalleryItem[], at: number, inTab?: boolean): void;
  look(pictures: Picture[], at: number, from: HTMLElement): void;
  jumpTo(seq: number, words: string[]): void;
}

export interface ItemView {
  readonly el: HTMLElement;
  update(item: Item): void;
  placed?(): void;
  fit?(): void;
  showWhole?(): void;
  tick?(now: number): void;
}

const CHATGPT_USAGE = "https://chatgpt.com/settings/usage";

export function row(item: { key: string }, ...what: (Node | false)[]): HTMLElement {
  return el("div", { class: "entry", key: item.key }, el("div", { class: "what" }, ...what));
}

export function drawParts(parts: words.Part[], send: Send): Node[] {
  return parts.flatMap((part): Node[] => {
    if (typeof part === "string") return part ? [document.createTextNode(part)] : [];
    if ("code" in part) return [el("code", { ...(part.title && { title: part.title }), ...(part.isTyped && { class: "typed" }) }, part.code, part.end && el("span", { class: "end" }, part.end))];
    if ("added" in part) return [el("span", { class: "added" }, `+${part.added}`)];
    if ("removed" in part) return [el("span", { class: "removed" }, `−${part.removed}`)];
    return [el("span", { class: part.isTyped ? "told typed" : "told" }, ...drawSaid(part.said, send))];
  });
}

export function drawThread({ thread, title }: Sender, send: Send): HTMLElement {
  return drawLink("Open this thread", [document.createTextNode(title)], () => send({ call: "openPanel", name: "thread", detail: thread }));
}

export function drawSender(sender: Sender | undefined, send: Send): (Node | string)[] {
  return sender ? ["From ", drawThread(sender, send)] : ["From another thread"];
}

export function drawArtifact({ artifact, name }: ArtifactMessageOrigin, send: Send): (Node | string)[] {
  return [
    "From artifact ",
    drawLink("Open this artifact", [document.createTextNode(name)], () => send({ call: "openPanel", name: "artifact", detail: artifact })),
  ];
}

export function drawNumbered(said: string, pr: PullRequest, send: Send): Node[] {
  const number = `#${pr.number}`;
  const at = said.indexOf(number);
  const open = linked(el("button", { class: "link", title: pr.url }, number), pr.url, send);
  if (at < 0) return [...drawSaid(said, send), document.createTextNode(" "), open];
  return [...drawSaid(said.slice(0, at), send), open, ...drawSaid(said.slice(at + number.length), send)];
}

export function drawMark(item: ItemOf<"pr" | "waited">): SVGSVGElement {
  return item.is === "pr" ? prIcon(item.pr) : icon(isTimer(item) ? "wait" : "note");
}

const TRY_AGAIN_MS = 10_000;

type Line = "question" | "pause" | "pr" | "model" | "note" | "waited" | "yourTurn" | "contact" | "stopped" | "failed";

export class LineView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #mark = el("span", { class: "mark" });
  #body = el("div");
  #button: HTMLButtonElement | null = null;

  constructor(item: ItemOf<Line>, context: ViewContext) {
    this.#context = context;
    this.el = el("div", { class: "entry line", key: item.key }, this.#mark, this.#body);
    this.update(item);
  }

  update(item: Item) {
    const [mark, ...said] = this.#say(item as ItemOf<Line>, Date.now());
    if (typeof mark === "string") setIcon(this.#mark, mark);
    else patch(this.#mark, [mark]);
    patch(this.#body, said);
  }

  #say(item: ItemOf<Line>, now: number): [IconName | SVGSVGElement, ...(Node | string)[]] {
    const { send, names, profile, agent } = this.#context;
    switch (item.is) {
      case "question":
        return ["note", ...drawParts((item.state === "withdrawn" ? words.withdrawn : words.unanswered)(item.question, agent), send)];
      case "pause": {
        const hasKey = names.profiles[profile]?.has_key;
        const said = words.paused(item, words.profileName(names, profile), now, hasKey);
        const signIn = el("button", { class: "button", onclick: () => send({ call: "signIn" }) }, hasKey ? "Replace key" : "Sign in");
        const stop = el("button", { class: "link", onclick: () => send({ call: "dontResume" }) }, "Don't resume");
        const usage = linked(el("button", { class: "link", title: CHATGPT_USAGE }, "See your usage"), CHATGPT_USAGE, send);
        const acts = item.over ? [] : item.signIn ? [signIn] : [...(item.tries ? [usage] : []), ...(item.auto ? [stop] : [])];
        return ["paused", said, ...acts.flatMap((act, i) => [i ? " · " : " ", act])];
      }
      case "pr": {
        const said = drawNumbered(item.note || words.pullRequest(item.pr), item.pr, send);
        return [drawMark(item), ...said, ...(item.canAct && needsFix(item.pr) ? [" ", this.#fix(item.seq, agent)] : [])];
      }
      case "model":
        return ["model", words.modelChanged(item.choice, profile, names)];
      case "note":
        return [item.mark ?? "note", ...drawSaid(item.text, send), ...(item.by ? [" ", drawThread(item.by, send)] : [])];
      case "waited":
        return [drawMark(item), ...drawSaid(item.text, send)];
      case "yourTurn":
        return ["paused", ...drawSaid(item.text, send), " ", this.#resume()];
      case "contact": {
        const open = drawThread(item, send);
        const files = item.files.length ? [drawFiles(item.files, this.#context)] : [];
        if (item.did === "told") return ["told", "Told ", open, ", ", ...drawSaid(words.quoted(item.message), send), ...files];
        if (item.did === "began") return ["told", "Started ", open, ...files];
        if (item.did === "adopted") return ["told", "Adopted ", open];
        if (item.did === "started") return ["told", "Started ", open, ` in ${item.project ?? "its own thread"}`];
        return item.did === "read" ? ["steps", "Read ", open] : ["stopped", "Stopped ", open];
      }
      case "stopped":
        return ["note", `Stopped at ${clockOn(item.at, now)}.`, ...(item.canResume ? [" ", this.#resume()] : [])];
      case "failed": {
        const said = item.error.trim();
        const long = said.includes("\n") || said.length > 200;
        return ["failed", "The turn failed. ", ...(long ? [el("pre", { class: "code" }, said)] : drawSaid(said, send))];
      }
    }
  }

  #resume(): HTMLButtonElement {
    this.#button ??= el("button", { class: "button resume", onclick: ({ currentTarget }) => {
      const button = currentTarget as HTMLButtonElement;
      button.disabled = true;
      setTimeout(() => (button.disabled = false), TRY_AGAIN_MS);
      this.#context.send({ call: "resume" });
    } }, "Resume");
    return this.#button;
  }

  #fix(seq: number, agent: string): HTMLButtonElement {
    this.#button ??= el("button", { class: "button", onclick: ({ currentTarget }) => {
      (currentTarget as HTMLButtonElement).disabled = true;
      this.#context.send({ call: "askToFix", seq });
    } });
    this.#button.textContent = `Ask ${agent === "The agent" ? "the agent" : agent} to fix`;
    return this.#button;
  }
}

function pageCard(block: Extract<Block, { type: "resource_link" }>, ref: BlockRef, context: ViewContext): HTMLElement {
  const [name, at] = [block.name, block.uri].map(words.address) as [string, string];
  const to = target(block.uri);
  const url = to && "url" in to ? to.url : undefined;
  const act = (inTab?: boolean, event?: MouseEvent) => {
    if (url && goesOutside(url, event)) openLink(url, context.send, event);
    else context.send({ call: "openPanel", name: "page", detail: block.uri, ...(inTab && { inTab: true }) });
  };
  return drawCard({ ...block, name }, ref, name === at ? [] : [new Text(at)], context, { act, url, canTab: true });
}

class ArtifactCardControls {
  readonly el: HTMLElement;
  #name = el("span", { class: "name" });
  #detail = el("span", { class: "by" });
  #openBtn: HTMLButtonElement;
  #sideBtn: HTMLButtonElement | null;
  #tabBtn: HTMLButtonElement | null;
  #context: ViewContext;
  #block: ArtifactLinkBlock;
  #id = "";

  constructor(block: ArtifactLinkBlock, context: ViewContext) {
    this.#context = context;
    this.#block = block;
    const about = el("span", { class: "about" }, this.#name, this.#detail);
    const act = (inTab?: boolean) => {
      context.send({ call: "openPanel", name: "artifact", detail: this.#id, ...(inTab && { inTab: true }) });
    };
    this.el = cardThatOpens(
      { icon: "opens", act, canTab: true },
      context.hasPanel,
      block.name || "Artifact",
      el("span", { class: "mark" }, icon("artifact")),
      about,
    );
    this.el.classList.add("artifact-card");
    this.#openBtn = this.el instanceof HTMLButtonElement ? this.el : this.el.querySelector<HTMLButtonElement>(".card-open")!;
    const acts = this.el.querySelectorAll<HTMLButtonElement>(".card-acts > button");
    this.#sideBtn = acts[0] ?? null;
    this.#tabBtn = acts[1] ?? null;
    this.update(block);
  }

  update(block: ArtifactLinkBlock) {
    this.#block = block;
    this.#id = artifactIdOf(block);
    const name = this.#context.names.artifacts?.[this.#id] || block.name || "Artifact";
    const detail = block.mime || "Artifact";
    const tip = detail ? `${name}\n${detail}` : name;
    this.#name.textContent = name;
    this.#detail.textContent = detail;
    this.#openBtn.title = tip;
    if (this.#openBtn !== this.el) this.#openBtn.setAttribute("aria-label", name);
    if (this.#sideBtn) {
      const label = `Open ${name} in split`;
      this.#sideBtn.title = label;
      this.#sideBtn.setAttribute("aria-label", label);
    }
    if (this.#tabBtn) {
      const label = `Open ${name} expanded`;
      this.#tabBtn.title = label;
      this.#tabBtn.setAttribute("aria-label", label);
    }
  }

  rename() {
    this.update(this.#block);
  }
}

export class CardView implements ItemView {
  readonly el: HTMLElement;
  #artifact: ArtifactCardControls | null = null;

  constructor(item: ItemOf<"card">, context: ViewContext) {
    const { block, ref } = item.placed;
    const isPage = item.by === "preview" && block.type === "resource_link";
    if (isArtifactCardBlock(block, item.by)) {
      this.#artifact = new ArtifactCardControls(block, context);
      this.el = row(item, this.#artifact.el);
      return;
    }
    this.el = row(
      item,
      isPage
        ? pageCard(block, ref, context)
        : drawCard(block, ref, drawParts(words.madeBy(item.by), context.send), context, undefined, item.beside),
    );
  }

  update(item: Item) {
    if (!this.#artifact || item.is !== "card") return;
    const { block } = item.placed;
    if (isArtifactCardBlock(block, item.by)) this.#artifact.update(block);
  }

  rename() {
    this.#artifact?.rename();
  }
}

export class PlanView implements ItemView {
  readonly el: HTMLElement;
  #list = el("ol", { class: "plan", label: "Plan" });
  #lines: HTMLElement[] = [];
  #context: ViewContext;
  #item: ItemOf<"plan">;
  #rest = new Rest(() => this.#toggle());

  constructor(item: ItemOf<"plan">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.el = row(item, this.#list);
    this.update(item);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"plan">;
    const { items } = this.#item;
    const isOpen = this.#context.opened.has(this.#key);
    const shown = isMany(items.length) && !isOpen ? words.nextInPlan(items, ARE_SHOWN) : items;
    shown.forEach(({ text, status }, i) => {
      const line = (this.#lines[i] ??= el("li", {}, el("span", { class: "mark" }), el("span")));
      line.className = status;
      setIcon(line.firstElementChild!, status);
      patch(line.lastElementChild!, drawSaid(text, this.#context.send));
      if (this.#list.children[i] !== line) this.#list.insertBefore(line, this.#list.children[i] ?? null);
    });
    for (const line of this.#lines.splice(shown.length)) line.remove();
    this.#rest.el.remove();
    if (!isMany(items.length)) return;
    this.#rest.show(words.restOfPlan(items, shown), isOpen);
    this.#list.append(this.#rest.el);
  }

  get #key(): string {
    return `plan ${this.#item.key}`;
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#list, () => {
      if (!opened.delete(this.#key)) opened.add(this.#key);
      this.update(this.#item);
    });
    this.#rest.focus();
  }
}
