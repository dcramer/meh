import { type IdentityIssuer, MEH_IDENTITY } from "./identity_issuer.ts";
import { parseDsn, type SentryDsn } from "./sentry_feedback.ts";
import { ReportableError } from "./telemetry.ts";

export interface Config {
  publicUrl: string;
  allowedGitHubIds: ReadonlySet<number> | "everyone";
  identity: IdentityIssuer;
  adminSecret: string;
  cronSecret: string;
  legacySecrets: readonly string[];
  isClosed: boolean;
  reportsTo?: SentryDsn;
}

const SHORTEST_SECRET = 32;
const EVERYONE = "*";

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
  const dsn = env.SENTRY_DSN?.trim();
  if (new URL(publicUrl).origin !== publicUrl) throw new ReportableError("PUBLIC_URL has to be an origin, such as https://artifacts.example.com");
  return {
    publicUrl,
    allowedGitHubIds: parseAllowed(read("ALLOWED_GITHUB_IDS")),
    identity: MEH_IDENTITY,
    adminSecret: secret("ADMIN_SECRET"),
    cronSecret: secret("CRON_SECRET"),
    legacySecrets: [env.SERVER_SECRET, env.SERVER_SECRET_PREV].flatMap((its) => its?.trim() || []),
    isClosed: env.CLOSED === "1" || env.CLOSED === "true",
    ...(dsn ? { reportsTo: parseDsn(dsn) } : {}),
  };
}

function parseAllowed(text: string): ReadonlySet<number> | "everyone" {
  if (text === EVERYONE) return "everyone";
  const ids = text.split(",").map((part) => Number(part.trim()));
  if (!ids.every((id) => Number.isSafeInteger(id) && id > 0)) {
    throw new ReportableError("ALLOWED_GITHUB_IDS has to be GitHub account numbers with commas between them, or * for everyone");
  }
  return new Set(ids);
}
