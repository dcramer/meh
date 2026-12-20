import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import linksValidator from "starlight-links-validator";
import { icons, sharing } from "./src/head.js";

const page = (name) => `docs/${name}`;

export default defineConfig({
  devToolbar: { enabled: false },
  site: "https://meh.tools",
  redirects: {
    "/docs/plugins": "/docs/extensions/",
    "/docs/phone": "/docs/mobile/",
    "/docs/drawing": "/docs/conversation/",
    "/docs/look": "/docs/threads/#the-marks",
    "/docs/shared-settings": "/docs/gateway/#shared-settings",
  },
  integrations: [
    starlight({
      title: "meh",
      description: "How meh works, and how to use it.",
      customCss: ["./src/docs.css"],
      components: { PageTitle: "./src/docs/Title.astro", Sidebar: "./src/docs/Sidebar.astro" },
      expressiveCode: { defaultProps: { frame: "none" }, styleOverrides: { borderRadius: "12px", borderWidth: "0px" } },
      head: [...icons, ...sharing],
      plugins: [linksValidator()],
      sidebar: [
        { label: "Overview", items: ["docs", ...["design", "roadmap", "setup"].map(page)] },
        {
          label: "Architecture",
          items: ["gateway", "worker", "mehd", "placement", "pairing", "moving", "updates", "security"].map(page),
        },
        { label: "Applications", items: ["desktop", "mobile"].map(page) },
        { label: "Components", items: ["janitor", "speech", "mcp", "skills", "search"].map(page) },
        { label: "Extensions", items: ["extensions", "browser", "ios-simulator", "extension-spec"].map(page) },
        { label: "Threads", items: ["new-thread", "threads", "conversation", "worktrees", "projects", "pull-requests"].map(page) },
        { label: "Agents", items: ["agents", "profiles", "agent-tools"].map(page) },
        { label: "Not built yet", items: ["sandbox", "localhost"].map(page) },
        { label: "Reference", items: ["command", "api", "logs", "trouble"].map(page) },
        { label: "The fine print", items: ["privacy", "terms", "support"] },
      ],
    }),
  ],
});
