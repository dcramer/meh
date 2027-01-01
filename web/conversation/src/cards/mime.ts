import list from "../../../../crates/meh-proto/src/cards.json" with { type: "json" };
import type { Block, Data } from "../proto.ts";

export type Kind = "picture" | "model" | "html" | "app" | "sound" | "video" | "prose" | "mermaid" | "table" | "chart" | "diff" | "data" | "code" | "link" | "file";

const OF_A_BLOCK: Record<Exclude<Block["type"], "resource">, Kind> = {
  image: "picture",
  audio: "sound",
  resource_link: "link",
  app: "app",
  structured: "data",
  text: "prose",
};

const fits = (type: string, its: string) => (its.endsWith("/") ? type.startsWith(its) : its.startsWith("+") ? type.endsWith(its) : type === its);
const kindBy = (is: (its: (typeof list)[number]) => boolean) => list.find(is)?.kind as Kind | undefined;

export function endingOf(uri: string): string {
  const path = uri.split(/[?#]/)[0]!;
  const last = path.split(/[/\\]/).pop() ?? "";
  return /\.([^.]*)$/.exec(last)?.[1]!.toLowerCase() ?? "";
}

export function mimeOf(uri: string): string | null {
  const ending = endingOf(uri);
  if (!ending) return null;
  for (const its of list) {
    const mime = (its.files as Record<string, string>)[ending];
    if (mime) return mime;
  }
  return null;
}

export function kindOfFile(mime: string, uri: string, isWords: boolean): Kind {
  const type = mime.split(";")[0]!.trim().toLowerCase();
  const kind = kindBy(({ types }) => types.some((its) => fits(type, its)));
  if (kind && kind !== "code") return kind;
  if (!kind && !isWords) return "file";
  const ending = endingOf(uri);
  return kindBy(({ endings }) => (endings as string[]).includes(ending)) ?? "code";
}

export const isWords = (data: Data) => "text" in data || ("blob" in data && !!data.blob.text);

export const kindOf = (block: Block): Kind => (block.type === "resource" ? kindOfFile(block.mime, block.uri, isWords(block.data)) : OF_A_BLOCK[block.type]);

export const isCopied = (block: Block): boolean => !!list.find(({ kind }) => kind === kindOf(block))?.is_copied;
