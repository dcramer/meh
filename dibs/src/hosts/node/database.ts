import { chmodSync, existsSync, rmSync } from "node:fs";
import { DatabaseSync, type StatementSync } from "node:sqlite";
import type { Row, Rows, Sql, SqlValue } from "../../host.ts";
import { runQuery, runTransaction } from "../sqlite.ts";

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
    connection.exec("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON");
    this.connection = connection;
    return connection;
  }
}
