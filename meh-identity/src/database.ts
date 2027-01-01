import pg from "pg";

export type Query = <Row = Record<string, unknown>>(text: string, values?: unknown[]) => Promise<Row[]>;

export interface Database {
  query: Query;
  transaction<T>(run: (query: Query) => Promise<T>): Promise<T>;
}

const MOST_CONNECTIONS = 5;
const LONGEST_MS = 10_000;
const BEGIN = `BEGIN; SET LOCAL statement_timeout = ${LONGEST_MS}; SET LOCAL idle_in_transaction_session_timeout = ${LONGEST_MS}`;

export function postgres(url: string): Database & { close(): Promise<void> } {
  const pool = new pg.Pool({ connectionString: url, max: MOST_CONNECTIONS, connectionTimeoutMillis: LONGEST_MS });
  pool.on("connect", (client) => client.on("error", (error) => console.error("database_connection_lost", error.message)));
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
