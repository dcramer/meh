import { type IconName, el, icon, iconButton, isNewTab } from "../dom.ts";
import { openLink } from "../links.ts";
import { copyButton, type Send } from "../markdown-view.ts";
import { target } from "../markdown.ts";
import { blobUrl, drawCleared, isCleared, wentWithThread } from "../media-store.ts";
import { shownPathOf } from "../items.ts";
import type { Folds } from "../markdown-view.ts";
import type { BesideBlock, Block, BlockRef, Data, GalleryItem } from "../proto.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerCardTarget } from "../replies/text.ts";
import { app } from "./app.ts";
import { type Opening, cardHead, cardMark, kindIcon, kindWords } from "./card-head.ts";
import { foldButton, folded } from "./card-fold.ts";
import { chart } from "./chart.ts";
import { code } from "./code.ts";
import { type Component, IN_THREAD, type Its, WHOLE } from "./component.ts";
import { data } from "./data.ts";
import { diff } from "./diff.ts";
import { type Frames, keyOf } from "./iframe-registry.ts";
import { html } from "./html.ts";
import { type Kind, isCopied, kindOf } from "./mime.ts";
import { mermaidCard } from "./mermaid.ts";
import { model } from "./model.ts";
import { picture } from "./image.ts";
import { prose } from "./markdown.ts";
import { sound } from "./audio.ts";
import { table } from "./table.ts";
import { video } from "./video.ts";
import type { MermaidContext } from "../mermaid/view.ts";

const ONLY_ITS_NAME: Component = { draws: () => null };
const FOLDS: ReadonlySet<Kind> = new Set(["prose", "mermaid", "table", "chart", "diff", "data", "code"]);

const COMPONENTS: Record<Kind, Component> = {
  picture, model, html, app, sound, video, prose, mermaid: mermaidCard, table, chart, diff, data, code,
  link: ONLY_ITS_NAME,
  file: ONLY_ITS_NAME,
};

export interface Panel {
  readonly hasPanel: boolean;
  openWhole(ref: BlockRef, inTab?: boolean): void;
  openGallery(items: GalleryItem[], at: number, inTab?: boolean): void;
}

export interface CardContext extends Panel, Omit<Folds, "key"> {
  send: Send;
  frames: Frames;
  mermaid?: MermaidContext;
}

type Draws = Pick<CardContext, "send" | "frames" | "mermaid">;
type App = Extract<Block, { type: "app" }>;

export function drawCard(
  block: Block,
  ref: BlockRef,
  by: Node[],
  context: CardContext,
  openItself?: Omit<Opens, "icon">,
  beside?: readonly BesideBlock[],
): HTMLElement {
  if (isGone(block)) return clearedCard(block);
  if (block.type === "app" && !block.card) return appCard(block, ref, context);
  const { send, frames, opened, keep, mermaid } = context;
  const name = nameOf(block);
  const kind = kindOf(block);
  const from = by.length ? el("span", { class: "by" }, ...by) : el("span", { class: "by is-kind" }, kindWords(block));
  const about = el("span", { class: "about" }, el("span", { class: "name" }, name), from);
  const opens: Opens | null = openItself
    ? (context.hasPanel ? { icon: openingIcon(context), ...openItself } : null)
    : canOpen(block, context)
      ? openingOf(block, ref, context)
      : null;
  if (block.type === "resource_link" && opens) {
    const card = cardThatOpens(opens, context.hasPanel, kindIcon(block), about);
    card.title = [name, by.length ? from.textContent : ""].filter(Boolean).join("\n");
    return card;
  }
  const { has, draws } = COMPONENTS[kind];
  const hasLine = has?.(block) === "line";
  const unfold = () => keep(frames.unfolded.has(keyOf(ref)) ? more! : card, () => frames.unfold(ref));
  const more: HTMLButtonElement | undefined = has?.(block) === "more" ? foldButton(unfold) : undefined;
  const line = hasLine ? el("span", { class: "media-line" }) : undefined;
  const path = shownPathOf(block);
  const folds: Folds = { key: `card ${keyOf(ref)}`, opened, keep };
  const its: Its = { ref, name, ...(path && { path }), ...(beside?.length && { beside }), isWhole: false, most: IN_THREAD, send, frames, folds, mermaid, line, more, cleared: () => card.replaceWith(clearedCard(block)) };
  const preview = draws(block, its);
  const shown = FOLDS.has(kind) && preview instanceof HTMLElement ? folded(preview, folds) : [preview, more];
  const card = el(
    "figure",
    { class: "card", label: name },
    cardHead({
      mark: kindIcon(block),
      about,
      line,
      actions: [
        isCopied(block) && copyButton(() => send({ call: "copyBlock", block: ref }), `Copy ${name}`),
        isSaved(block) && iconButton("save", `Save ${name}`, () => send({ call: "saveBlock", block: ref })),
      ],
      opening: opens && openingFor(opens, name, context.hasPanel),
    }),
    ...shown,
  );
  const source = sourceFromIts(its);
  if (source) registerCardTarget(card, source);
  return card;
}

function appCard(block: App, ref: BlockRef, context: CardContext): HTMLElement {
  const { send, frames, hasPanel } = context;
  const name = nameOf(block);
  const from = `App from ${block.server}`;
  const card = el(
    "figure",
    { class: "card app", label: from },
    cardHead({
      mark: kindIcon(block),
      about: el("span", { class: "about" }, el("span", { class: "name" }, name), el("span", { class: "by" }, from)),
      opening: openingFor(openingOf(block, ref, context), name, hasPanel),
    }),
    app.draws(block, { ref, name, isWhole: false, most: IN_THREAD, send, frames, cleared: () => card.replaceWith(clearedCard(block)) }),
  );
  const source = sourceFromIts({ ref, name });
  if (source) registerCardTarget(card, source);
  return card;
}

export function drawWhole(block: Block, ref: BlockRef, { send, frames, mermaid, path, beside }: Draws & { path?: string; beside?: readonly BesideBlock[] }): HTMLElement {
  const name = nameOf(block);
  const { draws, whole } = COMPONENTS[kindOf(block)];
  const inPlace = () => el("div", { class: "still" }, clearedCard(block));
  if (isGone(block)) return el("div", { class: "whole", label: name }, inPlace());
  let root: HTMLElement | null = null;
  const cleared = () => root?.replaceChildren(inPlace());
  const its: Its = { ref, name, ...(path && { path }), ...(beside?.length && { beside }), isWhole: true, most: WHOLE, send, frames, mermaid, cleared };
  const source = sourceFromIts(its);
  root = whole
    ? whole(block, its)
    : el(
        "div",
        { class: "whole", label: name },
        draws(block, its) ?? el("p", { class: "still" }, "meh can't show this kind of file. Save it and open it in something else."),
      );
  if (source) registerCardTarget(root, source);
  return root;
}

const isSaved = (block: Block) => (block.type === "app" ? !!(block.card?.original ?? block.card?.drawn) : block.type !== "resource_link");

function filesOf(block: Block): Data[] {
  if (block.type !== "app") return "data" in block ? [block.data] : [];
  return [block.html, block.given, block.card?.drawn?.data].filter((data) => data !== undefined);
}

function isGone(block: Block): boolean {
  return wentWithThread(block) || filesOf(block).some((data) => "blob" in data && isCleared(blobUrl(data)));
}

const clearedCard = (block: Block) => drawCleared(nameOf(block), kindOf(block) === "picture" ? "noPicture" : "noFile");

export type Opens = { icon: IconName; act: (inTab?: boolean, event?: MouseEvent) => void; url?: string; canTab?: boolean };

const inNewTab = ({ canTab }: Opens, hasPanel: boolean, event: MouseEvent) => hasPanel && !!canTab && isNewTab(event);

const openingFor = (opens: Opens, name: string, hasPanel: boolean): Opening => ({
  icon: opens.icon,
  label: `Open ${name}`,
  act: (event) => opens.act(inNewTab(opens, hasPanel, event), event),
});

export function cardThatOpens(opens: Opens, hasPanel: boolean, mark: IconName | Node, about: HTMLElement): HTMLButtonElement {
  const card = el(
    "button",
    { class: "card-button", onclick: (event) => opens.act(inNewTab(opens, hasPanel, event), event) },
    typeof mark === "string" ? cardMark(mark) : mark,
    about,
    icon(opens.icon),
  );
  if (opens.url) card.dataset.url = opens.url;
  return card;
}

function canOpen(block: Block, context: CardContext): boolean {
  return context.hasPanel || COMPONENTS[kindOf(block)] !== ONLY_ITS_NAME || leadsTo(block) !== null;
}

const leadsTo = (block: Block) => (block.type === "resource_link" ? target(block.uri) : null);

export const openingIcon = ({ hasPanel }: Panel): IconName => (hasPanel ? "panel" : "expand");

function openingOf(block: Block, ref: BlockRef, context: CardContext): Opens {
  const { send, openWhole } = context;
  const to = leadsTo(block);
  if (to && "url" in to) return { icon: "outside", act: (_inTab, event) => openLink(to.url, send, event), url: to.url };
  if (to && "thread" in to) return { icon: "opens", act: () => send({ call: "openPanel", name: "thread", detail: to.thread }) };
  if (to) {
    return {
      icon: openingIcon(context),
      canTab: true,
      act: (inTab) => send({ call: "openPanel", name: "file", detail: to.path, ...(inTab && { inTab: true }) }),
    };
  }
  return {
    icon: openingIcon(context),
    canTab: true,
    act: (inTab) => openWhole(ref, inTab),
  };
}

export function nameOf(block: Block): string {
  if ("card" in block && block.card) return block.card.name;
  switch (block.type) {
    case "image":
      return block.name ?? "Image";
    case "audio":
      return "Audio";
    case "resource_link":
      return block.name || lastPart(block.uri);
    case "resource":
      return lastPart(block.uri);
    case "app":
      return lastPart(block.uri).replace(/\.html?$/i, "").replace(/[-_]+/g, " ").replace(/^./, (c) => c.toUpperCase());
    case "structured":
      return "Data";
    case "text":
      return "Text";
  }
}

const lastPart = (uri: string) => {
  const part = uri.split(/[?#]/)[0]!.replace(/\/+$/, "").split("/").pop() || uri;
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
};
