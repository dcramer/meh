import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { htmlToMarkdown, llmsTxt } from "./docs/markdown.js";
import { headers } from "./plates/headers.js";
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

test("every command and flag is on its page", () => {
  assert.ok(all.length > 15, `only found ${all}`);
  const metadata = JSON.parse(read("docs/commands.json"));
  const generated = metadata.commands.map((c) => c.name);
  assert.deepEqual(generated.toSorted(), all.toSorted());
  const text = page("command");
  const missing = generated.filter((name) => name !== "help" && !text.includes(`### \`meh ${name}\``));
  assert.deepEqual(missing, []);
  const md = read("../dist/docs/command.md");
  const missingFlags = metadata.commands.flatMap((c) => c.flags.map((f) => f.long)).filter((flag) => !md.includes(flag));
  assert.deepEqual(missingFlags, []);
});

test("the pages only have commands that exist", () => {
  const known = new Set([...all, ...Object.keys(nouns)]);
  const signatures = "api.mdx";
  const quoted = pages.filter((name) => name !== signatures).flatMap((name) => read(`content/docs/docs/${name}`).match(/`meh [a-z]+[^`]*`/g) ?? []);
  const said = quoted.map((text) => {
    const [, first, second] = text.match(/meh ([a-z]+)(?: ([a-z]+)\b)?/);
    return first in nouns && second ? `${first} ${second}` : first;
  });
  assert.ok(said.length > 40, `only found ${said}`);
  assert.deepEqual(said.filter((name) => !known.has(name)), []);
});

test("agents' tools are the ones on their page", () => {
  const metadata = JSON.parse(read("docs/tools.json"));
  const generated = metadata.tools.map((t) => t.name);
  assert.ok(defined.length > 10, `only found ${defined}`);
  assert.deepEqual(generated.toSorted(), defined.toSorted());
  const listed = [...page("agent-tools").matchAll(/^### `(\w+)`$/gm)].map(([, name]) => name);
  assert.deepEqual(listed.toSorted(), defined.toSorted());
  const built = new URL("../dist/docs/agent-tools.md", import.meta.url);
  if (existsSync(built)) {
    const md = readFileSync(built, "utf8");
    const missing = generated.filter((name) => !md.includes(`### \`${name}\``));
    assert.deepEqual(missing, []);
  }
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
  assert.ok(planned.length > 0, `only found ${planned}`);
  assert.deepEqual(planned.toSorted(), unfinished.toSorted());
});

test("each plate is used once, and every header plate has a crop", () => {
  const used = pages.flatMap((name) => {
    const text = read(`content/docs/docs/${name}`);
    const front = text.match(/^plate:\s*(\w+)$/m)?.[1];
    const inline = [...text.matchAll(/<Plate\s+name="(\w+)"/g)].map(([, plate]) => plate);
    if (front) assert.ok(front in headers, `${name}: missing crop for ${front}`);
    return [front, ...inline].filter(Boolean);
  });
  const whole = pages.filter((name) => read(`content/docs/docs/${name}`).includes("<Whole"));
  assert.deepEqual(whole, ["index.mdx"]);
  assert.deepEqual(used.toSorted(), Object.keys(scenes).toSorted());
  assert.deepEqual(Object.keys(headers).toSorted(), pages.map((name) => read(`content/docs/docs/${name}`).match(/^plate:\s*(\w+)$/m)?.[1]).filter(Boolean).toSorted());
});

const LOOKED_UP_IN = ["api.mdx", "extensions/building.mdx"];

test("only pages that people look things up in have tables", () => {
  const withTables = pages.filter((name) => /^\s*\|[\s:|-]*-{3}[\s:|-]*\|\s*$/m.test(read(`content/docs/docs/${name}`).replace(/^```[\s\S]*?^```/gm, "")));
  assert.deepEqual(withTables.filter((name) => !LOOKED_UP_IN.includes(name)), [], "Say it in sentences: see the docs skill");
});

test("every page is in the sidebar once", () => {
  const sidebar = read("../astro.config.mjs").split("const sidebar = [")[1].split("\n];")[0];
  const named = [...sidebar.matchAll(/"([a-z][a-z-]*)"/g)].map(([, name]) => name);
  const files = pages.map((name) => name.replace(/(^|\/)index\.mdx$/, "").replace(/\.mdx$/, "").split("/").at(-1)).filter(Boolean);
  assert.deepEqual(files.filter((name) => named.filter((one) => one === name).length !== 1), []);
});

test("the splash pages link to the pages the App Store asks for", () => {
  const footer = read("Splash.astro").match(/<footer>.*<\/footer>/)[0];
  const linked = [...footer.matchAll(/href="\/([a-z]+)\/"/g)].map(([, name]) => name);
  assert.deepEqual(linked, ["privacy", "terms", "support"]);
  assert.deepEqual(linked.filter((name) => !existsSync(new URL(`content/docs/${name}.mdx`, import.meta.url))), []);
  for (const name of ["privacy", "support"]) assert.match(read(`content/docs/${name}.mdx`), /mailto:support@meh\.tools/, name);
});

const once = {
  setup: "bring-a-device-back remove-meh",
  plugins: "",
  localhost: "",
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

test("built HTML turns into clean Markdown for agents, without losing drawings or code", () => {
  const sample = `<!doctype html><html><body><main>
    <div class="content-panel"><h1 id="_top" data-alone="Skills">Skills</h1><p class="lead">Add a skill once.</p><canvas class="face" aria-hidden="true"></canvas></div>
    <div class="content-panel"><div class="sl-markdown-content">
      <h2>How it works<a class="sl-anchor-link" href="#how-it-works"><span>Section</span></a></h2>
      <p>Read <a href="/docs/mcp/">connectors</a> and run <code>skill_load</code>.</p>
      <figure class="drawing not-content"><svg aria-hidden="true"><text>Hidden</text></svg><ol class="sr-only"><li>Step one: Do it</li></ol><figcaption>Caption with <a href="/docs/gateway/">link</a>.</figcaption></figure>
      <aside aria-label="Careful" class="starlight-aside"><p class="starlight-aside__title" aria-hidden="true">Careful</p><p>Scripts run as you.</p></aside>
      <div class="expressive-code"><figure class="frame"><pre data-language="sh"><code><div class="ec-line"><div class="code"><span>meh status</span></div></div></code></pre><div class="copy"><button>Copy</button></div></figure></div>
    </div></div>
  </main></body></html>`;
  const md = htmlToMarkdown(sample);
  assert.match(md, /^# Skills\n\nAdd a skill once\./);
  assert.match(md, /## How it works\n/);
  assert.doesNotMatch(md, /Section|Hidden|Copy/);
  assert.match(md, /\[connectors\]\(https:\/\/meh\.tools\/docs\/mcp\/\)/);
  assert.match(md, /1\. Step one: Do it/);
  assert.match(md, /> \*\*Careful\*\*\n>\n> Scripts run as you\./);
  assert.match(md, /```sh\nmeh status\n```/);

  const index = llmsTxt([{ label: "Overview", pages: [{ title: "Skills", mdPath: "/docs/skills.md", description: "Add a skill once." }] }]);
  assert.match(index, /- \[Skills\]\(https:\/\/meh\.tools\/docs\/skills\.md\): Add a skill once\./);

  const list = htmlToMarkdown(
    `<main><div class="content-panel"><div class="sl-markdown-content"><nav class="jump-bar"><a href="#a">Jump</a></nav><p>Choose <strong>Start thread</strong>, <strong>Do it here</strong>, or <strong>Dismiss</strong>.</p><p><b>Heading</b><span>Body text</span></p></div></div></main>`,
  );
  assert.doesNotMatch(list, /Jump/);
  assert.match(list, /Choose \*\*Start thread\*\*, \*\*Do it here\*\*, or \*\*Dismiss\*\*\./);
  assert.match(list, /\*\*Heading\*\* Body text/);

  const cliMd = read("../dist/docs/command.md");
  assert.match(cliMd, /^# meh CLI\n/);
  assert.doesNotMatch(cliMd, /\[Find what's wrong\]\(#find-whats-wrong\)/);
  assert.match(cliMd, /- \*\*`-n, --lines` `<lines>` \(default: 50\):\*\* How many lines/);
  assert.match(cliMd, /- \*\*`--code` `<code>`:\*\*/);
  assert.match(cliMd, /- \*\*`<device>` \(optional\):\*\*/);
  assert.match(cliMd, /- \*\*`1` `failed`:\*\* Command failed/);

  const toolsMd = read("../dist/docs/agent-tools.md");
  assert.match(toolsMd, /- \*\*`message` \(string, required\):\*\*/);
  assert.match(toolsMd, /`\{ content: string, status: pending \| in_progress \| completed \}\[\]`/);
  assert.match(toolsMd, /`first_task`, `continuation`, `new_task`/);

  for (const slug of ["command", "agent-tools"]) {
    const html = read(`../dist/docs/${slug}/index.html`);
    const ids = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map(([, id]) => id));
    const chips = [...html.matchAll(/class="jump-chip"[^>]*href="#([^"]+)"/g)].map(([, id]) => id);
    assert.ok(chips.length > 0, `${slug}: expected jump-chip links`);
    assert.deepEqual(chips.filter((id) => !ids.has(id)), [], `${slug}: broken jump-chip target`);
  }

  const [, body] = page("extensions/building").match(/^---[\s\S]*?\n---\n([\s\S]*)$/);
  const text = read("../dist/docs/extensions/building.md");
  const isCode = (_, at) => at % 2 === 1;
  const code = (of) => of.split(/^(```[\s\S]*?^```)$/m).filter(isCode);
  assert.deepEqual(code(text), code(body));
  const outside = (of) => of.split(/^```[\s\S]*?^```$/m).join("");
  const words = outside(text);
  assert.doesNotMatch(words, /^<|^import |\]\(\//m);
  const said = [...outside(body).matchAll(/ (?:text|say|caption)(?:: |=)"([^"<]+)"/g)].map(([, words_]) => words_);
  assert.ok(said.length > 30, `only found ${said}`);
  assert.deepEqual(said.filter((it) => !words.includes(it)), []);
  assert.ok(existsSync(new URL("../dist/llms.txt", import.meta.url)));
});
