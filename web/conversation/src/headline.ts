import { type Span, headline, isShort } from "./words.ts";

type Leaf = { node: Text | HTMLBRElement; said: string };

export function standOut(blocks: HTMLElement) {
  const paragraphs = [...blocks.children].filter((block): block is HTMLParagraphElement => block instanceof HTMLParagraphElement);
  for (const paragraph of paragraphs) if (!isShort(paragraph.textContent ?? "")) calm(paragraph);
  for (const paragraph of paragraphs.toReversed()) {
    const leaves = leavesOf(paragraph);
    const asking = headline(leaves.map(({ said }) => said).join(""));
    if (asking) return setApart(paragraph, leaves, asking);
  }
  const first = paragraphs[0];
  if (first && first === blocks.firstElementChild && isShort(first.textContent ?? "")) first.classList.add("lead");
}

function calm(paragraph: HTMLElement) {
  const [only, ...others] = paragraph.childNodes;
  if (only instanceof HTMLElement && only.tagName === "STRONG" && others.length === 0) only.replaceWith(...only.childNodes);
}

function leavesOf(paragraph: HTMLElement): Leaf[] {
  const walker = document.createTreeWalker(paragraph, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  const leaves: Leaf[] = [];
  while (walker.nextNode()) {
    const node = walker.currentNode;
    if (node instanceof HTMLBRElement) leaves.push({ node, said: "\n" });
    else if (node instanceof Text) leaves.push({ node, said: whole(node) });
  }
  return leaves;
}

function whole({ data, parentElement }: Text): string {
  if (parentElement?.closest("code")) return "0".repeat(data.length);
  return parentElement?.closest(".link") ? data.replace(/\s/g, "0") : data;
}

function setApart(paragraph: HTMLElement, leaves: Leaf[], { from, to, next }: Span) {
  const after = cut(paragraph, leaves, next);
  const asking = cut(paragraph, leaves, from, to);
  asking.classList.add("headline");
  paragraph.after(asking, after);
  for (const part of [paragraph, after]) if (!part.textContent?.trim()) part.remove();
}

function cut(paragraph: HTMLElement, leaves: Leaf[], from: number, to?: number): HTMLElement {
  const range = document.createRange();
  range.selectNodeContents(paragraph);
  move(leaves, from, (node, at) => range.setStart(node, at), (node) => range.setStartBefore(node));
  if (to !== undefined) move(leaves, to, (node, at) => range.setEnd(node, at), (node) => range.setEndBefore(node));
  const part = document.createElement("p");
  part.append(range.extractContents());
  return part;
}

function move(leaves: Leaf[], at: number, inside: (node: Text, at: number) => void, before: (node: Node) => void) {
  for (const { node, said } of leaves) {
    if (at <= said.length && node instanceof Text) return inside(node, at);
    if (at === 0) return before(node);
    at -= said.length;
  }
}
