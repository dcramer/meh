import { fileURLToPath } from "node:url";
import { serve } from "./node/serve.ts";
import { readSettings } from "./node/settings.ts";

process.umask(0o077);

try {
  const settings = readSettings(process.env);
  const { port, stop } = await serve(settings, fileURLToPath(new URL("../public", import.meta.url).href));
  console.log(`gboards listens on ${settings.address}:${port} for ${settings.PUBLIC_URL}`);
  for (const signal of ["SIGINT", "SIGTERM"] as const) process.once(signal, () => void stop().then(() => process.exit(0)));
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exit(1);
}
