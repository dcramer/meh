import pg from "pg";

export type Query = <Row = Record<string, unknown>>(text: string, values?: unknown[]) => Promise<Row[]>;

export interface Database {
  query: Query;
  transaction<T>(run: (query: Query) => Promise<T>): Promise<T>;
}

const MOST_CONNECTIONS = 5;
const LONGEST_MS = 10_000;

export function postgres(url: string): Database & { close(): Promise<void> } {
  const pool = new pg.Pool({
    connectionString: url,
    max: MOST_CONNECTIONS,
    connectionTimeoutMillis: LONGEST_MS,
    statement_timeout: LONGEST_MS,
    idle_in_transaction_session_timeout: LONGEST_MS,
  });
  pool.on("error", (error) => console.error("database_connection_lost", error.message));
  return {
    query: async <Row>(text: string, values?: unknown[]) => (await pool.query(text, values)).rows as Row[],
    async transaction(run) {
      const client = await pool.connect();
      let broken: Error | undefined;
      try {
        await client.query("BEGIN");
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
    },
    close: () => pool.end(),
  };
}
