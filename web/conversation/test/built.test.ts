import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { SHOWN, VIEW, bundleShown, bundleView } from "../build.mjs";
import { ICONS } from "../src/frame/icons.ts";

const BUILD = fileURLToPath(new URL("../build.mjs", import.meta.url));
const EXTENSION_TYPES = fileURLToPath(new URL("../../../crates/meh-extensions/meh.d.ts", import.meta.url));
const MAX_VIEW_CODE_BYTES = 16 * 1024;

test("the page is the same wherever it's built from and to", async (context) => {
  const folder = await mkdtemp(join(tmpdir(), "meh-pages-"));
  context.after(() => rm(folder, { recursive: true }));
  const [one, two] = [join(folder, "one"), join(folder, "two/deeper")];
  execFileSync(process.execPath, [BUILD, one], { cwd: folder });
  execFileSync(process.execPath, [BUILD, two], { cwd: import.meta.dirname });
  for (const file of ["conversation.html", "conversation.map", "frame.html", "mermaid.html.gz", "mermaid.hash"]) assert.ok((await readFile(join(one, file))).equals(await readFile(join(two, file))), file);
});

test("it can be served to work on it", async (context) => {
  const serving = spawn(process.execPath, [BUILD, "--serve"], { stdio: ["ignore", "pipe", "pipe"] });
  context.after(() => serving.kill());
  let said = "";
  await new Promise<void>((done) => {
    for (const from of [serving.stdout, serving.stderr]) from.on("data", (more) => (said += more).includes("Open http://localhost:") && done());
    serving.on("close", () => done());
  });
  assert.match(said, /Open http:\/\/localhost:|EADDRINUSE/);
});

test("what goes before a shown page is up to date", async () => {
  assert.ok((await readFile(SHOWN, "utf8")) === (await bundleShown()), "crates/meh-pages/shown.html is out of date. mise types writes it");
});

test("what goes before a page of an extension is up to date", async () => {
  assert.ok((await readFile(VIEW, "utf8")) === (await bundleView()), "crates/meh-pages/view.html is out of date. mise types writes it");
});

test("what goes before a page of an extension stays small", async () => {
  const view = (await readFile(VIEW, "utf8")).replaceAll(/@font-face\{[^}]*\}/g, "");
  const code = Object.values(ICONS).reduce((text, drawing) => text.replace(drawing, ""), view);
  const size = Buffer.byteLength(code);
  assert.ok(size <= MAX_VIEW_CODE_BYTES, `crates/meh-pages/view.html without fonts and icons is ${size} bytes (max ${MAX_VIEW_CODE_BYTES})`);
});

test("IconName in meh.d.ts matches the bundled extension icons", async () => {
  const types = await readFile(EXTENSION_TYPES, "utf8");
  const block = types.match(/export type IconName =([\s\S]*?);/)?.[1];
  assert.ok(block, "IconName missing from crates/meh-extensions/meh.d.ts");
  const inTypes = [...block.matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  assert.deepEqual(inTypes, Object.keys(ICONS));
});
