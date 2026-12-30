const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff\u{e0000}-\u{e007f}]/gu;
const KEYS = [
  /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}/,
  /\bgithub_pat_[A-Za-z0-9_]{20,}/,
  /\bglpat-[A-Za-z0-9_-]{16,}/,
  /\bsk-[A-Za-z0-9_-]{20,}/,
  /\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/,
  /\bAIza[A-Za-z0-9_-]{30,}/,
  /\bxox[abeoprs]-[A-Za-z0-9-]{10,}/,
  /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/,
];

export const clean = (text: string) => text.replace(/\r\n?/g, "\n").replace(HIDDEN, "").trim();
export const oneLine = (text: string, longest = 200) => shorten(clean(text).replace(/\s+/g, " "), longest);
export const inline = (text: string, longest = 200) => `"${oneLine(text, longest).replace(/["“”]/g, "'")}"`;
export const quote = (text: string) => clean(text).split("\n").map((line) => `  | ${line}`).join("\n");
export const hasKey = (text: string) => KEYS.some((key) => key.test(text));

export function shorten(text: string, longest: number): string {
  const letters = [...text];
  return letters.length > longest ? `${letters.slice(0, longest - 1).join("")}…` : text;
}

export function ago(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `${hours} h ago`;
  return `${Math.floor(hours / 24)} days ago`;
}

export function shortBranch(branch: string): string {
  const last = branch.split("/").at(-1) ?? branch;
  return /^([0-9a-f]{7,40})(?:-|$)/.exec(last)?.[1] ?? branch;
}

export async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export function repositoryName(text: string): string | undefined {
  const name = text.trim().replace(/^(?:https?:\/\/|ssh:\/\/)?(?:[^@\s/]+@)?github\.com[/:]/i, "").replace(/\/$/, "").replace(/\.git$/i, "");
  return /^[A-Za-z0-9][A-Za-z0-9_-]{0,99}\/(?!\.{1,2}$)[A-Za-z0-9._-]{1,100}$/.test(name) ? name : undefined;
}
