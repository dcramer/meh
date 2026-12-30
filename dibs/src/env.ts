import type { OAuthHelpers } from "@cloudflare/workers-oauth-provider";
import type { Account } from "./account.ts";
import type { Board } from "./board.ts";
import type { Limit, Remote } from "./host.ts";

export interface Settings {
  PUBLIC_URL: string;
  GITHUB_CLIENT_ID: string;
  GITHUB_CLIENT_SECRET: string;
  GITHUB_PRIVATE_KEY: string;
  GITHUB_APP_SLUG: string;
  GITHUB_WEBHOOK_SECRET?: string;
}

export interface Env extends Settings {
  OAUTH_KV: KVNamespace;
  OAUTH_PROVIDER: OAuthHelpers;
  accountOf(person: number): Remote<Account>;
  boardOf(repository: number): Remote<Board>;
  isWithinLimit(limit: Limit, caller: string): Promise<boolean>;
}

export const credentials = (env: Settings) => ({
  clientId: env.GITHUB_CLIENT_ID,
  clientSecret: env.GITHUB_CLIENT_SECRET,
  privateKey: env.GITHUB_PRIVATE_KEY,
});

export interface Person {
  id: number;
  generation: number;
}

export const installUrl = (env: Settings) => `https://github.com/apps/${env.GITHUB_APP_SLUG}/installations/new`;
