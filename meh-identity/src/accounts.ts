import { randomUUID } from "node:crypto";
import { randomSecret, sha256 } from "./crypto.ts";
import { type Database, migrate, type Query } from "./database.ts";
import type { GitHubUser } from "./github.ts";

export const MIGRATIONS = [
  `
CREATE TABLE IF NOT EXISTS accounts (
  id text PRIMARY KEY,
  github_id bigint NOT NULL UNIQUE,
  login text NOT NULL,
  created_at timestamptz NOT NULL,
  last_used_at timestamptz NOT NULL,
  blocked_at timestamptz,
  block_reason text
);
CREATE TABLE IF NOT EXISTS grants (
  id text PRIMARY KEY,
  account text NOT NULL REFERENCES accounts ON DELETE CASCADE,
  resource text NOT NULL,
  secret bytea NOT NULL,
  previous_secret bytea,
  created_at timestamptz NOT NULL,
  expires_at timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS grants_of_account ON grants (account);
CREATE TABLE IF NOT EXISTS codes (
  hash bytea PRIMARY KEY,
  account text NOT NULL REFERENCES accounts ON DELETE CASCADE,
  redirect_uri text NOT NULL,
  resource text NOT NULL,
  code_challenge text NOT NULL,
  expires_at timestamptz NOT NULL,
  grant_id text
);
CREATE INDEX IF NOT EXISTS codes_of_account ON codes (account);
`,
  `
ALTER TABLE grants ADD COLUMN previous_expires_at timestamptz;
UPDATE grants SET previous_expires_at = now() + interval '1 day' WHERE previous_secret IS NOT NULL;
UPDATE grants SET expires_at = expires_at - interval '60 days';
`,
];
const SCHEMA_LOCK = 4_061_101;

export const CODE_MS = 60_000;
export const USED_CODE_KEPT_MS = 60 * 60_000;
export const GRANT_MS = 30 * 24 * 60 * 60_000;
export const PREVIOUS_SECRET_MS = 24 * 60 * 60_000;
export const UNUSED_ACCOUNT_MS = 180 * 24 * 60 * 60_000;

export interface Account {
  id: string;
  githubId: number;
  login: string;
  isBlocked: boolean;
}

export interface CodeRequest {
  redirectUri: string;
  resource: string;
  codeChallenge: string;
}

export interface Granted {
  account: Account;
  resource: string;
  refreshToken: string;
}

interface AccountRow {
  id: string;
  github_id: string | number;
  login: string;
  blocked_at: Date | null;
}

const ACCOUNT_COLUMNS = "id, github_id, login, blocked_at";

const read = (row: AccountRow): Account => ({
  id: row.id,
  githubId: Number(row.github_id),
  login: row.login,
  isBlocked: row.blocked_at !== null,
});

async function lockAccount(query: Query, where: string, value: unknown): Promise<Account | undefined> {
  const [row] = await query<AccountRow>(`SELECT ${ACCOUNT_COLUMNS} FROM accounts WHERE ${where} FOR UPDATE`, [value]);
  return row && read(row);
}

export const createSchema = (database: Database): Promise<void> => migrate(database, SCHEMA_LOCK, "identity_schema_version", MIGRATIONS);

export class Accounts {
  readonly #database: Database;
  readonly #now: () => number;

  constructor(database: Database, now: () => number) {
    this.#database = database;
    this.#now = now;
  }

  async issueCode(user: GitHubUser, request: CodeRequest): Promise<{ code: string } | "blocked"> {
    const now = this.#now();
    const code = randomSecret();
    return this.#database.transaction(async (query) => {
      const [row] = await query<AccountRow>(
        `INSERT INTO accounts (id, github_id, login, created_at, last_used_at) VALUES ($1, $2, $3, $4, $4)
         ON CONFLICT (github_id) DO UPDATE SET login = EXCLUDED.login, last_used_at = EXCLUDED.last_used_at
         RETURNING ${ACCOUNT_COLUMNS}`,
        [randomUUID(), user.id, user.login, new Date(now)],
      );
      const account = read(row!);
      if (account.isBlocked) return "blocked";
      await query("INSERT INTO codes (hash, account, redirect_uri, resource, code_challenge, expires_at) VALUES ($1, $2, $3, $4, $5, $6)", [
        sha256(code),
        account.id,
        request.redirectUri,
        request.resource,
        request.codeChallenge,
        new Date(now + CODE_MS),
      ]);
      return { code };
    });
  }

  async useCode(code: string, request: CodeRequest): Promise<Granted | undefined> {
    const now = this.#now();
    const hash = sha256(code);
    return this.#database.transaction(async (query) => {
      const account = await lockAccount(query, "id = (SELECT account FROM codes WHERE hash = $1)", hash);
      const [found] = await query<{ redirect_uri: string; resource: string; code_challenge: string; expires_at: Date; grant_id: string | null }>(
        "SELECT redirect_uri, resource, code_challenge, expires_at, grant_id FROM codes WHERE hash = $1",
        [hash],
      );
      if (!account || !found) return undefined;
      if (found.grant_id !== null) {
        await query("DELETE FROM grants WHERE id = $1", [found.grant_id]);
        return undefined;
      }
      const isMeant =
        found.redirect_uri === request.redirectUri && found.resource === request.resource && found.code_challenge === request.codeChallenge;
      if (!isMeant || found.expires_at.getTime() <= now || account.isBlocked) return undefined;
      const id = randomUUID();
      const secret = randomSecret();
      await query("INSERT INTO grants (id, account, resource, secret, created_at, expires_at) VALUES ($1, $2, $3, $4, $5, $6)", [
        id,
        account.id,
        found.resource,
        sha256(secret),
        new Date(now),
        new Date(now + GRANT_MS),
      ]);
      await query("UPDATE codes SET grant_id = $2 WHERE hash = $1", [hash, id]);
      return { account, resource: found.resource, refreshToken: `${id}.${secret}` };
    });
  }

  async renew(refreshToken: string, resource: string | undefined): Promise<Granted | undefined> {
    const now = this.#now();
    const { id, hash } = parseRefreshToken(refreshToken);
    return this.#database.transaction(async (query) => {
      const account = await lockAccount(query, "id = (SELECT account FROM grants WHERE id = $1)", id);
      const [found] = await query<{ resource: string; secret: Uint8Array; previous_secret: Uint8Array | null; previous_expires_at: Date | null; expires_at: Date }>(
        "SELECT resource, secret, previous_secret, previous_expires_at, expires_at FROM grants WHERE id = $1",
        [id],
      );
      if (!account || !found) return undefined;
      const isCurrent = hash.equals(found.secret);
      const previousExpiresAt = (isCurrent ? null : found.previous_expires_at) ?? new Date(now + PREVIOUS_SECRET_MS);
      const isPrevious = found.previous_secret !== null && hash.equals(found.previous_secret) && previousExpiresAt.getTime() > now;
      if (!(isCurrent || isPrevious) || found.expires_at.getTime() <= now || account.isBlocked) {
        await query("DELETE FROM grants WHERE id = $1", [id]);
        return undefined;
      }
      if (resource !== undefined && resource !== found.resource) return undefined;
      const secret = randomSecret();
      await query("UPDATE grants SET secret = $2, previous_secret = $3, previous_expires_at = $4, expires_at = $5 WHERE id = $1", [
        id,
        sha256(secret),
        hash,
        previousExpiresAt,
        new Date(now + GRANT_MS),
      ]);
      await query("UPDATE accounts SET last_used_at = $2 WHERE id = $1", [account.id, new Date(now)]);
      return { account, resource: found.resource, refreshToken: `${id}.${secret}` };
    });
  }

  async revoke(refreshToken: string): Promise<void> {
    const { id, hash } = parseRefreshToken(refreshToken);
    await this.#database.query("DELETE FROM grants WHERE id = $1 AND (secret = $2 OR previous_secret = $2)", [id, hash]);
  }

  async setBlocked(id: string, reason: string | undefined): Promise<Account | undefined> {
    return this.#database.transaction(async (query) => {
      const account = await lockAccount(query, "id = $1", id);
      if (!account) return undefined;
      const isBlocked = reason !== undefined;
      await query("UPDATE accounts SET blocked_at = $2, block_reason = $3 WHERE id = $1", [id, isBlocked ? new Date(this.#now()) : null, reason ?? null]);
      if (isBlocked) {
        await query("DELETE FROM codes WHERE account = $1", [id]);
        await query("DELETE FROM grants WHERE account = $1", [id]);
      }
      return { ...account, isBlocked };
    });
  }

  async cleanUp(): Promise<void> {
    const now = this.#now();
    await this.#database.query("DELETE FROM codes WHERE expires_at < $1", [new Date(now - USED_CODE_KEPT_MS)]);
    await this.#database.query("DELETE FROM grants WHERE expires_at < $1", [new Date(now)]);
    await this.#database.query(
      `DELETE FROM accounts WHERE blocked_at IS NULL AND last_used_at < $1
       AND NOT EXISTS (SELECT 1 FROM grants WHERE grants.account = accounts.id)`,
      [new Date(now - UNUSED_ACCOUNT_MS)],
    );
  }
}

function parseRefreshToken(token: string): { id: string; hash: Buffer } {
  const [id = "", secret = ""] = token.split(".");
  return { id, hash: sha256(secret) };
}
