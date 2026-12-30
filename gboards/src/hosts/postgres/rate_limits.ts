import { createHmac } from "node:crypto";
import { CALLS_A_MINUTE, type Limit } from "../../host.ts";
import type { Query } from "./query.ts";

const MINUTE = 60_000;

export class PostgresRateLimits {
  constructor(
    private readonly query: Query,
    private readonly secret: string,
    private readonly most: Record<Limit, number> = CALLS_A_MINUTE,
  ) {}

  async isWithin(limit: Limit, caller: string): Promise<boolean> {
    const id = `${limit} ${createHmac("sha256", this.secret).update(caller).digest("base64url")}`;
    const now = Date.now();
    const [{ count } = { count: 0 }] = await this.query<{ count: number }>(
      `INSERT INTO gboards_calls AS calls (id, since, count) VALUES ($1, $2, 1)
       ON CONFLICT (id) DO UPDATE SET
         count = CASE WHEN calls.since <= $3 THEN 1 ELSE calls.count + 1 END,
         since = CASE WHEN calls.since <= $3 THEN excluded.since ELSE calls.since END
       RETURNING count`,
      [id, now, now - MINUTE],
    );
    return count <= this.most[limit];
  }

  async forgetOld() {
    await this.query("DELETE FROM gboards_calls WHERE since <= $1", [Date.now() - MINUTE]);
  }
}
