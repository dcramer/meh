import { PGlite } from "@electric-sql/pglite";
import { mkdtempSync, openAsBlob, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export async function setup() {
  const folder = mkdtempSync(join(tmpdir(), "gboards-postgres-"));
  const database = await PGlite.create();
  process.env.EMPTY_POSTGRES = join(folder, "empty.tar");
  writeFileSync(process.env.EMPTY_POSTGRES, Buffer.from(await (await database.dumpDataDir("none")).arrayBuffer()));
  await database.close();
  return () => rmSync(folder, { recursive: true, force: true });
}

export const openEmptyPostgres = async () => PGlite.create({ loadDataDir: await openAsBlob(process.env.EMPTY_POSTGRES!) });
