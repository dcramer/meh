import { mkdir } from "node:fs/promises";
import { PGlite } from "@electric-sql/pglite";
import type { Database } from "./database.ts";

export async function pgliteDatabase(folder?: string): Promise<Database & { close(): Promise<void> }> {
  if (folder) await mkdir(folder, { recursive: true });
  const lite = await PGlite.create(folder);
  return {
    query: async <Row>(text: string, values?: unknown[]) => (await lite.query<Row>(text, values)).rows,
    transaction: (run) => lite.transaction((tx) => run(async <Row>(text: string, values?: unknown[]) => (await tx.query<Row>(text, values)).rows)),
    close: () => lite.close(),
  };
}
