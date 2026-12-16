import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import linksValidator from "starlight-links-validator";

const page = (name) => `docs/${name}`;

export default defineConfig({
  devToolbar: { enabled: false },
  // Set `site: "https://meh.tools"` when the docs open. It adds a sitemap, so not before.
  integrations: [
    starlight({
      title: "meh",
      description: "How meh works, and how to use it.",
      customCss: ["./src/docs.css"],
      expressiveCode: { defaultProps: { frame: "none" } }, // No pretend windows around commands.
      head: [
        { tag: "meta", attrs: { name: "robots", content: "noindex" } }, // Until the docs open.
        { tag: "link", attrs: { rel: "icon", href: "data:," } },
      ],
      plugins: [linksValidator()],
      sidebar: [
        { label: "Start", items: ["docs"] },
        {
          label: "Components",
          items: ["gateway", "worker", "app", "mehd", "agents", "agent-tools", "mcp", "conversation"].map(page),
        },
        { label: "What they work with", items: ["threads", "worktrees", "projects", "profiles", "pull-requests"].map(page) },
        { label: "How they connect", items: ["pairing", "shared-settings", "placement", "security"].map(page) },
        { label: "Using meh", items: ["setup", "command", "trouble"].map(page) },
        { label: "Reference", items: ["api", "logs"].map(page) },
      ],
    }),
  ],
});
