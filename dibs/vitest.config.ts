import { existsSync } from "node:fs";
import { defineConfig } from "vitest/config";

if (existsSync("/dev/shm")) process.env.TMPDIR = "/dev/shm";

const onEachHost = ["test/abuse.test.ts", "test/api.test.ts", "test/operator.test.ts", "test/projects.test.ts", "test/sign_in.test.ts", "test/tools.test.ts", "test/view.test.ts"];

export default defineConfig({
  test: {
    maxWorkers: 3,
    projects: [
      { test: { name: "cloudflare", env: { DIBS_HOST: "cloudflare" }, include: onEachHost } },
      { test: { name: "node", env: { DIBS_HOST: "node" }, include: onEachHost } },
      { test: { name: "postgres", env: { DIBS_HOST: "postgres" }, globalSetup: "test/empty_postgres.ts", include: onEachHost } },
      {
        resolve: { alias: { "cloudflare:workers": new URL("src/hosts/cloudflare_workers.ts", import.meta.url).pathname } },
        test: { name: "any host", globalSetup: "test/empty_postgres.ts", server: { deps: { inline: ["@cloudflare/workers-oauth-provider"] } }, include: ["test/setup.test.ts", "test/account.test.ts", "test/cleanup.test.ts", "test/node_host.test.ts", "test/postgres_host.test.ts", "test/vercel_build.test.ts", "test/waiting.test.ts"] },
      },
    ],
  },
});
