import { type IdentityIssuer, MEH_IDENTITY } from "./identity_issuer.ts";
import { ReportableError } from "./log.ts";

export interface DatabaseSettings {
  url: string;
  directUrl: string;
  encryptionSecret: string;
}

export interface Config {
  publicUrl: string;
  allowedGitHubIds: ReadonlySet<number> | "everyone";
  identity: IdentityIssuer;
  adminSecret: string;
  maxBodyBytes: number;
  cronSecret?: string;
  database?: DatabaseSettings;
}

const SHORTEST_SECRET = 32;
const EVERYONE = "*";
const POOLER_HOST = /^[^.]*-pooler(?:\.|$)/i;
export const DEFAULT_MAX_BODY_BYTES = 1024 * 1024;
const LARGEST_MAX_BODY_BYTES = 4 * 1024 * 1024;

export function configFromEnv(env: NodeJS.ProcessEnv): Config {
  const read = (name: string): string => {
    const value = env[name]?.trim();
    if (!value) throw new ReportableError(`Set ${name}`);
    return value;
  };
  const secret = (name: string): string => {
    const value = read(name);
    if (value.length < SHORTEST_SECRET) throw new ReportableError(`${name} needs at least ${SHORTEST_SECRET} characters`);
    return value;
  };
  const publicUrl = read("PUBLIC_URL");
  if (!URL.canParse(publicUrl) || new URL(publicUrl).origin !== publicUrl) throw new ReportableError("PUBLIC_URL has to be an origin, such as https://hooks.example.com");
  return {
    publicUrl,
    allowedGitHubIds: parseAllowed(read("ALLOWED_GITHUB_IDS")),
    identity: MEH_IDENTITY,
    adminSecret: secret("ADMIN_SECRET"),
    maxBodyBytes: parseMaxBodyBytes(env.MAX_BODY_BYTES?.trim()),
    ...(env.CRON_SECRET?.trim() ? { cronSecret: secret("CRON_SECRET") } : {}),
    ...(env.DATABASE_URL?.trim() || env.DATABASE_URL_UNPOOLED?.trim() ? { database: { ...parseDatabaseUrls(read("DATABASE_URL"), env.DATABASE_URL_UNPOOLED?.trim()), encryptionSecret: secret("ENCRYPTION_SECRET") } } : {}),
  };
}

function parseDatabaseUrls(url: string, unpooledUrl: string | undefined): Pick<DatabaseSettings, "url" | "directUrl"> {
  const directUrl = unpooledUrl || url;
  for (const [name, value] of [["DATABASE_URL", url], ["DATABASE_URL_UNPOOLED", directUrl]] as const) {
    if (!/^postgres(?:ql)?:$/.test(URL.parse(value)?.protocol ?? "")) throw new ReportableError(`${name} has to start with postgres:// or postgresql://`);
  }
  const { hostname, searchParams } = new URL(directUrl);
  if ([hostname, ...searchParams.getAll("host")].some((host) => POOLER_HOST.test(host))) {
    throw new ReportableError("Set DATABASE_URL_UNPOOLED to an address without -pooler in its host. LISTEN doesn't work through a connection pooler.");
  }
  return { url, directUrl };
}

function parseMaxBodyBytes(text: string | undefined): number {
  if (!text) return DEFAULT_MAX_BODY_BYTES;
  const bytes = Number(text);
  if (!Number.isSafeInteger(bytes) || bytes < 1 || bytes > LARGEST_MAX_BODY_BYTES) {
    throw new ReportableError(`MAX_BODY_BYTES has to be a number from 1 to ${LARGEST_MAX_BODY_BYTES}`);
  }
  return bytes;
}

function parseAllowed(text: string): ReadonlySet<number> | "everyone" {
  if (text === EVERYONE) return "everyone";
  const ids = text.split(",").map((part) => Number(part.trim()));
  if (!ids.every((id) => Number.isSafeInteger(id) && id > 0)) {
    throw new ReportableError("ALLOWED_GITHUB_IDS has to be GitHub account numbers with commas between them, or * for everyone");
  }
  return new Set(ids);
}
