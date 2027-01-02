import pg from "pg";
import { codeOf, log, ReportableError } from "./telemetry.ts";

export type Query = <Row = Record<string, unknown>>(text: string, values?: unknown[]) => Promise<Row[]>;

export interface Database {
  query: Query;
  transaction<T>(run: (query: Query) => Promise<T>): Promise<T>;
}

export const lockFor = (query: Query, what: string): Promise<unknown> => query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))", [what]);

const MOST_CONNECTIONS = 5;
const LONGEST_MS = 10_000;
const LONGEST_CHECK_MS = 5_000;
const BEGIN = `BEGIN; SET LOCAL statement_timeout = ${LONGEST_MS}; SET LOCAL idle_in_transaction_session_timeout = ${LONGEST_MS}`;

export function postgres(url: string): Database & { close(): Promise<void> } {
  const pool = new pg.Pool({ connectionString: url, max: MOST_CONNECTIONS, connectionTimeoutMillis: LONGEST_MS });
  pool.on("connect", (client) =>
    client.on("error", (error) => {
      console.error("database_connection_lost", error.message);
      log("warn", "database_connection_lost", { "meh.code": codeOf(error) });
    }),
  );
  pool.on("error", () => undefined);
  const transaction = async <T>(run: (query: Query) => Promise<T>): Promise<T> => {
    const client = await pool.connect();
    let broken: Error | undefined;
    try {
      await client.query(BEGIN);
      const result = await run(async <Row>(text: string, values?: unknown[]) => (await client.query(text, values)).rows as Row[]);
      await client.query("COMMIT");
      return result;
    } catch (error) {
      await client.query("ROLLBACK").catch((lost: Error) => {
        broken = lost;
      });
      throw error;
    } finally {
      client.release(broken);
    }
  };
  return {
    query: <Row>(text: string, values?: unknown[]) => transaction((query) => query<Row>(text, values)),
    transaction,
    close: () => pool.end(),
  };
}

export async function checkConnection(database: Database): Promise<void> {
  let timer: NodeJS.Timeout | undefined;
  const tooLate = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new ReportableError("The database didn't answer in time")), LONGEST_CHECK_MS);
  });
  try {
    await Promise.race([database.query("SELECT 1"), tooLate]);
  } finally {
    clearTimeout(timer);
  }
}

export async function migrate(database: Database, lock: number, versionTable: string, migrations: readonly string[]): Promise<void> {
  await database.transaction(async (query) => {
    await query("SELECT pg_advisory_xact_lock($1)", [lock]);
    await query(`CREATE TABLE IF NOT EXISTS ${versionTable} (version integer NOT NULL)`);
    const [applied] = await query<{ version: number }>(`SELECT version FROM ${versionTable}`);
    const pending = migrations.slice(applied?.version ?? 0);
    for (const statement of pending.flatMap((migration) => migration.split(";"))) if (statement.trim()) await query(statement);
    if (!applied) await query(`INSERT INTO ${versionTable} (version) VALUES ($1)`, [migrations.length]);
    else if (pending.length) await query(`UPDATE ${versionTable} SET version = $1`, [migrations.length]);
  });
}
