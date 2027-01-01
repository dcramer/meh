import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";
import esbuild from "esbuild";
import { bundleShown } from "../build.mjs";
import { isPage } from "../src/items.ts";
import { framePolicy } from "../src/frame-policy.ts";
import type { Hosts } from "../src/proto.ts";
import { type Scene, blobs, scenes } from "./scenes.ts";

const TIMING = `<script>
  window.timed = { script: 0, layout: 0 };
  let inLayout = false;
  const time = (run) => function (...args) { const start = performance.now(); try { return run.apply(this, args) } finally { timed.script += performance.now() - start } };
  const lay = (run) => function (...args) {
    if (inLayout) return run.apply(this, args);
    inLayout = true;
    const start = performance.now();
    try { return run.apply(this, args) } finally { inLayout = false; timed.layout += performance.now() - start }
  };
  for (const name of ["requestAnimationFrame", "setTimeout"]) { const real = window[name]; window[name] = (run, ...rest) => real.call(window, time(run), ...rest) }
  window.ResizeObserver = class extends ResizeObserver { constructor(run) { super(time(run)) } };
  const listen = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (type, run, options) { return listen.call(this, type, type === "scroll" ? time(run) : run, options) };
  Element.prototype.getBoundingClientRect = lay(Element.prototype.getBoundingClientRect);
  for (const [of, names] of [[Element.prototype, ["clientWidth", "clientHeight", "scrollHeight", "scrollTop"]], [HTMLElement.prototype, ["offsetHeight"]]]) {
    for (const name of names) { const { get, set } = Object.getOwnPropertyDescriptor(of, name); Object.defineProperty(of, name, { configurable: true, get: lay(get), ...(set && { set: lay(set) }) }) }
  }
</script>`;

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

function makeDemoWav(seconds = 3, sampleRate = 8000): Buffer {
  const numSamples = seconds * sampleRate;
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + numSamples, 4);
  header.write("WAVE", 8);
  header.write("fmt ", 12);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(sampleRate, 24);
  header.writeUInt32LE(sampleRate, 28);
  header.writeUInt16LE(1, 32);
  header.writeUInt16LE(8, 34);
  header.write("data", 36);
  header.writeUInt32LE(numSamples, 40);
  const pcm = Buffer.alloc(numSamples, 128);
  return Buffer.concat([header, pcm]);
}

const DEMO_WAV = makeDemoWav(3);

export async function serve({ port = 0 } = {}) {
  const page = await readFile(here("../dist/conversation.html"), "utf8");
  const [beforeShown, viewer, mermaidGz, mermaidHash] = await Promise.all([
    bundleShown(),
    readFile(here("../dist/model.html"), "utf8"),
    readFile(here("../dist/mermaid.html.gz")),
    readFile(here("../dist/mermaid.hash"), "utf8"),
  ]);
  const mermaidViewer = gunzipSync(mermaidGz).toString("utf8");
  const mermaidPolicy = [
    "default-src 'none'",
    `script-src ${mermaidHash.trim()}`,
    "style-src 'unsafe-inline'",
    "img-src data: blob:",
    "media-src 'none'",
    "font-src data:",
    "connect-src 'none'",
    "frame-src 'none'",
    "form-action 'none'",
    "base-uri 'none'",
    "sandbox allow-scripts",
  ].join("; ");
  const guide = await readFile(here("../../site/src/content/docs/docs/extensions/building.mdx"), "utf8");
  const fromTheGuide = guide.split("```html\n").find((it) => it.startsWith("<!doctype html>"))!.split("```")[0]!;
  const host = await esbuild.build({ entryPoints: [here("host.ts")], bundle: true, write: false, format: "esm" });
  const bench = await esbuild.build({ entryPoints: [here("bench.ts")], bundle: true, write: false, format: "esm" });
  let told: (measured: string) => void;
  const measured = new Promise<string>((resolve) => (told = resolve));
  const threads = new Map(Object.values(scenes(Date.now())).map((scene) => [scene.thread, scene]));
  const left = await readFile(here("../../../crates/meh-client/src/addresses/left.html"), "utf8");
  const frame = await readFile(here("../dist/frame.html"), "utf8");
  const spent = new Set<string>();
  const documents = new Map<string, { policy: string; html: string }>();
  const leaks: string[] = [];

  const server = createServer((request, response) => {
    const reply = (status: number, type: string, body: string | Buffer, headers = {}) => {
      response.writeHead(status, { "content-type": type, "cache-control": "no-store", ...headers });
      response.end(body);
    };
    const replyMedia = (type: string, body: Buffer, extraHeaders = {}) => {
      const rangeHeader = typeof request.headers.range === "string" ? request.headers.range : "";
      const match = /^bytes=(\d*)-(\d*)$/.exec(rangeHeader.trim());
      if (match && body.length > 0) {
        const [, rawStart, rawEnd] = match;
        let start = rawStart ? Number(rawStart) : 0;
        let end = rawEnd ? Number(rawEnd) : body.length - 1;
        if (!rawStart && rawEnd) {
          start = Math.max(0, body.length - Number(rawEnd));
          end = body.length - 1;
        }
        end = Math.min(end, body.length - 1);
        if (start >= body.length || start > end) {
          return reply(416, "text/plain", "Range Not Satisfiable", { "content-range": `bytes */${body.length}` });
        }
        const slice = body.subarray(start, end + 1);
        return reply(206, type, slice, {
          "accept-ranges": "bytes",
          "content-range": `bytes ${start}-${end}/${body.length}`,
          "content-length": String(slice.length),
          ...extraHeaders,
        });
      }
      return reply(200, type, body, { "accept-ranges": "bytes", "content-length": String(body.length), ...extraHeaders });
    };
    const framed = (html: string, hosts: Hosts = { asks: [], loads: [] }) =>
      reply(200, "text/html; charset=utf-8", html, { "content-security-policy": framePolicy(hosts), "x-content-type-options": "nosniff" });
    const url = new URL(request.url!, "http://localhost");
    if (url.pathname === "/leak") {
      leaks.push(url.search);
      return reply(200, "text/html", "leaked", { "access-control-allow-origin": "*" });
    }
    if (request.headers.host?.startsWith("meh-app.localhost")) {
      if (url.pathname === "/guide") return framed(fromTheGuide);
      if (url.pathname.startsWith("/view/")) {
        const { policy, html } = documents.get(url.pathname) ?? { policy: "default-src 'none'; script-src 'unsafe-inline'; sandbox allow-scripts", html: left };
        documents.delete(url.pathname);
        return reply(200, "text/html; charset=utf-8", html, { "content-security-policy": policy, "x-content-type-options": "nosniff" });
      }
      if (!url.search || spent.has(url.href)) return framed(left);
      spent.add(url.href);
      if (url.pathname === "/model") return framed(viewer);
      if (url.pathname === "/mermaid") {
        return reply(200, "text/html; charset=utf-8", mermaidViewer, {
          "content-security-policy": mermaidPolicy,
          "x-content-type-options": "nosniff",
        });
      }
      const [, thread, seq, index] = url.pathname.split("/");
      const event = threads.get(thread!)?.events[Number(seq) - 1];
      const blocks = event && "content" in event ? event.content : event?.kind === "step" ? event.result : [];
      const block = blocks?.[Number(index)];
      const html = block?.type === "app" ? block.html : block && isPage(block) ? block.data : null;
      if (!html || !("text" in html)) return reply(404, "text/plain", "No such frame");
      return framed(block?.type === "resource" ? beforeShown + html.text : html.text, (block?.type === "app" && block.hosts) || undefined);
    }
    if (url.pathname.startsWith("/video/")) {
      const parts = url.pathname.split("/").slice(1);
      const id = decodeURIComponent(parts[3] ?? "");
      const part = parts.slice(4).join("/");
      if (id.startsWith("cleared-")) return reply(410, "text/plain", "Cleared");
      if (part === "info.json") {
        return reply(
          200,
          "application/json",
          JSON.stringify({
            mode: "hls",
            duration: 30,
            width: 1920,
            height: 1080,
            has_audio: true,
            segment_duration: 4,
            segments: 8,
            variants: [
              { id: "360p", label: "360p", width: 640, height: 360, bandwidth: 896_000, codecs: "avc1.4d401e,mp4a.40.2" },
              { id: "480p", label: "480p", width: 854, height: 480, bandwidth: 1_628_000, codecs: "avc1.4d401f,mp4a.40.2" },
              { id: "720p", label: "720p", width: 1280, height: 720, bandwidth: 3_328_000, codecs: "avc1.64001f,mp4a.40.2" },
              { id: "source", label: "1080p", width: 1920, height: 1080, bandwidth: 6_128_000, codecs: "avc1.64002a,mp4a.40.2" },
            ],
            size: 32_000_000,
            mime: "video/mp4",
          }),
        );
      }
      if (part === "poster.jpg") {
        return void readFile(here("pawn.png")).then((body) => reply(200, "image/png", body));
      }
      return reply(404, "text/plain", "No such video part");
    }
    if (url.pathname.startsWith("/file/")) {
      const encoded = url.pathname.split("/").slice(3).join("/");
      const path = decodeURIComponent(encoded);
      const name = path.split("/").pop() ?? "";
      const stem = name.replace(/\.[^.]+$/, "");
      const sec = { "x-content-type-options": "nosniff", "content-security-policy": "sandbox; default-src 'none'" };
      if (name === "voice-note.wav" || name === "theme_song.wav") {
        return replyMedia("audio/wav", DEMO_WAV, sec);
      }
      const blob = blobs[name] ?? blobs[stem] ?? blobs[path];
      return blob
        ? replyMedia(blob.mime, blob.isBase64 ? Buffer.from(blob.body, "base64") : Buffer.from(blob.body), sec)
        : reply(404, "text/plain", "No such file");
    }
    if (url.pathname.startsWith("/icon/")) {
      const sum = decodeURIComponent(url.pathname.slice("/icon/".length));
      if (!sum || sum.includes("/") || sum.startsWith("missing-")) return reply(404, "text/plain", "No such icon");
      return void readFile(here("pawn.png")).then((body) =>
        reply(200, "image/png", body, { "x-content-type-options": "nosniff", "content-security-policy": "sandbox; default-src 'none'" }),
      );
    }
    if (/^\/(?:blob|preview|light)\//.test(url.pathname)) {
      const isPreview = url.pathname.startsWith("/preview/");
      const id = decodeURIComponent(url.pathname.split("/")[3]!);
      if (id.startsWith("cleared-")) return reply(410, "text/plain", "Cleared");
      if (isPreview && id.startsWith("plain-")) return reply(422, "text/plain", "No preview");
      const sec = { "x-content-type-options": "nosniff", "content-security-policy": "sandbox; default-src 'none'" };
      if (!isPreview && id.startsWith("audio-demo")) {
        return replyMedia("audio/wav", DEMO_WAV, sec);
      }
      const blob = blobs[id];
      if (isPreview && blob?.preview) return void readFile(here(blob.preview)).then((body) => reply(200, "image/png", body));
      return blob
        ? replyMedia(blob.mime, blob.isBase64 ? Buffer.from(blob.body, "base64") : Buffer.from(blob.body), sec)
        : reply(404, "text/plain", "No such blob");
    }
    switch (url.pathname) {
      case "/":
        return readFile(here("index.html")).then((body) => reply(200, "text/html; charset=utf-8", body));
      case "/host.js":
        return reply(200, "text/javascript", host.outputFiles[0]!.text);
      case "/conversation.html":
        return reply(200, "text/html; charset=utf-8", page);
      case "/frame.html":
        return reply(200, "text/html; charset=utf-8", frame);
      case "/bench":
        return reply(200, "text/html; charset=utf-8", `<!doctype html><title>Benchmark</title><style>body{margin:0}iframe{width:1000px;height:800px;border:0}</style><iframe id="page" src="/bench-page.html"></iframe><script type="module" src="/bench.js"></script>`);
      case "/bench.js":
        return reply(200, "text/javascript", bench.outputFiles[0]!.text);
      case "/bench-page.html":
        return reply(200, "text/html; charset=utf-8", page.replace(/<meta http-equiv="Content-Security-Policy"[^>]*>/, () => TIMING));
      case "/measured": {
        const parts: Buffer[] = [];
        request.on("data", (part) => parts.push(part));
        request.on("end", () => (told(Buffer.concat(parts).toString()), reply(200, "text/plain", "")));
        return;
      }
      default:
        return reply(404, "text/plain", "Not found");
    }
  });
  await new Promise<void>((resolve, reject) => server.once("error", reject).listen(port, "127.0.0.1", resolve));
  const bound = (server.address() as AddressInfo).port;
  return { url: `http://localhost:${bound}/`, frames: `http://meh-app.localhost:${bound}/`, leaks, measured, shows: (scene: Scene) => threads.set(scene.thread, scene), documents, close: () => server.close() };
}
