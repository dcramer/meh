import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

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

const nouns = { thread: "Thread", project: "List", profile: "List", connector: "Connector", computer: "Computer", setup: "Setup" };
const alone = commands("Command").filter((name) => !(name in nouns));
const outside = [
  ...alone,
  ...Object.entries(nouns).flatMap(([noun, verbs]) => commands(verbs).map((verb) => `${noun} ${verb}`)),
];
const defined = [...tools.matchAll(/\bname: "(\w+)",\n\s+command: &\[(.+?)\]/g)].map(([, name, words]) => ({
  name,
  command: [...words.matchAll(/"([\w-]+)"/g)].map((word) => word[1]).join(" "),
}));
const inThreads = defined.map((tool) => tool.command);

test("every command is on its page", () => {
  assert.ok(outside.length > 25, `only found ${outside}`);
  assert.ok(inThreads.length > 10, `only found ${inThreads}`);
  const text = page("command");
  const isNamed = (name) => {
    const [noun, verb] = name.split(" ");
    return text.includes(verb === "list" ? `\`meh ${noun}\`` : `meh ${name}`);
  };
  assert.deepEqual([...outside, ...inThreads].filter((name) => !isNamed(name)), []);
});

test("the pages only have commands that exist", () => {
  const known = new Set([...outside, ...inThreads, ...Object.keys(nouns), "pr"]);
  const text = page("command") + page("agent-tools");
  const said = [...text.matchAll(/(?:^|`)meh ([a-z]+)(?: ([a-z]+)\b)?/gm)].map(([, first, second]) => {
    const isNoun = first in nouns || first === "pr";
    return isNoun && second ? `${first} ${second}` : first;
  });
  assert.ok(said.length > 40, `only found ${said}`);
  assert.deepEqual(said.filter((name) => !known.has(name)), []);
});

test("agents' tools are the ones on their page, with their commands", () => {
  const listed = [...page("agent-tools").matchAll(/^\| `(\w+)` \| `meh ([a-z ]+)` \|/gm)];
  const rows = listed.map(([, name, command]) => `${name}: ${command}`);
  const real = defined.map(({ name, command }) => `${name}: ${command}`);
  assert.ok(real.length > 10, `only found ${real}`);
  assert.deepEqual(rows.toSorted(), real.toSorted());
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
