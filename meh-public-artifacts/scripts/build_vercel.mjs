import { writeFileSync } from "node:fs";
import { join } from "node:path";

if (!process.env.SENTRY_DSN?.trim()) throw new Error("Set SENTRY_DSN, where reports of shared pages go");
const sandboxOrigin = (process.env.SANDBOX_ORIGIN ?? "").trim().replace(/\/+$/, "");

writeFileSync(join(import.meta.dirname, "..", "public", "config.json"), `${JSON.stringify({ sandboxOrigin, takesReports: true }, null, 2)}\n`);
