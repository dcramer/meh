import { DatabaseSync } from "node:sqlite";
import { gunzipSync, gzipSync } from "node:zlib";
import type { Row, Rows, Sql, SqlValue } from "../../host.ts";
import { runQuery, runTransaction } from "../sqlite.ts";

export class MemoryDatabase implements Sql {
  private connection = openEmpty();
  private savedChanges = 0;
  isCleared = false;

  exec<Of extends Row = Row>(query: string, ...values: SqlValue[]): Rows<Of> {
    return runQuery<Of>(this.connection, query, values);
  }

  transaction<T>(act: () => T): T {
    return runTransaction(this.connection, act);
  }

  get hasChanged(): boolean {
    return this.changes() !== this.savedChanges;
  }

  markSaved() {
    this.savedChanges = this.changes();
  }

  clear() {
    this.load(undefined);
    this.isCleared = true;
  }

  load(data: Uint8Array | undefined) {
    this.connection.close();
    this.connection = openEmpty();
    this.isCleared = false;
    if (data) this.connection.deserialize(gunzipSync(data));
    this.markSaved();
  }

  save(): Uint8Array {
    return gzipSync(this.connection.serialize());
  }

  private changes(): number {
    return Number((this.connection.prepare("SELECT total_changes() AS changes").get() as { changes: number }).changes);
  }
}

const openEmpty = () => {
  const connection = new DatabaseSync(":memory:");
  connection.exec("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON");
  return connection;
};
