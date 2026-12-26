import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import linksValidator from "starlight-links-validator";
import { markdownPages } from "./src/docs/markdown-build.js";
import { icons, sharing } from "./src/head.js";

const site = "https://meh.tools";
const page = (name) => `docs/${name}`;
const sidebar = [
  { label: "Overview", items: ["docs", ...["compare", "design", "roadmap"].map(page)] },
  { label: "Getting started", items: ["setup", "security"].map(page) },
  {
    label: "Architecture",
    items: ["gateway", "worker", "mehd", "placement", "pairing", "moving", "updates"].map(page),
  },
  { label: "Applications", items: ["desktop", "mobile"].map(page) },
  { label: "Threads", items: ["new-thread", "speech", "threads", "conversation", "search", "projects", "pull-requests"].map(page) },
  { label: "Habitats", items: ["habitats", "worktrees", "sandbox", "janitor"].map(page) },
  { label: "Agents", items: ["agents", "profiles", "mcp", "skills", "agent-tools"].map(page) },
  { label: "Extensions", items: ["extensions", ...["building", "browser", "ios-simulator", "android-emulator", "blender", "sentry"].map((name) => `extensions/${name}`)].map(page) },
  { label: "Reference", items: ["command", "api", "trouble"].map(page) },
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
      plugins: [linksValidator({ exclude: ["/docs/*.md", "/docs/**/*.md", "/iphone/"] })],
      routeMiddleware: "./src/docs/alone.js",
      sidebar,
    }),
    markdownPages(sidebar, site),
  ],
});
