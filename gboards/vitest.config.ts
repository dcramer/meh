import { defineConfig } from "vitest/config";

const onEachHost = ["test/projects.test.ts", "test/sign_in.test.ts", "test/tools.test.ts", "test/view.test.ts"];

export default defineConfig({
  test: {
    projects: [
      { test: { name: "cloudflare", env: { GBOARDS_HOST: "cloudflare" }, include: onEachHost } },
      { test: { name: "node", env: { GBOARDS_HOST: "node" }, include: onEachHost } },
      { test: { name: "any host", include: ["test/setup.test.ts", "test/node_host.test.ts"] } },
    ],
  },
});
