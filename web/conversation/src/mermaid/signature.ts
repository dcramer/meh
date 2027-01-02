import type { Look } from "../proto.ts";

export type MermaidSurface = "ink" | "deep" | "raise_3";

const THEME_KEYS = [
  "ink",
  "deep",
  "panel",
  "raise",
  "raise_2",
  "raise_3",
  "line",
  "branch",
  "text",
  "quiet",
  "faint",
  "news",
  "merged",
  "open",
  "needs_you",
  "failed",
] as const;

export function themeSignatureOf(look: Look, surface: MermaidSurface = "ink"): string {
  return `${look.isDark ? "d" : "l"}:${surface}:${THEME_KEYS.map((key) => look.colours[key] ?? "").join(",")}`;
}
