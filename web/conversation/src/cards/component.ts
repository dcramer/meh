import type { Folds, Send } from "../markdown-view.ts";
import type { MermaidContext } from "../mermaid/view.ts";
import type { BesideBlock, Block, BlockRef } from "../proto.ts";
import type { Frames } from "./iframe-registry.ts";

export type Most = { lines: number; rows: number };
export const IN_THREAD: Most = { lines: 200, rows: 50 };
export const WHOLE: Most = { lines: 50_000, rows: 5_000 };

export type Files = Extract<Block, { type: "resource" }>;

export interface Its {
  ref: BlockRef;
  name: string;
  path?: string;
  beside?: readonly BesideBlock[];
  isWhole: boolean;
  most: Most;
  send: Send;
  frames: Frames;
  folds?: Folds;
  mermaid?: MermaidContext;
  line?: HTMLElement;
  more?: HTMLButtonElement;
  cleared(): void;
}

export interface Component<B extends Block = Block> {
  has?(block: B): "line" | "more" | undefined;
  draws(block: B, its: Its): Node | null;
  whole?(block: B, its: Its): HTMLElement;
}
