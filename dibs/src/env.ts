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
  BLOCKED_ACCOUNTS?: string;
  BLOCKED_REPOSITORIES?: string;
  CLOSED?: string;
  CONTACT_URL?: string;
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

const numbers = (list = "") => list.split(",").map((one) => Number(one.trim())).filter((id) => Number.isSafeInteger(id) && id > 0);
export const blockedAccounts = (env: Settings) => numbers(env.BLOCKED_ACCOUNTS);
export const isBlockedAccount = (env: Settings, id: number) => blockedAccounts(env).includes(id);
export const isBlockedRepository = (env: Settings, id: number) => numbers(env.BLOCKED_REPOSITORIES).includes(id);

export interface Person {
  id: number;
  generation: number;
}

export const installUrl = (env: Settings) => `https://github.com/apps/${env.GITHUB_APP_SLUG}/installations/new`;
