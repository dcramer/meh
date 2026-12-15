// Stands in for the native host: the page, its blobs, and app frames on another origin.
// Listens on this computer only. Run it through `npm run dev`.

import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import esbuild from "esbuild";
import { framePolicy } from "../src/frame-policy.ts";
import { blobs, scenes } from "./scenes.ts";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

export async function serve({ port = 0 } = {}) {
  const page = await readFile(here("../dist/conversation.html"), "utf8");
  const host = await esbuild.build({ entryPoints: [here("host.ts")], bundle: true, write: false, format: "esm" });
  const threads = Object.values(scenes(Date.now()));
  /** Paths that hostile content reached and shouldn't have. */
  const leaks: string[] = [];

  const server = createServer((request, response) => {
    const reply = (status: number, type: string, body: string | Buffer, headers = {}) => {
      response.writeHead(status, { "content-type": type, "cache-control": "no-store", ...headers });
      response.end(body);
    };
    const url = new URL(request.url!, "http://localhost");
    if (url.pathname === "/leak") {
      leaks.push(url.search);
      return reply(200, "text/html", "leaked", { "access-control-allow-origin": "*" });
    }
    if (request.headers.host?.startsWith("meh-app.localhost")) {
      const [, thread, seq, index] = url.pathname.split("/");
      const event = threads.find((scene) => scene.thread === thread)?.events[Number(seq) - 1];
      const blocks = event && "content" in event ? event.content : event?.kind === "step" ? event.result : [];
      const block = blocks?.[Number(index)];
      const html = block?.type === "app" ? block.html : block?.type === "resource" && block.mime === "text/html" ? block.data : null;
      if (!html || !("text" in html)) return reply(404, "text/plain", "No such frame");
      return reply(200, "text/html; charset=utf-8", html.text, {
        "content-security-policy": framePolicy((block?.type === "app" && block.domains) || []),
        "x-content-type-options": "nosniff",
      });
    }
    if (url.pathname.startsWith("/blob/")) {
      const blob = blobs[decodeURIComponent(url.pathname.slice(6))];
      return blob
        ? reply(200, blob.mime, blob.body, { "x-content-type-options": "nosniff", "content-security-policy": "sandbox; default-src 'none'" })
        : reply(404, "text/plain", "No such blob");
    }
    switch (url.pathname) {
      case "/":
        return readFile(here("index.html")).then((body) => reply(200, "text/html; charset=utf-8", body));
      case "/host.js":
        return reply(200, "text/javascript", host.outputFiles[0]!.text);
      case "/conversation.html":
        return reply(200, "text/html; charset=utf-8", page);
      default:
        return reply(404, "text/plain", "Not found");
    }
  });
  await new Promise<void>((resolve, reject) => server.once("error", reject).listen(port, "127.0.0.1", resolve));
  const bound = (server.address() as AddressInfo).port;
  return { url: `http://localhost:${bound}/`, frames: `http://meh-app.localhost:${bound}/`, leaks, close: () => server.close() };
}
