import type { PanelThread } from "meh";
import { assert, render, test, type Samples, type Rendered } from "meh/test";
import files from "../tools.meh/main.ts";

const thread = {
  project: "calc",
  changes: [
    { path: "src/deep/a.rs", added: 4, removed: 2 },
    { path: "src/logo.png", added: 0, removed: 0 },
  ],
  files: { "src/deep/a.rs": "fn a() {}", "src/b.rs": "fn b() {}", "src/logo.png": { not_text: true as const }, "docs/a.md": "# A" },
};

export const samples: Samples = { panel: { thread } };

const rows = ({ data }: Rendered) => data.rows.map(({ title, detail, counts }: any) => [title, detail, counts].filter((it) => it !== undefined));

test("folders come first, with how much changed", async () => {
  const start = await render.panel({ thread });
  assert.deepEqual(rows(start), [["docs", ""], ["src", "edited"]]);
  assert.deepEqual([start.data.up, start.data.trail], [undefined, undefined]);
  const src = await start.open("src");
  assert.deepEqual(rows(src), [["deep", "edited"], ["b.rs", ""], ["logo.png", "edited"]]);
  assert.equal(src.data.up, null, "back to where the panel starts");
  assert.deepEqual(rows(await src.open("deep")), [["a.rs", "", [4, 2]]]);
});

test("a file has the way to it", async () => {
  const file = await (await (await render.panel({ thread })).open("src")).open("b.rs");
  const { up, trail, search, ...code } = file.data;
  assert.deepEqual(code, { view: "code", path: "src/b.rs", text: "fn b() {}", saves: true });
  assert.deepEqual(up, { file: "src" });
  assert.deepEqual(trail.map(({ label }: any) => label), ["calc", "src", "b.rs"]);
  assert.deepEqual(search.open, up);
  assert.deepEqual(rows(await file.open("calc")), [["docs", ""], ["src", "edited"]]);
  assert.deepEqual(rows(await file.open("src")), rows(await (await render.panel({ thread })).open("src")));
});

test("what isn't text is shown as a file", async () => {
  const { data } = await (await (await render.panel({ thread })).open("src")).open("logo.png");
  assert.deepEqual([data.view, data.path], ["file", "src/logo.png"]);
});

test("a file is found anywhere, and leads back to what was found", async () => {
  const docs = await (await render.panel({ thread })).open("docs");
  const found = await docs.search("a");
  assert.deepEqual(rows(found), [["a.md", "docs"], ["a.rs", "src/deep", [4, 2]]]);
  assert.deepEqual(found.data.search, { label: "Find a file", typed: "a", open: { file: "docs" } });
  const file = await found.open("a.rs");
  assert.equal(file.data.view, "code");
  assert.deepEqual(file.data.up, { file: "docs", typed: "a" });
  assert.deepEqual(file.data.search, found.data.search);
  assert.equal(file.data.trail.length, 4);
  assert.deepEqual(rows(await file.search("")), rows(docs));
  assert.equal((await docs.search("gone")).text, "[Find a file: gone]\nNothing matches.");
});

const beside = (more: Partial<PanelThread>) => ({ project: "calc", changes: async () => [], list: async () => null, read: async () => ({ text: "" }), ...more }) as unknown as PanelThread;
const opened = async (at: { file: string; line?: number }, more: Partial<PanelThread> = {}) => (await files.panel!.render(beside(more), at)) as any;

test("a file opens at a line, and one from outside has no way up", async () => {
  assert.equal((await opened({ file: "src/b.rs", line: 7 })).line, 7);
  for (const file of ["/files/app.log", "~/app.log", "../app.log", "C:\\app.log"]) {
    const { path, up, trail } = await opened({ file });
    assert.deepEqual([path, up, trail], [file, undefined, undefined]);
  }
});

test("a folder is listed also where nothing knows what changed", async () => {
  const changes = () => Promise.reject(new Error("git failed"));
  const its = await opened({ file: "src" }, { changes, list: async () => [{ name: "a.rs", folder: false }] });
  assert.deepEqual(rows({ data: its } as Rendered), [["a.rs", ""]]);
});

test("a folder of a thousand files with long names is listed whole", async () => {
  const long = (at: number) => `${"a-long-name-".repeat(15)}${at}.ts`;
  const all = Array.from({ length: 1000 }, (_, at) => long(at));
  const many = {
    project: "calc",
    changes: all.map((path) => ({ path, added: 1, removed: 0 })),
    files: Object.fromEntries(all.map((path) => [path, "a"])),
  };
  const start = await render.panel({ thread: many });
  assert.equal(rows(start).length, 1000);
  assert.ok(rows(start).every(([, , counts]: any) => counts[0] === 1));
  assert.equal((await start.open(long(999))).data.text, "a");
});
