import { chmodSync } from "node:fs";
import { DatabaseSync, type StatementSync } from "node:sqlite";
import type { Row, Rows, Sql, SqlValue } from "../../host.ts";

const MOST_KEPT_STATEMENTS = 200;
const HAS_SEVERAL_STATEMENTS = /;\s*\S/;

export class Database implements Sql {
  private readonly connection: DatabaseSync;
  private readonly statements = new Map<string, StatementSync>();

  constructor(readonly file: string) {
    this.connection = new DatabaseSync(file, { timeout: 5_000 });
    chmodSync(file, 0o600);
    this.connection.exec("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON");
  }

  exec<Of extends Row = Row>(query: string, ...values: SqlValue[]): Rows<Of> {
    if (!values.length && HAS_SEVERAL_STATEMENTS.test(query)) {
      this.connection.exec(query);
      return rowsOf<Of>([]);
    }
    return rowsOf(this.prepare(query).all(...values).map((row) => ({ ...row }) as Of));
  }

  transaction<T>(act: () => T): T {
    this.connection.exec("BEGIN IMMEDIATE");
    try {
      const result = act();
      this.connection.exec("COMMIT");
      return result;
    } catch (error) {
      this.connection.exec("ROLLBACK");
      throw error;
    }
  }

  clear() {
    this.statements.clear();
    const tables = this.exec<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").toArray();
    this.transaction(() => {
      for (const { name } of tables) this.connection.exec(`DROP TABLE "${name}"`);
    });
    this.connection.exec("VACUUM");
  }

  isEmpty(): boolean {
    return !this.exec("SELECT 1 FROM sqlite_master LIMIT 1").toArray().length;
  }

  close() {
    this.statements.clear();
    this.connection.close();
  }

  private prepare(query: string): StatementSync {
    const known = this.statements.get(query);
    if (known) return known;
    if (this.statements.size >= MOST_KEPT_STATEMENTS) this.statements.clear();
    const statement = this.connection.prepare(query);
    this.statements.set(query, statement);
    return statement;
  }
}

const rowsOf = <Of>(rows: Of[]): Rows<Of> => ({
  toArray: () => rows,
  one() {
    if (rows.length !== 1) throw new Error(`Expected one row, got ${rows.length}`);
    return rows[0]!;
  },
});
