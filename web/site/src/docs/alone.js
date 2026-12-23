import { getCollection } from "astro:content";
import { defineRouteMiddleware } from "@astrojs/starlight/route-data";

const named = new Map((await getCollection("docs", ({ data }) => data.alone)).map(({ id, data }) => [`/${id}/`, data.alone]));

export const onRequest = defineRouteMiddleware(({ locals }) => {
  const { entry, head, pagination, siteTitle } = locals.starlightRoute;
  for (const link of [pagination.prev, pagination.next]) if (named.has(link?.href)) link.label = named.get(link.href);
  const mdHref = entry.id === "docs" ? "/docs/index.md" : `/${entry.id}.md`;
  head.push({ tag: "link", attrs: { rel: "alternate", type: "text/markdown", href: mdHref } });
  const { alone } = entry.data;
  if (!alone) return;
  head.find(({ tag }) => tag === "title").content = `${alone} | ${siteTitle}`;
  head.find(({ attrs }) => attrs?.property === "og:title").attrs.content = alone;
});
