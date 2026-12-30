import type { Query } from "./query.ts";

const MOST_LISTED = 1_000;

type Entry = { key: string; value: string; metadata: string | null; expires_at: string | number | null };
type PutOptions = { expirationTtl?: number; expiration?: number; metadata?: unknown };
type ListOptions = { prefix?: string; limit?: number; cursor?: string };

export class PostgresKeyValues {
  constructor(private readonly query: Query) {}

  async get(key: string, as?: "text" | "json" | { type?: "text" | "json" }): Promise<any> {
    const [entry] = await this.query<Entry>("SELECT * FROM gboards_key_values WHERE key = $1 AND (expires_at IS NULL OR expires_at > $2)", [key, Date.now()]);
    if (!entry) return null;
    return (typeof as === "object" ? as.type : as) === "json" ? JSON.parse(entry.value) : entry.value;
  }

  async put(key: string, value: string, { expirationTtl, expiration, metadata }: PutOptions = {}) {
    if (typeof value !== "string") throw new TypeError("Only text can be kept");
    const expiresAt = expiration !== undefined ? expiration * 1000 : expirationTtl !== undefined ? Date.now() + expirationTtl * 1000 : null;
    await this.query(
      `INSERT INTO gboards_key_values (key, value, metadata, expires_at) VALUES ($1, $2, $3, $4)
       ON CONFLICT (key) DO UPDATE SET value = excluded.value, metadata = excluded.metadata, expires_at = excluded.expires_at`,
      [key, value, metadata === undefined ? null : JSON.stringify(metadata), expiresAt],
    );
  }

  async delete(key: string) {
    await this.query("DELETE FROM gboards_key_values WHERE key = $1", [key]);
  }

  async list({ prefix = "", limit = MOST_LISTED, cursor = "" }: ListOptions = {}) {
    const most = Math.min(limit, MOST_LISTED);
    const found = await this.query<Entry>(
      `SELECT key, metadata, expires_at FROM gboards_key_values
       WHERE key >= $1 AND key > $2 AND starts_with(key, $1) AND (expires_at IS NULL OR expires_at > $3) ORDER BY key LIMIT $4`,
      [prefix, cursor, Date.now(), most + 1],
    );
    const keys = found.slice(0, most).map(({ key, metadata, expires_at }) => ({
      name: key,
      ...(metadata === null ? {} : { metadata: JSON.parse(metadata) }),
      ...(expires_at === null ? {} : { expiration: Math.ceil(Number(expires_at) / 1000) }),
    }));
    return found.length > most ? { keys, list_complete: false as const, cursor: keys.at(-1)!.name, cacheStatus: null } : { keys, list_complete: true as const, cacheStatus: null };
  }

  async forgetExpired() {
    await this.query("DELETE FROM gboards_key_values WHERE expires_at <= $1", [Date.now()]);
  }
}
