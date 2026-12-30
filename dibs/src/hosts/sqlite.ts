import type { DatabaseSync, StatementSync } from "node:sqlite";
import type { Row, Rows, SqlValue } from "../host.ts";

const MOST_KEPT_STATEMENTS = 200;
const HAS_SEVERAL_STATEMENTS = /;\s*\S/;

export function runQuery<Of extends Row>(connection: DatabaseSync, query: string, values: SqlValue[], statements?: Map<string, StatementSync>): Rows<Of> {
  if (!values.length && HAS_SEVERAL_STATEMENTS.test(query)) {
    connection.exec(query);
    return rowsOf<Of>([]);
  }
  const statement = statements?.get(query) ?? connection.prepare(query);
  if (statements) {
    if (statements.size >= MOST_KEPT_STATEMENTS) statements.clear();
    statements.set(query, statement);
  }
  return rowsOf(statement.all(...values).map((row) => ({ ...row }) as Of));
}

export function runTransaction<T>(connection: DatabaseSync, act: () => T): T {
  connection.exec("BEGIN IMMEDIATE");
  try {
    const result = act();
    connection.exec("COMMIT");
    return result;
  } catch (error) {
    if (connection.isTransaction) connection.exec("ROLLBACK");
    throw error;
  }
}

const rowsOf = <Of>(rows: Of[]): Rows<Of> => ({
  toArray: () => rows,
  one() {
    if (rows.length !== 1) throw new Error(`Expected one row, got ${rows.length}`);
    return rows[0]!;
  },
});
