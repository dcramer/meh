import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { plain } from "./docs/plain.js";
import { scenes } from "./plates/scenes.js";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const page = (name) => read(`content/docs/docs/${name}.mdx`);
const pages = readdirSync(new URL("content/docs/docs/", import.meta.url), { recursive: true }).filter((name) => name.endsWith(".mdx"));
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

const nouns = { device: "Device", setup: "Setup" };
const alone = commands("Command").filter((name) => !(name in nouns));
const all = [
  ...alone,
  ...Object.entries(nouns).flatMap(([noun, verbs]) => commands(verbs).map((verb) => `${noun} ${verb}`)),
];
const defined = [...tools.matchAll(/^        name: "(\w+)",$/gm)].map(([, name]) => name);

test("every command is on its page", () => {
  assert.ok(all.length > 15, `only found ${all}`);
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
  const quoted = pages.filter((name) => name !== signatures).flatMap((name) => read(`content/docs/docs/${name}`).match(/`meh [a-z]+[^`]*`/g) ?? []);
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
  const linked = pages.flatMap((name) =>
    [...read(`content/docs/docs/${name}`).matchAll(/github\.com\/dcramer\/meh\/(?:blob|tree)\/main\/([^)'\s]+)/g)].map(([, path]) => path),
  );
  assert.ok(linked.length > 5, `only found ${linked}`);
  assert.deepEqual(linked.filter((path) => !existsSync(new URL(`../../../${path}`, import.meta.url))), []);
});

test("the roadmap has every page that says it isn't finished, and no other", () => {
  const unfinished = pages
    .filter((name) => read(`content/docs/docs/${name}`).includes("<Status "))
    .map((name) => name.replace(/(\/index)?\.mdx$/, ""))
    .filter((name) => name !== "security");
  const planned = [...page("roadmap").matchAll(/\]\(\/docs\/([a-z-]+(?:\/[a-z-]+)*)\//g)].map(([, name]) => name);
  assert.ok(planned.length > 5, `only found ${planned}`);
  assert.deepEqual(planned.toSorted(), unfinished.toSorted());
});

test("every page has a plate, or the drawing of the whole, and no two share one", () => {
  const drawn = pages.map((name) => [name, [...read(`content/docs/docs/${name}`).matchAll(/<Plate\s+name="(\w+)"/g)].map(([, plate]) => plate)]);
  const whole = pages.filter((name) => read(`content/docs/docs/${name}`).includes("<Whole"));
  assert.deepEqual(whole, ["index.mdx"]);
  assert.deepEqual(drawn.filter(([name, plates]) => plates.length === 0 && !whole.includes(name)), []);
  assert.deepEqual(drawn.flatMap(([, plates]) => plates).toSorted(), Object.keys(scenes).toSorted());
});

test("the splash page links to the pages the App Store asks for", () => {
  const footer = read("pages/index.astro").match(/<footer>.*<\/footer>/)[0];
  const linked = [...footer.matchAll(/href="\/([a-z]+)\/"/g)].map(([, name]) => name);
  assert.deepEqual(linked, ["privacy", "terms", "support"]);
  assert.deepEqual(linked.filter((name) => !existsSync(new URL(`content/docs/${name}.mdx`, import.meta.url))), []);
  for (const name of ["privacy", "support"]) assert.match(read(`content/docs/${name}.mdx`), /mailto:support@meh\.tools/, name);
});

const once = {
  plugins: "",
  browser: "how-it-works one-for-each-thread what-to-look-out-for",
  "ios-simulator": "how-it-works you-dont-have-to-be-at-the-mac one-for-each-thread what-to-look-out-for",
  extensions: "views-and-programs adding-one live-screens updates making-one whats-next",
  "extensions/building": "files",
  "extension-spec":
    "the-folder pluginjson maints a-page the-thread scopes tools-for-agents a-server-at-an-address an-account a-command what-a-device-lacks cleaning-up while-youre-trying-it a-live-screen its-settings where-your-threads-are-sent what-it-draws boxes what-an-agent-is-sent limits when-somethings-wrong",
};

test("a link to where something once was still arrives", () => {
  const { redirects } = JSON.parse(read("../vercel.json"));
  const lost = Object.entries(once).flatMap(([was, places]) => {
    const to = redirects.find(({ source }) => source === `/docs/${was}{/}?`)?.destination ?? `/docs/${was}/`;
    const name = to.slice("/docs/".length, -1);
    const text = page(pages.includes(`${name}.mdx`) ? name : `${name}/index`);
    const slugs = [...text.matchAll(/^#+ (.+?)((?:<a id="[^"]+" \/>)*)$/gm)].flatMap(([, title, before]) => [title.toLowerCase().replace(/[^\w\s-]/g, "").replaceAll(" ", "-"), ...[...before.matchAll(/"([^"]+)"/g)].map(([, id]) => id)]);
    return places.split(" ").filter((place) => place && !slugs.includes(place)).map((place) => `${was}#${place}`);
  });
  assert.deepEqual(lost, []);
});

test("agents read the same page about building an extension, without its drawings", () => {
  const [, title, body] = page("extensions/building").match(/^---\ntitle: (.*)\n[\s\S]*?\n---\n([\s\S]*)$/);
  const text = plain({ title, description: "What it's about" }, body);
  const isCode = (_, at) => at % 2 === 1;
  const code = (of) => of.split(/^(```[\s\S]*?^```)$/m).filter(isCode);
  assert.deepEqual(code(text), code(body));
  const words = text.split(/^```[\s\S]*?^```$/m).join("");
  assert.doesNotMatch(words, /^<|^import |\]\(\//m);
  const said = [...body.matchAll(/ (?:text|say|caption)(?:: |=)"([^"<]+)"/g)].map(([, words_]) => words_);
  assert.ok(said.length > 30, `only found ${said}`);
  assert.deepEqual(said.filter((it) => !words.includes(it)), []);
});
