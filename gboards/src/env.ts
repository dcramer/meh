import type { OAuthHelpers } from "@cloudflare/workers-oauth-provider";
import type { Account } from "./account.ts";
import type { Board } from "./board.ts";

export interface Env {
  PUBLIC_URL: string;
  GITHUB_CLIENT_ID: string;
  GITHUB_CLIENT_SECRET: string;
  GITHUB_PRIVATE_KEY: string;
  GITHUB_APP_SLUG: string;
  GITHUB_WEBHOOK_SECRET?: string;
  OAUTH_KV: KVNamespace;
  OAUTH_PROVIDER: OAuthHelpers;
  ACCOUNT: DurableObjectNamespace<Account>;
  BOARD: DurableObjectNamespace<Board>;
  STRANGERS: RateLimit;
  VIEWERS: RateLimit;
  CALLERS: RateLimit;
  REGISTRATIONS: RateLimit;
}

export const credentials = (env: Env) => ({
  clientId: env.GITHUB_CLIENT_ID,
  clientSecret: env.GITHUB_CLIENT_SECRET,
  privateKey: env.GITHUB_PRIVATE_KEY,
});

export interface Person {
  id: number;
  generation: number;
}

export const accountOf = (env: Env, person: number) => env.ACCOUNT.getByName(String(person));
export const boardOf = (env: Env, repository: number) => env.BOARD.getByName(String(repository));
export const installUrl = (env: Env) => `https://github.com/apps/${env.GITHUB_APP_SLUG}/installations/new`;
