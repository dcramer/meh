// The docs list every command and every tool that agents get, and link to the code. This
// says so when one is added, renamed or removed and the page isn't.

import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const page = (name) => read(`content/docs/docs/${name}.mdx`);
const cli = read("../../../crates/mehd/src/cli.rs");
const tools = read("../../../crates/mehd/src/tools.rs");

/** The names in one of clap's enums, as you type them, without the hidden ones. */
function commands(name) {
  const body = cli.split(`pub enum ${name} {\n`)[1].split("\n}\n")[0];
  const found = [];
  let hidden = false;
  for (const line of body.split("\n")) {
    if (line === "    #[command(hide = true)]") hidden = true;
    const variant = line.match(/^    ([A-Z]\w*)/)?.[1];
    if (!variant) continue;
    if (!hidden) found.push(variant.toLowerCase());
    hidden = false;
  }
  return found;
}

const inThreads = [
  ...commands("Thread").map((name) => `thread ${name}`),
  ...commands("Pr").map((name) => `pr ${name}`),
];
const all = [...commands("Command").filter((name) => name !== "thread" && name !== "pr"), ...inThreads];

test("every command is on its page", () => {
  assert.ok(all.length > 15, `only found ${all}`);
  const text = page("command");
  const missing = all.filter((name) => !new RegExp(`meh ${name}\\b`).test(text));
  assert.deepEqual(missing, []);
});

test("the pages only have commands that exist", () => {
  const text = page("command") + page("agent-tools");
  const said = [...text.matchAll(/(?:^|`)meh ((?:thread |pr )?[a-z]+)/gm)].map((match) => match[1]);
  assert.deepEqual(said.filter((name) => !all.includes(name)), []);
});

test("agents' tools are the ones on their page", () => {
  const real = [...tools.matchAll(/\btool\(\n\s+"(\w+)"/g)].map((match) => match[1]);
  const listed = [...page("agent-tools").matchAll(/^\| `(\w+)` \|/gm)].map((match) => match[1]);
  assert.ok(real.length > 10, `only found ${real}`);
  assert.deepEqual(listed.toSorted(), real.toSorted());
});

test("the code that pages link to is there", () => {
  const pages = readdirSync(new URL("content/docs/docs/", import.meta.url));
  const linked = pages.flatMap((name) => {
    const text = read(`content/docs/docs/${name}`);
    const listed = [...text.matchAll(/<Source files=\{(\[.*?\])\} \/>/g)].flatMap((found) => JSON.parse(found[1]));
    const written = [...text.matchAll(/github\.com\/dcramer\/meh\/(?:blob|tree)\/main\/([^)\s]+)/g)].map((found) => found[1]);
    return [...listed, ...written];
  });
  assert.ok(linked.length > 20, `only found ${linked}`);
  assert.deepEqual(linked.filter((path) => !existsSync(new URL(`../../../${path}`, import.meta.url))), []);
});
