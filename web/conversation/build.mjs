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

async function fonts() {
  const faces = FONTS.map(async ([family, name, weight]) => {
    const file = await readFile(here(`node_modules/@fontsource/${name}/files/${name}-latin-${weight}-normal.woff2`));
    return `@font-face{font-family:"${family}";font-weight:${weight};font-display:block;src:url(data:font/woff2;base64,${file.toString("base64")}) format("woff2")}`;
  });
  return (await Promise.all(faces)).join("");
}

export const SHOWN = here("../../crates/meh-pages/shown.html");

const OPTIONS = { bundle: true, minifySyntax: true, minifyWhitespace: true, write: false, legalComments: "none", target: ["chrome123", "safari17.5"] };

const inScript = (js) => js.trim().replaceAll("</script", "<\\/script");

export async function bundleShown() {
  const [script, style, face] = await Promise.all([
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/shown/page.ts")], format: "iife" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/shown/page.css")] }),
    fonts(),
  ]);
  return `<!doctype html><style>${face}${style.outputFiles[0].text.trim()}</style><script>${inScript(script.outputFiles[0].text)}</script>\n`;
}

export async function bundleModel() {
  const [script, style] = await Promise.all([
    esbuild.build({ ...OPTIONS, minify: true, entryPoints: [here("src/model/page.ts")], format: "iife" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/model/page.css")] }),
  ]);
  return `<!doctype html><title>Model</title><style>${style.outputFiles[0].text.trim()}</style><script>${inScript(script.outputFiles[0].text)}</script><script id="model" type="text/plain">`;
}

const linesIn = (text) => text.split("\n").length - 1;

async function bundle() {
  const [script, style, face, template] = await Promise.all([
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/main.ts")], format: "iife", outfile: here("page.js"), sourcemap: "external", sourcesContent: false, sourceRoot: "web/conversation/" }),
    esbuild.build({ ...OPTIONS, entryPoints: [here("src/style.css")] }),
    fonts(),
    readFile(here("src/index.html"), "utf8"),
  ]);
  const [map, { text }] = script.outputFiles;
  const js = inScript(text);
  const css = face + style.outputFiles[0].text.trim();
  const hash = (text) => `'sha256-${createHash("sha256").update(text).digest("base64")}'`;

  const policy = [
    "default-src 'none'",
    `script-src ${hash(js)}`,
    `style-src ${hash(css)}`,
    "font-src data:",
    "img-src 'self' data:",
    "media-src 'self' data:",
    "connect-src 'self'",
    "frame-src meh-app: http://meh-app.localhost:*",
    "form-action 'none'",
    "base-uri 'none'",
    "require-trusted-types-for 'script'",
    "trusted-types 'none'",
  ].join("; ");

  const parts = { "%POLICY%": policy, "%STYLE%": css, "%SCRIPT%": js };
  const html = template.replace(/%[A-Z]+%/g, (name) => parts[name]);
  const before = html.slice(0, html.indexOf(js));
  const offset = { line: linesIn(before), column: before.length - before.lastIndexOf("\n") - 1 };
  const sources = JSON.stringify({ version: 3, sections: [{ offset, map: JSON.parse(map.text) }] });
  return { html, sources, js: js.length, css: css.length - face.length, fonts: face.length };
}

async function build(folder) {
  const [page, model] = await Promise.all([bundle(), bundleModel()]);
  await mkdir(folder, { recursive: true });
  await writeFile(join(folder, "model.html"), model);
  await writeFile(join(folder, "conversation.html"), page.html);
  await writeFile(join(folder, "conversation.map"), page.sources);
  return { ...page, model: model.length };
}

const isRun = process.argv[1] === fileURLToPath(import.meta.url);
const { values, positionals } = isRun
  ? parseArgs({ options: { serve: { type: "boolean" }, shown: { type: "boolean" } }, allowPositionals: true })
  : { values: {}, positionals: [] };

if (values.shown) {
  await writeFile(SHOWN, await bundleShown());
} else if (isRun) {
  const { html, js, css, fonts, model } = await build(positionals[0] ?? here("dist"));
  const kb = (bytes) => `${(bytes / 1024).toFixed(1)} KB`;
  console.log(`conversation.html ${kb(html.length)}, ${kb(gzipSync(html).length)} gzipped: script ${kb(js)}, style ${kb(css)}, fonts ${kb(fonts)}. model.html ${kb(model)}`);
  if (values.serve) {
    const { serve } = await import("./dev/server.ts");
    const { url } = await serve({ port: 4173 });
    console.log(`Open ${url}`);
  }
}
