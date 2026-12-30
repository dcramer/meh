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
  { label: "Architecture", items: ["gateway", "worker", "mehd"].map(page) },
  { label: "Devices", items: ["pairing", "updates", "moving", "repair"].map(page) },
  { label: "Apps", items: ["desktop", "mobile", "speech"].map(page) },
  { label: "Threads", items: ["threads", "new-thread", "placement", "conversation", "spaces", "artifacts", "search", "janitor"].map(page) },
  { label: "Projects and code", items: ["projects", "habitats", "worktrees", "sandbox", "pull-requests"].map(page) },
  { label: "Agents", items: ["agents", "subthreads", "profiles", "groups", "mcp", "dibs", "skills"].map(page) },
  { label: "Extensions", items: ["extensions", ...["browser", "ios-simulator", "android-emulator", "blender", "sentry", "building"].map((name) => `extensions/${name}`)].map(page) },
  { label: "Reference", items: ["command", "agent-tools", "api"].map(page) },
  { label: "Help and legal", items: [page("trouble"), "support", "privacy", "terms"] },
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
