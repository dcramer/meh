import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import linksValidator from "starlight-links-validator";
import { markdownPages } from "./src/docs/markdown-build.js";
import { icons, sharing } from "./src/head.js";

const site = "https://meh.tools";
const page = (name) => `docs/${name}`;
const sidebar = [
  { label: "Overview", items: ["docs", ...["design", "roadmap", "setup"].map(page)] },
  {
    label: "Architecture",
    items: ["gateway", "worker", "mehd", "placement", "pairing", "moving", "updates", "security"].map(page),
  },
  { label: "Applications", items: ["desktop", "mobile"].map(page) },
  { label: "Components", items: ["janitor", "speech", "mcp", "skills", "search"].map(page) },
  { label: "Extensions", items: ["extensions", ...["building", "browser", "ios-simulator", "android-emulator", "blender", "sentry"].map((name) => `extensions/${name}`)].map(page) },
  { label: "Threads", items: ["new-thread", "threads", "conversation", "projects", "pull-requests"].map(page) },
  { label: "Habitats", items: ["habitats", "worktrees", "sandbox"].map(page) },
  { label: "Agents", items: ["agents", "profiles", "agent-tools"].map(page) },
  { label: "Not built yet", items: ["localhost"].map(page) },
  { label: "Reference", items: ["command", "api", "logs", "trouble"].map(page) },
  { label: "The fine print", items: ["privacy", "terms", "support"] },
];

export default defineConfig({
  devToolbar: { enabled: false },
  site,
  integrations: [
    starlight({
      title: "meh",
      description: "How meh works, and how to use it.",
      customCss: ["./src/docs.css"],
      components: { PageTitle: "./src/docs/Title.astro", Sidebar: "./src/docs/Sidebar.astro" },
      expressiveCode: { defaultProps: { frame: "none" }, styleOverrides: { borderRadius: "12px", borderWidth: "0px" } },
      head: [...icons, ...sharing],
      plugins: [linksValidator({ exclude: ["/docs/*.md", "/docs/**/*.md"] })],
      routeMiddleware: "./src/docs/alone.js",
      sidebar,
    }),
    markdownPages(sidebar, site),
  ],
});
