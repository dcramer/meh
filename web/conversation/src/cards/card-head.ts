import { type IconName, el, icon } from "../dom.ts";
import { bytes } from "../formatters.ts";
import type { Block } from "../proto.ts";
import { type Kind, endingOf, kindOf } from "./mime.ts";

const KINDS: Record<Kind, readonly [IconName, string]> = {
  picture: ["image", "Picture"],
  model: ["box", "3D model"],
  html: ["image", "Drawing"],
  app: ["puzzle", "App"],
  sound: ["audio", "Audio"],
  video: ["play", "Video"],
  prose: ["file-text", "Document"],
  mermaid: ["diagram", "Diagram"],
  table: ["table", "Table"],
  chart: ["chart-column", "Chart"],
  diff: ["code-xml", "Changes"],
  data: ["code-xml", "Data"],
  code: ["code-xml", "Code"],
  link: ["globe", "Link"],
  file: ["file", "File"],
};
const PLAIN_TEXT = /^(log|txt|out)$/;

export const kindIcon = (block: Block): IconName => KINDS[kindOf(block)][0];

export function kindWords(block: Block): string {
  const kind = kindOf(block);
  const isPlain = kind === "code" && block.type === "resource" && PLAIN_TEXT.test(endingOf(block.uri));
  const size = block.type === "resource" && "blob" in block.data ? bytes(block.data.blob.bytes) : "";
  return [isPlain ? "Text" : KINDS[kind][1], size].filter(Boolean).join(" · ");
}

export const cardMark = (shows: IconName) => el("span", { class: "mark" }, icon(shows));

export interface Opening {
  icon: IconName;
  label: string;
  act(event: MouseEvent): void;
}

export interface Head {
  mark: IconName;
  about: HTMLElement;
  line?: HTMLElement | undefined;
  actions?: (HTMLElement | false | undefined)[];
  opening?: Opening | null;
}

export function cardHead({ mark, about, line, actions = [], opening }: Head): HTMLElement {
  return el(
    "figcaption",
    { class: "card-head" },
    opening && el("button", { class: "card-open", title: opening.label, label: opening.label, onclick: opening.act }),
    cardMark(mark),
    about,
    line,
    el("span", { class: "actions" }, ...actions, opening && icon(opening.icon)),
  );
}
