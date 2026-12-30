const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff\u115f\u1160\u2800\u3164\uffa0\ufff9-\ufffb\ufe00-\ufe0d\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]|(?<=[\ufe0e\ufe0f])[\ufe0e\ufe0f]/gu;
const KEYS = [
  /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}/,
  /\bgithub_pat_[A-Za-z0-9_]{20,}/,
  /\bglpat-[A-Za-z0-9_-]{16,}/,
  /\bsk-[A-Za-z0-9_-]{20,}/,
  /\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/,
  /\bAIza[A-Za-z0-9_-]{30,}/,
  /\bxox[abeoprs]-[A-Za-z0-9-]{10,}/,
  /\b[rs]k_live_[A-Za-z0-9]{16,}/,
  /\bnpm_[A-Za-z0-9]{30,}/,
  /\bhooks\.slack\.com\/services\/T/,
  /\b[a-z][a-z0-9+.-]*:\/\/[^\s:/@]*:(?![$<{*[]|pass(?:word)?@)[^\s/@]{3,}@(?!localhost\b|127\.|\[::1\])/i,
  /\bBearer (?=\S*\d)[A-Za-z0-9._~+/-]{20,}/i,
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

export const LONGEST_BRANCH = 60;

export function shortBranch(branch: string): string {
  const last = branch.split("/").at(-1) ?? branch;
  return /^([0-9a-f]{7,40})(?:-|$)/.exec(last)?.[1] ?? branch.slice(0, LONGEST_BRANCH);
}

export function networkOf(address: string): string {
  const [, mapped] = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/i.exec(address) ?? [];
  if (mapped || !address.includes(":")) return mapped ?? address;
  const [before = "", after] = address.split("%")[0]!.toLowerCase().split("::").map((half) => half.split(":").filter(Boolean)) as unknown as [string[], string[]?];
  const groups = after ? [...before, ...Array(Math.max(0, 8 - before.length - after.length)).fill("0"), ...after] : [...before];
  return `${groups.slice(0, 4).map((group) => group.replace(/^0+(?=.)/, "")).join(":")}::/64`;
}

export async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export function repositoryName(text: string): string | undefined {
  const name = text.trim().replace(/^(?:https?:\/\/|ssh:\/\/)?(?:[^@\s/]+@)?github\.com[/:]/i, "").replace(/\/$/, "").replace(/\.git$/i, "");
  return /^[A-Za-z0-9][A-Za-z0-9_-]{0,99}\/(?!\.{1,2}$)[A-Za-z0-9._-]{1,100}$/.test(name) ? name : undefined;
}
