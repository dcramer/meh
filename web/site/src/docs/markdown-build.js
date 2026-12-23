import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { htmlToMarkdown, llmsTxt } from "./markdown.js";

const mdPathOf = (slug) => (slug === "docs" ? "/docs/index.md" : `/${slug}.md`);

export function markdownPages(sidebar, origin) {
  return {
    name: "meh-markdown-pages",
    hooks: {
      "astro:build:done"({ dir }) {
        const root = fileURLToPath(dir);
        const groups = [];
        for (const group of sidebar) {
          const pages = [];
          for (const item of group.items) {
            const slug = typeof item === "string" ? item : item.slug;
            const htmlPath = join(root, slug, "index.html");
            if (!existsSync(htmlPath)) continue;
            const md = htmlToMarkdown(readFileSync(htmlPath, "utf8"), { origin });
            const nonCode = md
              .split(/^(````?[\s\S]*?^````?)$/m)
              .filter((_, i) => i % 2 === 0)
              .join("");
            if (/^<|^import |\]\(\//m.test(nonCode)) {
              throw new Error(`Invalid Markdown generated for ${slug}`);
            }
            const mdPath = mdPathOf(slug);
            const out = join(root, mdPath.slice(1));
            mkdirSync(dirname(out), { recursive: true });
            writeFileSync(out, md);
            const lines = md.split("\n");
            const title = lines[0]?.replace(/^# /, "") ?? slug;
            const description = lines[2] && !lines[2].startsWith("#") ? lines[2] : "";
            pages.push({ title, mdPath, description });
          }
          if (pages.length) groups.push({ label: group.label, pages });
        }
        writeFileSync(join(root, "llms.txt"), llmsTxt(groups, { origin }));
      },
    },
  };
}
