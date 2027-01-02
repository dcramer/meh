import { type HeaderList, sizeOf } from "./headers.ts";

export const MOST_ADDRESSES = 200;
export const LARGEST_CONNECT_BODY = 16 * 1024;
export const LARGEST_ANSWER_BODY = 64 * 1024;
export const LARGEST_ANSWER_REQUEST = 128 * 1024;

const TOKEN = /^[A-Za-z0-9_-]{43}$/;
const KEY_BYTES = 32;
const LARGEST_ANSWER_HEADERS = 8 * 1024;
const HANDSHAKE_HEADER = /^(x-)?(web)?hook-[a-z0-9-]+$/i;
const HANDSHAKE_VALUE = /^[\x20-\x7e]*$/;
const ANSWER_CONTENT_TYPE = /^(application\/json|text\/plain)(\s*;\s*charset=[\w-]+)?$/i;
const RETRY_AFTER = /^\d{1,6}$/;

export interface Delivery {
  id: string;
  address: string;
  method: string;
  query: string;
  headers: HeaderList;
  body: string;
}

export type StreamEvent =
  | { type: "ready"; urls: string[]; answer_within_ms: number }
  | ({ type: "delivery" } & Delivery)
  | { type: "ping" }
  | { type: "reconnect" }
  | { type: "replaced" };

export interface Answer {
  status: number;
  headers: HeaderList;
  body: string;
}

export const lineOf = (event: StreamEvent): string => `${JSON.stringify(event)}\n`;

export const isAddress = (text: string): boolean => TOKEN.test(text);
export const isDeliveryId = (text: string): boolean => TOKEN.test(text);

const isKey = (key: unknown): key is string => {
  if (typeof key !== "string" || !TOKEN.test(key)) return false;
  const bytes = Buffer.from(key, "base64url");
  return bytes.length === KEY_BYTES && bytes.toString("base64url") === key;
};

function parseObject(body: Uint8Array): Record<string, unknown> | undefined {
  try {
    const all: unknown = JSON.parse(Buffer.from(body).toString("utf8"));
    return typeof all === "object" && all !== null ? (all as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
}

export function parseConnect(body: Uint8Array): { keys: string[] } | undefined {
  const keys = parseObject(body)?.keys;
  if (!Array.isArray(keys) || !keys.length || keys.length > MOST_ADDRESSES || !keys.every(isKey)) return undefined;
  return new Set(keys).size === keys.length ? { keys } : undefined;
}

export function parseAnswer(request: Uint8Array): Answer | undefined {
  const { status, headers = [], body = "" } = parseObject(request) ?? {};
  const isFinal = Number.isInteger(status) && (status as number) >= 200 && (status as number) <= 599;
  const isRedirect = isFinal && (status as number) >= 300 && (status as number) < 400;
  if (!isFinal || isRedirect || !Array.isArray(headers) || !headers.every(isAnswerHeader) || sizeOf(headers) > LARGEST_ANSWER_HEADERS || typeof body !== "string") return undefined;
  const bytes = Buffer.from(body, "base64");
  if (bytes.length > LARGEST_ANSWER_BODY || bytes.toString("base64") !== body) return undefined;
  return { status: status as number, headers, body };
}

function isAnswerHeader(header: unknown): header is [string, string] {
  if (!Array.isArray(header) || header.length !== 2) return false;
  const [name, value] = header as unknown[];
  if (typeof name !== "string" || typeof value !== "string") return false;
  switch (name.toLowerCase()) {
    case "content-type":
      return ANSWER_CONTENT_TYPE.test(value);
    case "retry-after":
      return RETRY_AFTER.test(value);
    default:
      return HANDSHAKE_HEADER.test(name) && HANDSHAKE_VALUE.test(value);
  }
}

export interface Moderation {
  account?: string;
  githubId?: number;
}

export function parseModeration(body: Uint8Array): Moderation | undefined {
  const { account, github_id: githubId } = parseObject(body) ?? {};
  const isAccount = typeof account === "string" && account.length > 0;
  const isGitHubId = typeof githubId === "number" && Number.isSafeInteger(githubId) && githubId > 0;
  if ((account !== undefined && !isAccount) || (githubId !== undefined && githubId !== null && !isGitHubId)) return undefined;
  if (!isAccount && !isGitHubId) return undefined;
  return { ...(isAccount ? { account } : {}), ...(isGitHubId ? { githubId } : {}) };
}
