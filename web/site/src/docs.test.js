import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { colours } from "./drawings/colours.js";
import { scenes } from "./plates/scenes.js";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const page = (name) => read(`content/docs/docs/${name}.mdx`);
const cli = read("../../../crates/mehd/src/cli/commands.rs");
const tools = read("../../../crates/mehd/src/tools/definitions.rs");

function commands(name) {
  const body = cli.split(`pub enum ${name} {\n`)[1].split("\n}\n")[0];
  const found = [];
  let attributes = "";
  for (const line of body.split("\n")) {
    const variant = line.match(/^    ([A-Z]\w*)/)?.[1];
    if (!variant) {
      attributes += line;
      continue;
    }
    if (!attributes.includes("hide = true")) found.push(variant.toLowerCase());
    attributes = "";
  }
  return found;
}

const nouns = { thread: "Thread", project: "List", profile: "List", connector: "List", device: "Device", setup: "Setup" };
const alone = commands("Command").filter((name) => !(name in nouns));
const all = [
  ...alone,
  ...Object.entries(nouns).flatMap(([noun, verbs]) => commands(verbs).map((verb) => `${noun} ${verb}`)),
];
const defined = [...tools.matchAll(/^        name: "(\w+)",$/gm)].map(([, name]) => name);

test("every command is on its page", () => {
  assert.ok(all.length > 25, `only found ${all}`);
  const text = page("command");
  const isNamed = (name) => {
    const [noun, verb] = name.split(" ");
    return text.includes(verb === "list" ? `\`meh ${noun}\`` : `meh ${name}`);
  };
  assert.deepEqual(all.filter((name) => !isNamed(name)), []);
});

test("the pages only have commands that exist", () => {
  const known = new Set([...all, ...Object.keys(nouns)]);
  const signatures = "api.mdx";
  const pages = readdirSync(new URL("content/docs/docs/", import.meta.url)).filter((name) => name !== signatures);
  const quoted = pages.flatMap((name) => read(`content/docs/docs/${name}`).match(/`meh [a-z]+[^`]*`/g) ?? []);
  const typed = page("command").match(/^meh [a-z]+.*$/gm);
  const said = [...quoted, ...typed].map((text) => {
    const [, first, second] = text.match(/meh ([a-z]+)(?: ([a-z]+)\b)?/);
    return first in nouns && second ? `${first} ${second}` : first;
  });
  assert.ok(said.length > 40, `only found ${said}`);
  assert.deepEqual(said.filter((name) => !known.has(name)), []);
});

test("agents' tools are the ones on their page", () => {
  const listed = [...page("agent-tools").matchAll(/^\| `(\w+)` \|/gm)].map(([, name]) => name);
  assert.ok(defined.length > 10, `only found ${defined}`);
  assert.deepEqual(listed.toSorted(), defined.toSorted());
});

test("the code that pages link to is there", () => {
  const pages = readdirSync(new URL("content/docs/docs/", import.meta.url));
  const linked = pages.flatMap((name) =>
    [...read(`content/docs/docs/${name}`).matchAll(/github\.com\/dcramer\/meh\/(?:blob|tree)\/main\/([^)\s]+)/g)].map(([, path]) => path),
  );
  assert.ok(linked.length > 5, `only found ${linked}`);
  assert.deepEqual(linked.filter((path) => !existsSync(new URL(`../../../${path}`, import.meta.url))), []);
});

test("the roadmap has every page that says it isn't finished, and no other", () => {
  const unfinished = readdirSync(new URL("content/docs/docs/", import.meta.url))
    .filter((name) => read(`content/docs/docs/${name}`).includes("<Status "))
    .map((name) => name.replace(".mdx", ""))
    .filter((name) => name !== "security");
  const planned = [...page("roadmap").matchAll(/\]\(\/docs\/([a-z-]+)\//g)].map(([, name]) => name);
  assert.ok(planned.length > 5, `only found ${planned}`);
  assert.deepEqual(planned.toSorted(), unfinished.toSorted());
});

test("the colours in the docs are the app's", () => {
  const [, dark, light] = read("../../../crates/meh-app/src/look.rs").split(/const (?:DARK|LIGHT): Look = Look \{/);
  const of = (look, token) => `#${look.match(new RegExp(`\\b${token}: hex\\(0x([0-9a-f]{6})\\)`))[1]}`;
  for (const colour of colours) {
    assert.deepEqual([colour.dark, colour.light], [of(dark, colour.token), of(light, colour.token)], colour.name);
  }
});

test("every page has a plate, and no two share one", () => {
  const pages = readdirSync(new URL("content/docs/docs/", import.meta.url));
  const drawn = pages.map((name) => [name, [...read(`content/docs/docs/${name}`).matchAll(/<Plate\s+name="(\w+)"/g)].map(([, plate]) => plate)]);
  assert.deepEqual(drawn.filter(([, plates]) => plates.length === 0), []);
  assert.deepEqual(drawn.flatMap(([, plates]) => plates).toSorted(), Object.keys(scenes).toSorted());
});

test("the splash page links to the pages the App Store asks for", () => {
  const footer = read("pages/index.astro").match(/<footer>.*<\/footer>/)[0];
  const linked = [...footer.matchAll(/href="\/([a-z]+)\/"/g)].map(([, name]) => name);
  assert.deepEqual(linked, ["privacy", "terms", "support"]);
  assert.deepEqual(linked.filter((name) => !existsSync(new URL(`content/docs/${name}.mdx`, import.meta.url))), []);
  for (const name of ["privacy", "support"]) assert.match(read(`content/docs/${name}.mdx`), /mailto:support@meh\.tools/, name);
});
