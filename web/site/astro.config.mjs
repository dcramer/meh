import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import linksValidator from "starlight-links-validator";

const page = (name) => `docs/${name}`;

export default defineConfig({
  devToolbar: { enabled: false },
  site: "https://meh.tools",
  integrations: [
    starlight({
      title: "meh",
      description: "How meh works, and how to use it.",
      customCss: ["./src/docs.css"],
      components: { PageTitle: "./src/docs/Title.astro", Sidebar: "./src/docs/Sidebar.astro" },
      expressiveCode: { defaultProps: { frame: "none" }, styleOverrides: { borderRadius: "12px", borderWidth: "0px" } },
      head: [{ tag: "link", attrs: { rel: "icon", href: "data:," } }],
      plugins: [linksValidator()],
      sidebar: [
        { label: "Start", items: ["docs", ...["setup", "design", "roadmap"].map(page)] },
        {
          label: "Working in threads",
          items: ["new-thread", "threads", "conversation", "worktrees", "pull-requests", "projects"].map(page),
        },
        { label: "Agents", items: ["agents", "profiles", "agent-tools", "mcp"].map(page) },
        { label: "Devices", items: ["gateway", "worker", "placement", "pairing", "shared-settings", "moving", "security"].map(page) },
        { label: "The programs", items: ["app", "mehd", "updates", "look", "drawing"].map(page) },
        { label: "Not built yet", items: ["phone", "search", "sandbox", "plugins", "localhost"].map(page) },
        { label: "Reference", items: ["command", "api", "logs", "trouble"].map(page) },
      ],
    }),
  ],
});
