import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import linksValidator from "starlight-links-validator";

export default defineConfig({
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
      // The plan for the rest is in docs/website-docs.md.
      sidebar: [
        { label: "Start", items: ["docs"] },
        { label: "Components", items: ["docs/gateway", "docs/worker"] },
        { label: "Reference", items: ["docs/api"] },
      ],
    }),
  ],
});
