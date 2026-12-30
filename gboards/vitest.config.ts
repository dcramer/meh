import { existsSync } from "node:fs";
import { defineConfig } from "vitest/config";

if (existsSync("/dev/shm")) process.env.TMPDIR = "/dev/shm";

const onEachHost = ["test/projects.test.ts", "test/sign_in.test.ts", "test/tools.test.ts", "test/view.test.ts"];

export default defineConfig({
  test: {
    projects: [
      { test: { name: "cloudflare", env: { GBOARDS_HOST: "cloudflare" }, include: onEachHost } },
      { test: { name: "node", env: { GBOARDS_HOST: "node" }, include: onEachHost } },
      { test: { name: "postgres", env: { GBOARDS_HOST: "postgres" }, globalSetup: "test/empty_postgres.ts", include: onEachHost } },
      {
        resolve: { alias: { "cloudflare:workers": new URL("src/hosts/cloudflare_workers.ts", import.meta.url).pathname } },
        test: { name: "any host", globalSetup: "test/empty_postgres.ts", server: { deps: { inline: ["@cloudflare/workers-oauth-provider"] } }, include: ["test/setup.test.ts", "test/node_host.test.ts", "test/postgres_host.test.ts", "test/vercel_build.test.ts", "test/waiting.test.ts"] },
      },
    ],
  },
});
