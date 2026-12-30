import type { Database } from "./database.ts";

const MOST_LISTED = 1_000;

type Entry = { key: string; value: string; metadata: string | null; expires_at: number | null };
type PutOptions = { expirationTtl?: number; expiration?: number; metadata?: unknown };
type ListOptions = { prefix?: string; limit?: number; cursor?: string };

export class KeyValues {
  constructor(private readonly database: Database) {
    database.exec("CREATE TABLE IF NOT EXISTS key_values (key TEXT PRIMARY KEY, value TEXT NOT NULL, metadata TEXT, expires_at INTEGER) WITHOUT ROWID");
  }

  async get(key: string, as?: "text" | "json" | { type?: "text" | "json" }): Promise<any> {
    const [entry] = this.database.exec<Entry>("SELECT * FROM key_values WHERE key = ? AND (expires_at IS NULL OR expires_at > ?)", key, Date.now()).toArray();
    if (!entry) return null;
    return (typeof as === "object" ? as.type : as) === "json" ? JSON.parse(entry.value) : entry.value;
  }

  async put(key: string, value: string, { expirationTtl, expiration, metadata }: PutOptions = {}) {
    if (typeof value !== "string") throw new TypeError("Only text can be kept");
    const expiresAt = expiration !== undefined ? expiration * 1000 : expirationTtl !== undefined ? Date.now() + expirationTtl * 1000 : null;
    this.database.exec(
      "INSERT OR REPLACE INTO key_values (key, value, metadata, expires_at) VALUES (?, ?, ?, ?)",
      key,
      value,
      metadata === undefined ? null : JSON.stringify(metadata),
      expiresAt,
    );
  }

  async delete(key: string) {
    this.database.exec("DELETE FROM key_values WHERE key = ?", key);
  }

  async list({ prefix = "", limit = MOST_LISTED, cursor = "" }: ListOptions = {}) {
    const most = Math.min(limit, MOST_LISTED);
    const found = this.database
      .exec<Entry>(
        "SELECT * FROM key_values WHERE key >= ?1 AND key > ?2 AND substr(key, 1, length(?1)) = ?1 AND (expires_at IS NULL OR expires_at > ?3) ORDER BY key LIMIT ?4",
        prefix,
        cursor,
        Date.now(),
        most + 1,
      )
      .toArray();
    const keys = found.slice(0, most).map(({ key, metadata, expires_at }) => ({
      name: key,
      ...(metadata === null ? {} : { metadata: JSON.parse(metadata) }),
      ...(expires_at === null ? {} : { expiration: Math.ceil(expires_at / 1000) }),
    }));
    return found.length > most ? { keys, list_complete: false as const, cursor: keys.at(-1)!.name, cacheStatus: null } : { keys, list_complete: true as const, cacheStatus: null };
  }

  forgetExpired() {
    this.database.exec("DELETE FROM key_values WHERE expires_at <= ?", Date.now());
  }
}
