import { chmodSync, existsSync, rmSync } from "node:fs";
import { DatabaseSync, type StatementSync } from "node:sqlite";
import type { Row, Rows, Sql, SqlValue } from "../../host.ts";

const MOST_KEPT_STATEMENTS = 200;
const HAS_SEVERAL_STATEMENTS = /;\s*\S/;
const ONLY_READS = /^\s*SELECT\b/i;
const nothing = new DatabaseSync(":memory:");

export class Database implements Sql {
  private connection: DatabaseSync | undefined;
  private readonly statements = new Map<string, StatementSync>();

  constructor(private readonly file: string) {
    if (existsSync(file)) this.open();
  }

  get isOnDisk(): boolean {
    return this.connection !== undefined;
  }

  exec<Of extends Row = Row>(query: string, ...values: SqlValue[]): Rows<Of> {
    if (!this.connection && ONLY_READS.test(query)) return runQuery<Of>(nothing, query, values);
    return runQuery<Of>(this.open(), query, values, this.statements);
  }

  transaction<T>(act: () => T): T {
    return runTransaction(this.open(), act);
  }

  clear() {
    this.close();
    for (const end of ["", "-wal", "-shm"]) rmSync(this.file + end, { force: true });
  }

  close() {
    this.statements.clear();
    this.connection?.close();
    this.connection = undefined;
  }

  private open(): DatabaseSync {
    if (this.connection) return this.connection;
    const connection = new DatabaseSync(this.file, { timeout: 5_000 });
    chmodSync(this.file, 0o600);
    connection.exec("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON");
    this.connection = connection;
    return connection;
  }
}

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
