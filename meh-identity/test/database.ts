import { randomBytes } from "node:crypto";
import { PGlite } from "@electric-sql/pglite";
import { type Database, postgres } from "../src/database.ts";

const REAL = process.env.TEST_DATABASE_URL;
export const isRealPostgres = REAL !== undefined;

export async function testDatabase(): Promise<Database & { close(): Promise<unknown> }> {
  if (REAL) {
    const schema = `test_${randomBytes(8).toString("hex")}`;
    const first = postgres(REAL);
    await first.query(`CREATE SCHEMA ${schema}`);
    await first.close();
    const url = new URL(REAL);
    url.searchParams.set("options", `-c search_path=${schema}`);
    return postgres(url.toString());
  }
  const lite = await PGlite.create();
  return {
    query: async <Row>(text: string, values?: unknown[]) => (await lite.query<Row>(text, values)).rows,
    transaction: (run) => lite.transaction((tx) => run(async <Row>(text: string, values?: unknown[]) => (await tx.query<Row>(text, values)).rows)),
    close: () => lite.close(),
  };
}
