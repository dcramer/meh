import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const publicDir = join(import.meta.dirname, "..", "public");
mkdirSync(publicDir, { recursive: true });

const blobBase = (process.env.BLOB_PUBLIC_BASE_URL ?? "").trim().replace(/\/+$/, "");
const sandboxOrigin = (process.env.SANDBOX_ORIGIN ?? "").trim().replace(/\/+$/, "");

const config = {
  blobBase: blobBase || "/b",
  sandboxOrigin,
};

writeFileSync(join(publicDir, "config.json"), `${JSON.stringify(config, null, 2)}\n`);
