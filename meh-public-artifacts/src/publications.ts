import type { Publisher } from "./access_token.ts";
import { newBlobPath, newLinkToken } from "./crypto.ts";
import { type Database, lockFor, migrate, type Query } from "./database.ts";
import type { BlobStore } from "./store.ts";
import { captureError, ReportableError } from "./telemetry.ts";

export const MIGRATIONS = [
  `
CREATE TABLE IF NOT EXISTS uploads (
  path text PRIMARY KEY,
  account text NOT NULL,
  created_at timestamptz NOT NULL,
  unused_at timestamptz,
  claimed_at timestamptz,
  deleted_at timestamptz
);
CREATE INDEX IF NOT EXISTS uploads_of_account ON uploads (account, created_at);
CREATE INDEX IF NOT EXISTS uploads_unused ON uploads (unused_at) WHERE claimed_at IS NULL;
CREATE INDEX IF NOT EXISTS uploads_to_delete ON uploads (claimed_at) WHERE deleted_at IS NULL;
CREATE TABLE IF NOT EXISTS publications (
  token text PRIMARY KEY,
  account text,
  login text,
  github_id bigint,
  request_key text,
  blob text,
  sha256 bytea,
  created_at timestamptz NOT NULL,
  updated_at timestamptz NOT NULL,
  expires_at timestamptz NOT NULL,
  removed_at timestamptz,
  removed_by text,
  reason text,
  UNIQUE (account, request_key)
);
CREATE INDEX IF NOT EXISTS publications_by_end ON publications (expires_at);
CREATE TABLE IF NOT EXISTS suspended (
  account text PRIMARY KEY,
  login text,
  reason text NOT NULL,
  suspended_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS reports (
  id text PRIMARY KEY,
  token text NOT NULL,
  created_at timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS reports_of_link ON reports (token, created_at);
`,
  `
ALTER TABLE suspended ADD COLUMN github_id bigint;
UPDATE suspended SET github_id = (SELECT max(github_id) FROM publications WHERE publications.account = suspended.account);
CREATE INDEX suspended_by_github_id ON suspended (github_id);
`,
];
const SCHEMA_LOCK = 4_061_102;

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;
export const LINK_MS = 30 * DAY_MS;
export const MOST_LIVE_LINKS = 50;
export const MOST_UPLOADS_AN_HOUR = 30;
export const UNUSED_BLOB_MS = 15 * MINUTE_MS;
const EXPIRED_BLOB_MS = HOUR_MS;
const UPLOAD_KEPT_MS = DAY_MS;
export const ENDED_KEPT_MS = 90 * DAY_MS;
const CLEANUP_BATCH = 200;

export type RefusalCode =
  | "suspended"
  | "other_owner"
  | "not_found"
  | "taken_down"
  | "key_reused"
  | "too_many_links"
  | "too_many_uploads"
  | "try_again";

export class Refusal extends Error {
  readonly code: RefusalCode;

  constructor(code: RefusalCode) {
    super(code);
    this.code = code;
  }
}

export interface Upload {
  body: Uint8Array;
  sha256: Buffer;
}

export interface Published {
  token: string;
  expiresAtMs: number;
  isNew: boolean;
}

export interface PublicationRecord {
  token: string;
  account: string | null;
  login: string | null;
  githubId: number | null;
  createdAt: Date;
  updatedAt: Date;
  expiresAt: Date;
  removedAt: Date | null;
  removedBy: "owner" | "operator" | null;
  reason: string | null;
}

interface Row {
  token: string;
  account: string | null;
  login: string | null;
  github_id: string | number | null;
  blob: string | null;
  sha256: Uint8Array | null;
  created_at: Date;
  updated_at: Date;
  expires_at: Date;
  removed_at: Date | null;
  removed_by: "owner" | "operator" | null;
  reason: string | null;
}

export const createSchema = (database: Database): Promise<void> => migrate(database, SCHEMA_LOCK, "publishing_schema_version", MIGRATIONS);

async function findByToken(query: Query, token: string): Promise<Row | undefined> {
  const [row] = await query<Row>("SELECT * FROM publications WHERE token = $1", [token]);
  return row;
}

async function findByRequest(query: Query, account: string, requestKey: string | undefined): Promise<Row | undefined> {
  if (requestKey === undefined) return undefined;
  const [row] = await query<Row>("SELECT * FROM publications WHERE account = $1 AND request_key = $2", [account, requestKey]);
  return row;
}

const isSame = (row: Row, upload: Upload): boolean => row.sha256 !== null && upload.sha256.equals(row.sha256);

const IS_SAME_PERSON = `(account = $1 OR github_id = $2::bigint OR github_id IN (
  SELECT github_id FROM suspended WHERE account = $1 UNION SELECT github_id FROM publications WHERE account = $1))`;

export class Publications {
  readonly #database: Database;
  readonly #store: BlobStore;
  readonly #now: () => number;

  constructor(database: Database, store: BlobStore, now: () => number) {
    this.#database = database;
    this.#store = store;
    this.#now = now;
  }

  async publish(publisher: Publisher, upload: Upload, requestKey: string | undefined): Promise<Published> {
    const findEarlier = async (query: Query): Promise<Published | undefined> => {
      await this.#refuseSuspended(query, publisher);
      const row = await findByRequest(query, publisher.account, requestKey);
      if (row?.removed_by === "operator") throw new Refusal("taken_down");
      if (row && this.#isLive(row)) {
        if (!isSame(row, upload)) throw new Refusal("key_reused");
        return { token: row.token, expiresAtMs: row.expires_at.getTime(), isNew: false };
      }
      if ((await this.countLive(publisher.account, query)) >= MOST_LIVE_LINKS) throw new Refusal("too_many_links");
      return undefined;
    };
    return this.#write(publisher, upload, findEarlier, async (query, blob) => {
      const now = this.#now();
      const expiresAt = new Date(now + LINK_MS);
      if (requestKey !== undefined) {
        await query("UPDATE publications SET request_key = NULL WHERE account = $1 AND request_key = $2", [publisher.account, requestKey]);
      }
      const token = newLinkToken();
      await query(
        `INSERT INTO publications (token, account, login, github_id, request_key, blob, sha256, created_at, updated_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8, $9)`,
        [token, publisher.account, publisher.login, publisher.githubId, requestKey ?? null, blob, upload.sha256, new Date(now), expiresAt],
      );
      return { token, expiresAtMs: expiresAt.getTime(), isNew: true };
    });
  }

  async update(publisher: Publisher, token: string, upload: Upload): Promise<Published> {
    const extendUnchanged = async (query: Query): Promise<Published | undefined> => {
      await this.#refuseSuspended(query, publisher);
      const row = await this.#owned(query, publisher, token);
      if (!this.#isLive(row)) throw new Refusal("not_found");
      return isSame(row, upload) ? this.#extend(query, publisher, row, row.blob!, upload) : undefined;
    };
    return this.#write(publisher, upload, extendUnchanged, async (query, blob) => {
      const row = await this.#owned(query, publisher, token);
      await query("UPDATE uploads SET unused_at = $2 WHERE path = $1", [row.blob, new Date(this.#now())]);
      return this.#extend(query, publisher, row, blob, upload);
    });
  }

  async unpublish(publisher: Publisher, token: string): Promise<boolean> {
    const wasLive = await this.#locked(publisher.account, async (query) => {
      const row = await this.#owned(query, publisher, token);
      if (row.removed_at) return false;
      await this.#endLinks(query, [token], "owner", null);
      return true;
    });
    await this.#deleteBlobsOfEnded(publisher.account);
    return wasLive;
  }

  async removeByOperator(token: string, reason: string): Promise<PublicationRecord | undefined> {
    const found = await this.find(token);
    if (!found?.account) return undefined;
    await this.#locked(found.account, (query) => this.#endLinks(query, [token], "operator", reason));
    await this.#deleteBlobsOfEnded(found.account);
    return this.find(token);
  }

  async recordLegacyRemoval(token: string, reason: string): Promise<void> {
    const now = new Date(this.#now());
    await this.#database.query(
      `INSERT INTO publications (token, created_at, updated_at, expires_at, removed_at, removed_by, reason)
       VALUES ($1, $2, $2, $2, $2, 'operator', $3) ON CONFLICT (token) DO NOTHING`,
      [token, now, reason],
    );
  }

  async suspend(account: string, reason: string, githubId?: number): Promise<number> {
    const removed = await this.#locked(account, async (query) => {
      await query(
        `INSERT INTO suspended (account, login, github_id, reason, suspended_at)
         SELECT $1::text, max(login), COALESCE($4::bigint, max(github_id)), $2::text, $3::timestamptz FROM (SELECT login, github_id FROM publications WHERE account = $1 ORDER BY updated_at DESC LIMIT 1) latest
         ON CONFLICT (account) DO UPDATE SET github_id = COALESCE(EXCLUDED.github_id, suspended.github_id)`,
        [account, reason, new Date(this.#now()), githubId ?? null],
      );
      const live = await query<{ token: string }>("SELECT token FROM publications WHERE account = $1 AND removed_at IS NULL", [account]);
      await this.#endLinks(
        query,
        live.map((row) => row.token),
        "operator",
        reason,
      );
      return live.length;
    });
    await this.#deleteBlobsOfEnded(account);
    return removed;
  }

  async unsuspend(account: string, githubId?: number): Promise<void> {
    await this.#locked(account, (query) => query(`DELETE FROM suspended WHERE ${IS_SAME_PERSON}`, [account, githubId ?? null]));
  }

  async find(token: string): Promise<PublicationRecord | undefined> {
    const row = await findByToken(this.#database.query, token);
    return (
      row && {
        token: row.token,
        account: row.account,
        login: row.login,
        githubId: row.github_id === null ? null : Number(row.github_id),
        createdAt: row.created_at,
        updatedAt: row.updated_at,
        expiresAt: row.expires_at,
        removedAt: row.removed_at,
        removedBy: row.removed_by,
        reason: row.reason,
      }
    );
  }

  async isSuspended(account: string, githubId?: number): Promise<boolean> {
    return (await this.#database.query(`SELECT 1 FROM suspended WHERE ${IS_SAME_PERSON}`, [account, githubId ?? null])).length > 0;
  }

  async countLive(account: string, query: Query = this.#database.query): Promise<number> {
    const [live] = await query<{ count: string | number }>(
      "SELECT count(*) AS count FROM publications WHERE account = $1 AND removed_at IS NULL AND expires_at > $2",
      [account, new Date(this.#now())],
    );
    return Number(live!.count);
  }

  async countUndeletedBlobs(account: string): Promise<number> {
    const [left] = await this.#database.query<{ count: string | number }>(
      "SELECT count(*) AS count FROM uploads WHERE account = $1 AND claimed_at IS NOT NULL AND deleted_at IS NULL",
      [account],
    );
    return Number(left!.count);
  }

  async read(token: string): Promise<{ isKnown: boolean; body?: Uint8Array }> {
    const row = await findByToken(this.#database.query, token);
    if (!row) return { isKnown: false };
    if (!this.#isLive(row)) return { isKnown: true };
    const body = await this.#store.get(row.blob!);
    if (body) return { isKnown: true, body };
    const latest = await findByToken(this.#database.query, token);
    if (!latest || !this.#isLive(latest)) return { isKnown: true };
    const latestBody = latest.blob === row.blob ? undefined : await this.#store.get(latest.blob!);
    if (!latestBody) throw new ReportableError("The blob of a live link is missing");
    return { isKnown: true, body: latestBody };
  }

  async cleanUp(): Promise<number> {
    const now = this.#now();
    await this.#database.query(
      `UPDATE uploads SET unused_at = $2 FROM publications
       WHERE publications.blob = uploads.path AND publications.expires_at < $1 AND uploads.unused_at IS NULL`,
      [new Date(now - EXPIRED_BLOB_MS), new Date(now - UNUSED_BLOB_MS)],
    );
    const deleted = await this.#deleteBlobs("unused_at <= $2", new Date(now - UNUSED_BLOB_MS));
    await this.#database.query("DELETE FROM uploads WHERE deleted_at < $1 AND created_at < $1", [new Date(now - UPLOAD_KEPT_MS)]);
    await this.#database.query("DELETE FROM publications WHERE LEAST(expires_at, removed_at) < $1", [new Date(now - ENDED_KEPT_MS)]);
    return deleted;
  }

  #isLive(row: Row): boolean {
    return row.removed_at === null && row.expires_at.getTime() > this.#now();
  }

  #locked<T>(account: string, run: (query: Query) => Promise<T>): Promise<T> {
    return this.#database.transaction(async (query) => {
      await lockFor(query, account);
      return run(query);
    });
  }

  async #write(
    publisher: Publisher,
    upload: Upload,
    findDone: (query: Query) => Promise<Published | undefined>,
    finish: (query: Query, blob: string) => Promise<Published>,
  ): Promise<Published> {
    const path = newBlobPath();
    const done = await this.#locked(publisher.account, async (query) => {
      const found = await findDone(query);
      if (found) return found;
      const now = this.#now();
      const [recent] = await query<{ count: string | number }>("SELECT count(*) AS count FROM uploads WHERE account = $1 AND created_at > $2", [
        publisher.account,
        new Date(now - HOUR_MS),
      ]);
      if (Number(recent!.count) >= MOST_UPLOADS_AN_HOUR) throw new Refusal("too_many_uploads");
      await query("INSERT INTO uploads (path, account, created_at, unused_at) VALUES ($1, $2, $3, $3)", [path, publisher.account, new Date(now)]);
      return undefined;
    });
    if (done) return done;
    await this.#store.put(path, upload.body);
    const published = await this.#locked(publisher.account, async (query) => {
      const reserved = await query("SELECT path FROM uploads WHERE path = $1 AND claimed_at IS NULL FOR UPDATE", [path]);
      if (!reserved.length) {
        await query("UPDATE uploads SET deleted_at = NULL WHERE path = $1", [path]);
        return undefined;
      }
      const found = await findDone(query);
      if (found) return found;
      await query("UPDATE uploads SET unused_at = NULL WHERE path = $1", [path]);
      return finish(query, path);
    });
    if (published) return published;
    await this.#store.delete([path]);
    throw new Refusal("try_again");
  }

  async #refuseSuspended(query: Query, { account, githubId }: Publisher): Promise<void> {
    if ((await query("SELECT 1 FROM suspended WHERE account = $1 OR github_id = $2", [account, githubId])).length) throw new Refusal("suspended");
  }

  async #owned(query: Query, { account }: Publisher, token: string): Promise<Row> {
    const row = await findByToken(query, token);
    if (!row) throw new Refusal("not_found");
    if (row.removed_by === "operator" && (row.account === account || row.account === null)) throw new Refusal("taken_down");
    if (row.account !== account) throw new Refusal("other_owner");
    return row;
  }

  async #extend(query: Query, { login }: Publisher, row: Row, blob: string, upload: Upload): Promise<Published> {
    const now = this.#now();
    const expiresAt = new Date(now + LINK_MS);
    await query("UPDATE publications SET login = $2, blob = $3, sha256 = $4, updated_at = $5, expires_at = $6 WHERE token = $1", [
      row.token,
      login,
      blob,
      upload.sha256,
      new Date(now),
      expiresAt,
    ]);
    return { token: row.token, expiresAtMs: expiresAt.getTime(), isNew: false };
  }

  async #endLinks(query: Query, tokens: string[], by: "owner" | "operator", reason: string | null): Promise<void> {
    const now = new Date(this.#now());
    await query(
      `UPDATE publications SET removed_at = COALESCE(removed_at, $2), removed_by = $3, reason = $4
       WHERE token = ANY($1) AND removed_by IS DISTINCT FROM 'operator'`,
      [tokens, now, by, reason],
    );
    await query(
      `UPDATE uploads SET unused_at = $2 FROM publications
       WHERE publications.blob = uploads.path AND publications.token = ANY($1) AND uploads.unused_at IS NULL`,
      [tokens, now],
    );
  }

  async #deleteBlobsOfEnded(account: string): Promise<void> {
    try {
      await this.#deleteBlobs("path IN (SELECT blob FROM publications WHERE account = $2 AND removed_at IS NOT NULL) AND unused_at IS NOT NULL", account);
    } catch (error) {
      console.error("blob_deletion_failed", error);
      captureError("blob_deletion_failed", error);
    }
  }

  async #deleteBlobs(which: string, value: unknown): Promise<number> {
    await this.#database.query(`UPDATE uploads SET claimed_at = $1 WHERE claimed_at IS NULL AND ${which}`, [new Date(this.#now()), value]);
    let deleted = 0;
    for (;;) {
      const claimed = await this.#database.query<{ path: string }>(
        `SELECT path FROM uploads WHERE claimed_at IS NOT NULL AND deleted_at IS NULL LIMIT ${CLEANUP_BATCH}`,
      );
      if (!claimed.length) return deleted;
      const paths = claimed.map((row) => row.path);
      await this.#store.delete(paths);
      await this.#database.query("UPDATE uploads SET deleted_at = $2 WHERE path = ANY($1)", [paths, new Date(this.#now())]);
      deleted += paths.length;
    }
  }
}
