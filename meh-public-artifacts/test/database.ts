import { randomBytes } from "node:crypto";
import { type Database, postgres } from "../src/database.ts";
import { pgliteDatabase } from "../src/pglite_database.ts";

const REAL = process.env.TEST_DATABASE_URL;
export const isRealPostgres = REAL !== undefined;

export async function testDatabase(): Promise<Database & { close(): Promise<void> }> {
  if (!REAL) return pgliteDatabase();
  const schema = `test_${randomBytes(8).toString("hex")}`;
  const first = postgres(REAL);
  await first.query(`CREATE SCHEMA ${schema}`);
  await first.close();
  const url = new URL(REAL);
  url.searchParams.set("options", `-c search_path=${schema}`);
  return postgres(url.toString());
}
