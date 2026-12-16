// Bundles the page into dist/conversation.html, one file that asks the network for nothing.
// The desktop app has a copy built in, so building the app doesn't need Node.

import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import esbuild from "esbuild";

const here = (path) => fileURLToPath(new URL(path, import.meta.url));

const FONTS = [
  ["Next", 400],
  ["Next", 600],
  ["Next", 700],
  ["Mono", 400],
  ["Mono", 600],
];

async function fonts() {
  const faces = FONTS.map(async ([family, weight]) => {
    const name = `atkinson-hyperlegible-${family.toLowerCase()}`;
    const file = await readFile(here(`node_modules/@fontsource/${name}/files/${name}-latin-${weight}-normal.woff2`));
    return `@font-face{font-family:"Atkinson Hyperlegible ${family}";font-weight:${weight};font-display:block;src:url(data:font/woff2;base64,${file.toString("base64")}) format("woff2")}`;
  });
  return (await Promise.all(faces)).join("");
}

export const IN_THE_APP = here("../../crates/meh-app/assets/conversation.html");

export async function bundle() {
  // Names stay as they are, so a stack says where something broke.
  const options = { bundle: true, minifySyntax: true, minifyWhitespace: true, write: false, legalComments: "none", target: ["chrome123", "safari17.5"] };
  const [script, style, face, template] = await Promise.all([
    esbuild.build({ ...options, entryPoints: [here("src/main.ts")], format: "iife" }),
    esbuild.build({ ...options, entryPoints: [here("src/style.css")] }),
    fonts(),
    readFile(here("src/index.html"), "utf8"),
  ]);
  const js = script.outputFiles[0].text.trim().replaceAll("</script", "<\\/script");
  const css = face + style.outputFiles[0].text.trim();
  const hash = (text) => `'sha256-${createHash("sha256").update(text).digest("base64")}'`;

  // Only this script and this style run. `meh-app` is where the host serves frames,
  // and on Windows and Android wry turns that scheme into http://meh-app.localhost.
  // Trusted Types make every way of turning a string into markup throw.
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
  return { html, js: js.length, css: css.length - face.length, fonts: face.length };
}

export async function build() {
  const page = await bundle();
  await mkdir(here("dist"), { recursive: true });
  await writeFile(here("dist/conversation.html"), page.html);
  await writeFile(IN_THE_APP, page.html);
  return page;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { html, js, css, fonts } = await build();
  const kb = (bytes) => `${(bytes / 1024).toFixed(1)} KB`;
  console.log(`dist/conversation.html ${kb(html.length)}, ${kb(gzipSync(html).length)} gzipped: script ${kb(js)}, style ${kb(css)}, fonts ${kb(fonts)}`);
  if (process.argv.includes("--serve")) {
    const { serve } = await import("./dev/server.ts");
    const { url } = await serve({ port: 4173 });
    console.log(`Open ${url}`);
  }
}
