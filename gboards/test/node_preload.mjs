import { registerHooks } from "node:module";

const GITHUB = new Set(["github.com", "api.github.com"]);
const real = globalThis.fetch;

registerHooks({
  resolve: (name, context, next) => next(name === "cloudflare:workers" ? new URL("../src/hosts/node/cloudflare_workers.ts", import.meta.url).href : name, context),
});

globalThis.fetch = async (url, init = {}) => {
  if (!GITHUB.has(new URL(url).hostname)) throw new Error(`Tests don't reach ${url}`);
  const headers = new Headers(init.headers);
  headers.set("X-Asked-Url", String(url));
  const response = await real(process.env.FAKE_GITHUB, { ...init, headers, redirect: "manual" });
  const next = response.headers.get("Location");
  return next && (init.redirect ?? "follow") === "follow" ? globalThis.fetch(next, init) : response;
};
