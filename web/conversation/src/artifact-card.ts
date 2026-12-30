import type { Block } from "./proto.ts";

export const ARTIFACT_URI_PREFIX = "meh://artifact/";

export type ArtifactLinkBlock = Extract<Block, { type: "resource_link" }>;

const VERSION = /^v\d+$/;

interface ParsedDetail {
  action: "created" | "updated" | "opened" | "other";
  scope?: string;
  version?: string;
  note?: string;
  raw: string;
}

export function isArtifactCardBlock(block: Block, by: unknown): block is ArtifactLinkBlock {
  return by === "artifact" && block.type === "resource_link" && block.uri.startsWith(ARTIFACT_URI_PREFIX);
}

export function artifactIdOf(block: ArtifactLinkBlock): string {
  return block.uri.slice(ARTIFACT_URI_PREFIX.length);
}

export function isArtifactOpenBlock(block: Block, by: unknown): boolean {
  return isArtifactCardBlock(block, by) && parseArtifactDetail(block.mime).action === "opened";
}

export function parseArtifactDetail(mime: string | null | undefined): ParsedDetail {
  const raw = (mime ?? "").trim();
  if (!raw) return { action: "other", raw };
  if (raw === "Opened" || raw.startsWith("Opened · ")) return { action: "opened", raw };
  if (raw === "Created") return { action: "created", raw };
  if (raw.startsWith("Created · ")) {
    const parts = raw.slice("Created · ".length).split(" · ");
    const vIdx = parts.findIndex((part) => VERSION.test(part));
    if (vIdx < 0) return { action: "created", raw };
    const scope = parts.slice(0, vIdx).join(" · ") || undefined;
    const version = parts[vIdx];
    const note = parts.slice(vIdx + 1).join(" · ") || undefined;
    return { action: "created", ...(scope && { scope }), ...(version && { version }), ...(note && { note }), raw };
  }
  if (raw === "Updated") return { action: "updated", raw };
  if (raw.startsWith("Updated · ")) {
    const parts = raw.slice("Updated · ".length).split(" · ");
    if (parts[0] && VERSION.test(parts[0])) {
      const note = parts.slice(1).join(" · ") || undefined;
      return { action: "updated", version: parts[0], ...(note && { note }), raw };
    }
    if (parts[1] && VERSION.test(parts[1])) {
      const note = parts.slice(2).join(" · ") || undefined;
      return { action: "updated", scope: parts[0], version: parts[1], ...(note && { note }), raw };
    }
    return { action: "updated", raw };
  }
  return { action: "other", raw };
}

export function mergeArtifactBlock(previous: ArtifactLinkBlock, next: ArtifactLinkBlock): ArtifactLinkBlock {
  const prev = parseArtifactDetail(previous.mime);
  const curr = parseArtifactDetail(next.mime);
  const name = next.name || previous.name;
  let mime: string | null | undefined;
  if (prev.action === "created" && curr.action === "updated") {
    const scope = prev.scope ?? curr.scope;
    const version = curr.version ?? prev.version;
    mime = ["Created", scope, version].filter(Boolean).join(" · ");
  } else {
    mime = curr.raw || previous.mime;
  }
  return { ...next, name, ...(mime !== undefined && { mime }) };
}
