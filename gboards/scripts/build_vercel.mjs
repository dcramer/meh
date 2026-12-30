import { build } from "esbuild";
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const OUT = ".vercel/output";
const FUNCTION = `${OUT}/functions/index.func`;
const HEADERS = "public/_headers";

const [, ...lines] = readFileSync(HEADERS, "utf8").trim().split("\n");
const headers = Object.fromEntries(lines.map((line) => line.trim().split(": ")));
const write = (file, value) => writeFileSync(file, `${JSON.stringify(value, null, 2)}\n`);

rmSync(OUT, { recursive: true, force: true });
mkdirSync(FUNCTION, { recursive: true });
cpSync("public", `${OUT}/static`, { recursive: true, filter: (file) => file !== HEADERS });
await build({
  entryPoints: ["src/hosts/vercel.ts"],
  outfile: `${FUNCTION}/index.mjs`,
  bundle: true,
  platform: "node",
  target: "node24",
  format: "esm",
  alias: { "cloudflare:workers": "./src/hosts/node/cloudflare_workers.ts" },
  external: ["pg-native"],
  banner: { js: 'import { createRequire } from "node:module"; const require = createRequire(import.meta.url);' },
  logLevel: "warning",
});
write(`${FUNCTION}/.vc-config.json`, { runtime: "nodejs24.x", handler: "index.mjs", launcherType: "Nodejs", shouldAddHelpers: false, supportsResponseStreaming: true, maxDuration: 300 });
write(`${OUT}/config.json`, {
  version: 3,
  routes: [{ src: "/[^/]+\\.(?:js|css|svg|ico)", headers, continue: true }, { handle: "filesystem" }, { src: "/.*", dest: "/index" }],
  crons: [{ path: "/cleanup", schedule: "0 4 * * *" }],
});
