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
        { label: "Start", items: ["docs", ...["setup", "design", "roadmap"].map(page)] },
        {
          label: "Working in threads",
          items: ["new-thread", "threads", "conversation", "worktrees", "pull-requests", "projects", "search"].map(page),
        },
        { label: "Agents", items: ["agents", "profiles", "agent-tools", "mcp", "skills"].map(page) },
        { label: "Devices", items: ["gateway", "worker", "placement", "pairing", "moving", "security"].map(page) },
        { label: "The programs", items: ["desktop", "extensions", "mehd", "updates", "speech"].map(page) },
        { label: "Not built yet", items: ["mobile", "sandbox", "localhost"].map(page) },
        { label: "Reference", items: ["command", "api", "extension-spec", "logs", "trouble"].map(page) },
        { label: "The fine print", items: ["privacy", "terms", "support"] },
      ],
    }),
  ],
});
