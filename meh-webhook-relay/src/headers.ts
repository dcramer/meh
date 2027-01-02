export type HeaderList = [name: string, value: string][];

export const LARGEST_HEADERS = 16 * 1024;

const NOT_THE_SENDERS = new Set([
  "cf-connecting-ip",
  "cf-connecting-ipv6",
  "cf-ew-via",
  "cf-ipcountry",
  "cf-ray",
  "cf-visitor",
  "cf-worker",
  "connection",
  "content-length",
  "cookie",
  "expect",
  "forwarded",
  "host",
  "keep-alive",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
  "via",
  "x-real-ip",
]);
const NOT_THE_SENDERS_PREFIXES = ["proxy-", "x-forwarded-", "x-middleware-", "x-vercel-"];
const SENDERS = new Set(["x-vercel-signature"]);

const isTheSenders = (name: string): boolean => SENDERS.has(name) || !(NOT_THE_SENDERS.has(name) || NOT_THE_SENDERS_PREFIXES.some((prefix) => name.startsWith(prefix)));

export function senderHeaders(headers: Headers): HeaderList {
  const hopByHop = new Set((headers.get("Connection") ?? "").split(",").map((name) => name.trim().toLowerCase()));
  return [...headers].filter(([name]) => isTheSenders(name) && !hopByHop.has(name));
}

export const sizeOf = (headers: HeaderList): number => headers.reduce((size, [name, value]) => size + name.length + value.length, 0);
