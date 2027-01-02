export type BlockKind = "message" | "answer" | "results" | "request" | "detail";

export interface Block {
  el: HTMLElement;
  kind: BlockKind;
}

export function startsGroup(kind: BlockKind, above: BlockKind | null): boolean {
  if (above === "message") return true;
  return kind === "request" ? above !== "request" : kind !== "detail";
}

export function spaceBlocks(blocks: Iterable<Block>, above: BlockKind | null = null): BlockKind | null {
  for (const { el, kind } of blocks) {
    el.classList.toggle("starts-group", startsGroup(kind, above));
    above = kind;
  }
  return above;
}
