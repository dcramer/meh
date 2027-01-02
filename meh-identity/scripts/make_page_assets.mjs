import { readFileSync, writeFileSync } from "node:fs";
import { headers } from "../../web/site/src/plates/headers.js";
import { engrave } from "../../web/site/src/plates/scenes.js";

const plate = (name) =>
  `<svg aria-hidden="true" viewBox="${headers[name].crop.join(" ")}"><g class="day">${engrave(name, false)}</g><g class="night">${engrave(name, true)}</g></svg>`;
const font = (path) => readFileSync(new URL(`../../web/site/node_modules/@fontsource/${path}-normal.woff2`, import.meta.url)).toString("base64");

const assets = {
  KEY_PLATE: plate("key"),
  SENTRY_PLATE: plate("sentry"),
  BESLEY: font("besley/files/besley-latin-800"),
  GEIST: font("geist-sans/files/geist-sans-latin-400"),
};
const lines = Object.entries(assets).map(([name, value]) => `export const ${name} = ${JSON.stringify(value)};\n`);
writeFileSync(new URL("../src/page_assets.ts", import.meta.url), lines.join(""));
