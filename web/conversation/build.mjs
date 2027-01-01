import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { gzipSync } from "node:zlib";
import esbuild from "esbuild";

const here = (path) => fileURLToPath(new URL(path, import.meta.url));

const FONTS = [
  ["Geist", "geist-sans", 400],
  ["Geist", "geist-sans", 600],
  ["Geist Mono", "geist-mono", 400],
  ["Geist Mono", "geist-mono", 600],
];

async function fonts(wanted = FONTS) {
  const faces = wanted.map(async ([family, name, weight]) => {
    const file = await readFile(here(`node_modules/@fontsource/${name}/files/${name}-latin-${weight}-normal.woff2`));
    return `@font-face{font-family:"${family}";font-weight:${weight};font-display:block;src:url(data:font/woff2;base64,${file.toString("base64")}) format("woff2")}`;
  });
  return (await Promise.all(faces)).join("");
}

export const SHOWN = here("../../crates/meh-pages/shown.html");
export const VIEW = here("../../crates/meh-pages/view.html");

const OPTIONS = { bundle: true, minifySyntax: true, minifyWhitespace: true, write: false, legalComments: "none", target: ["chrome123", "safari17.5"] };

const inScript = (js) => js.trim().replaceAll("</script", "<\\/script");

export async function bundleShown() {
  const [script, style, face] = await Promise.all([
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/embed/guest.ts")], format: "iife" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/embed/guest.css")] }),
    fonts(),
  ]);
  return `<!doctype html><style>${face}${style.outputFiles[0].text.trim()}</style><script>${inScript(script.outputFiles[0].text)}</script>\n`;
}

export async function bundleView() {
  const [script, style, face] = await Promise.all([
    esbuild.build({ ...OPTIONS, minify: true, entryPoints: [here("src/frame/bridge.ts")], format: "iife" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/frame/page.css")] }),
    fonts(),
  ]);
  return `<style>${face}${style.outputFiles[0].text.trim()}</style><script>${inScript(script.outputFiles[0].text)}</script>\n`;
}

async function bundleModel() {
  const [script, style] = await Promise.all([
    esbuild.build({ ...OPTIONS, minify: true, entryPoints: [here("src/model/page.ts")], format: "iife" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/model/page.css")] }),
  ]);
  return `<!doctype html><title>Model</title><style>${style.outputFiles[0].text.trim()}</style><script>${inScript(script.outputFiles[0].text)}</script>`;
}

async function bundleMermaid() {
  const [script, face] = await Promise.all([
    esbuild.build({ ...OPTIONS, minify: true, entryPoints: [here("src/mermaid/page.ts")], format: "iife" }),
    fonts([["Shantell Sans", "shantell-sans", 500]]),
  ]);
  const js = inScript(script.outputFiles[0].text);
  const html = `<!doctype html><title>Mermaid</title><style>${face}</style><script>${js}</script>`;
  return { html, gz: gzipSync(html, { level: 9 }), scriptHash: hash(js) };
}

const hash = (text) => `'sha256-${createHash("sha256").update(text).digest("base64")}'`;
const FRAMES = "frame-src meh-app: http://meh-app.localhost:* https://meh-artifact.invalid";

async function filled(parts) {
  const template = await readFile(here("src/index.html"), "utf8");
  return template.replace(/%[A-Z]+%/g, (name) => parts[name]);
}

async function bundleFrame() {
  const [script, style] = await Promise.all([
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/frame/host.ts")], format: "iife" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/frame/host.css")] }),
  ]);
  const [js, css] = [inScript(script.outputFiles[0].text), style.outputFiles[0].text.trim()];
  const policy = ["default-src 'none'", `script-src ${hash(js)}`, `style-src ${hash(css)}`, "img-src data:", FRAMES, "form-action 'none'", "base-uri 'none'", "require-trusted-types-for 'script'", "trusted-types 'none'"].join("; ");
  return filled({ "%POLICY%": policy, "%STYLE%": css, "%SCRIPT%": js });
}

const linesIn = (text) => text.split("\n").length - 1;

async function bundle() {
  const [script, style, face] = await Promise.all([
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/main.ts")], format: "iife", outfile: here("page.js"), sourcemap: "external", sourcesContent: false, sourceRoot: "web/conversation/" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/style.css")] }),
    fonts(),
  ]);
  const [map, { text }] = script.outputFiles;
  const js = inScript(text);
  const css = face + style.outputFiles[0].text.trim();

  const policy = [
    "default-src 'none'",
    `script-src ${hash(js)}`,
    `style-src ${hash(css)}`,
    "font-src data:",
    "img-src 'self' data:",
    "media-src 'self' data: blob:",
    "connect-src 'self'",
    FRAMES,
    "form-action 'none'",
    "base-uri 'none'",
    "require-trusted-types-for 'script'",
    "trusted-types 'none'",
  ].join("; ");

  const html = await filled({ "%POLICY%": policy, "%STYLE%": css, "%SCRIPT%": js });
  const before = html.slice(0, html.indexOf(js));
  const offset = { line: linesIn(before), column: before.length - before.lastIndexOf("\n") - 1 };
  const sources = JSON.stringify({ version: 3, sections: [{ offset, map: JSON.parse(map.text) }] });
  return { html, sources, js: js.length, css: css.length - face.length, fonts: face.length };
}

async function build(folder) {
  const [page, model, mermaid, frame] = await Promise.all([bundle(), bundleModel(), bundleMermaid(), bundleFrame()]);
  await mkdir(folder, { recursive: true });
  await writeFile(join(folder, "model.html"), model);
  await writeFile(join(folder, "mermaid.html.gz"), mermaid.gz);
  await writeFile(join(folder, "mermaid.hash"), mermaid.scriptHash);
  await writeFile(join(folder, "frame.html"), frame);
  await writeFile(join(folder, "conversation.html"), page.html);
  await writeFile(join(folder, "conversation.map"), page.sources);
  return { ...page, model: model.length, mermaid: mermaid.html.length, mermaidGz: mermaid.gz.length };
}

const isRun = process.argv[1] === fileURLToPath(import.meta.url);
const { values, positionals } = isRun
  ? parseArgs({ options: { serve: { type: "boolean" }, shown: { type: "boolean" } }, allowPositionals: true })
  : { values: {}, positionals: [] };

if (values.shown) {
  await Promise.all([writeFile(SHOWN, await bundleShown()), writeFile(VIEW, await bundleView())]);
} else if (isRun) {
  const { html, js, css, fonts, model, mermaid, mermaidGz } = await build(positionals[0] ?? here("dist"));
  const kb = (bytes) => `${(bytes / 1024).toFixed(1)} KB`;
  console.log(`conversation.html ${kb(html.length)}, ${kb(gzipSync(html).length)} gzipped: script ${kb(js)}, style ${kb(css)}, fonts ${kb(fonts)}. model.html ${kb(model)}. mermaid.html ${kb(mermaid)}, ${kb(mermaidGz)} gzipped`);
  if (values.serve) {
    import("./dev/server.ts")
      .then(({ serve }) => serve({ port: 4173 }))
      .then(({ url }) => console.log(`Open ${url}`));
  }
}
