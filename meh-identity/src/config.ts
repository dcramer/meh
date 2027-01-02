import { ReportableError } from "./telemetry.ts";

export interface Config {
  publicUrl: string;
  serverSecret: string;
  signingKey: string;
  githubClientId: string;
  githubClientSecret: string;
  adminSecret: string;
  cronSecret: string;
}

const SHORTEST_SECRET = 32;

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
  if (new URL(publicUrl).origin !== publicUrl) throw new ReportableError("PUBLIC_URL has to be an origin, such as https://id.meh.tools");
  return {
    publicUrl,
    serverSecret: secret("SERVER_SECRET"),
    signingKey: read("SIGNING_KEY"),
    githubClientId: read("GITHUB_CLIENT_ID"),
    githubClientSecret: read("GITHUB_CLIENT_SECRET"),
    adminSecret: secret("ADMIN_SECRET"),
    cronSecret: secret("CRON_SECRET"),
  };
}
