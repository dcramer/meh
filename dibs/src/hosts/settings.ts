import type { Settings } from "../env.ts";

const REQUIRED = ["PUBLIC_URL", "GITHUB_CLIENT_ID", "GITHUB_CLIENT_SECRET", "GITHUB_PRIVATE_KEY", "GITHUB_APP_SLUG"] as const;

const OPTIONAL = ["GITHUB_WEBHOOK_SECRET", "BLOCKED_ACCOUNTS", "BLOCKED_REPOSITORIES", "CLOSED", "CONTACT_URL"] as const;

export interface NodeSettings extends Settings {
  dataFolder: string;
  address: string;
  port: number;
  isBehindProxy: boolean;
}

export function readSettings(given: Record<string, string | undefined>): NodeSettings {
  const from = Object.fromEntries(Object.entries(given).map(([name, value]) => [name, value?.replace(/^"(.*)"$/s, "$1")]));
  const missing = REQUIRED.filter((name) => !from[name]);
  if (missing.length) throw new Error(`Set ${missing.join(", ")}. README.md says how.`);
  const [PUBLIC_URL, GITHUB_CLIENT_ID, GITHUB_CLIENT_SECRET, GITHUB_PRIVATE_KEY, GITHUB_APP_SLUG] = REQUIRED.map((name) => from[name]!) as [string, string, string, string, string];
  const { protocol, hostname } = new URL(PUBLIC_URL);
  if (protocol !== "https:" && !(protocol === "http:" && ["localhost", "127.0.0.1"].includes(hostname))) throw new Error("PUBLIC_URL has to start with https://, unless it's localhost.");
  const port = Number(from.PORT || 8787);
  if (!Number.isInteger(port) || port < 0 || port > 65_535) throw new Error("PORT has to be a port number.");
  return {
    PUBLIC_URL,
    GITHUB_CLIENT_ID,
    GITHUB_CLIENT_SECRET,
    GITHUB_PRIVATE_KEY,
    GITHUB_APP_SLUG,
    ...Object.fromEntries(OPTIONAL.flatMap((name) => (from[name] ? [[name, from[name]]] : []))),
    dataFolder: from.DATA_FOLDER ?? "data",
    address: from.ADDRESS ?? "127.0.0.1",
    port,
    isBehindProxy: from.BEHIND_PROXY === "1",
  };
}
