import assert from "node:assert/strict";
import { test } from "node:test";
import { HOSTILE_MARKDOWN } from "../dev/hostile.ts";
import { type Inline, type Md, type Target, inline, parse, target } from "../src/markdown.ts";

const show = (nodes: (Md | Inline)[]): string => nodes.map(one).join("");
function one(node: Md | Inline): string {
  switch (node.is) {
    case "text": return node.text;
    case "break": return "⏎";
    case "code": return "lang" in node ? `<pre ${node.lang}>${node.text}</pre>` : `<code>${node.text}</code>`;
    case "link": return `<a ${"url" in node.to ? node.to.url : "path" in node.to ? `file ${node.to.path}` : `thread ${node.to.thread}`}>${show(node.of)}</a>`;
    case "heading": return `<h${node.level}>${show(node.of)}</h>`;
    case "rule": return "<hr>";
    case "fold": return `<fold${node.open ? " open" : ""} ${show(node.head)}>${show(node.of)}</fold>`;
    case "list": return `<${node.start ?? "ul"}>${node.items.map((item) => `<li${item.done === null ? "" : item.done ? " x" : " o"}>${show(item.of)}`).join("")}</>`;
    case "table": return `<table>${[node.head, ...node.rows].map((row) => row.map(show).join("|")).join("/")}</table>`;
    default: return `<${node.is}>${show(node.of)}</${node.is}>`;
  }
}
const md = (source: string, plain = false) => show(parse(source, { plain }));

test("inline marks", () => {
  assert.equal(md("a **b *c* d** `e*f*` ~~g~~ _h_"), "<p>a <strong>b <em>c</em> d</strong> <code>e*f*</code> <del>g</del> <em>h</em></p>");
  assert.equal(md("***both***"), "<p><strong><em>both</em></strong></p>");
  assert.equal(md("snake_case_name and 2 * 3 * 4"), "<p>snake_case_name and 2 * 3 * 4</p>");
  assert.equal(md("**not closed and \\*escaped\\*"), "<p>**not closed and *escaped*</p>");
  assert.equal(md("`` a ` b ``"), "<p><code>a ` b</code></p>");
});

test("a star after a word marks a note, and starts nothing", () => {
  assert.equal(md("Recordings*, Transcription*, Media*"), "<p>Recordings*, Transcription*, Media*</p>");
  assert.equal(md("(one*) and two*. *yes*"), "<p>(one*) and two*. <em>yes</em></p>");
  assert.equal(md("一*，二*"), "<p>一*，二*</p>");
  assert.equal(md("请看**.gitignore**。파일**.env**"), "<p>请看<strong>.gitignore</strong>。파일<strong>.env</strong></p>");
  assert.equal(md("un*believ*able, **\"a\"** and 重要**「x」**的"), "<p>un<em>believ</em>able, <strong>\"a\"</strong> and 重要<strong>「x」</strong>的</p>");
});

test("paragraphs, breaks and headings", () => {
  assert.equal(md("one\ntwo\n\nthree  \nfour"), "<p>one two</p><p>three⏎four</p>");
  assert.equal(md("# One #\n### Three\n#hashtag"), "<h1>One</h><h3>Three</h><p>#hashtag</p>");
  assert.equal(md("a\r\nb"), "<p>a b</p>");
});

test("lists", () => {
  assert.equal(md("- a\n- b\n  - c\n- d"), "<ul><li><p>a</p><li><p>b</p><ul><li><p>c</p></><li><p>d</p></>");
  assert.equal(md("3. a\n\n4. b"), "<3><li><p>a</p><li><p>b</p></>");
  assert.equal(md("1. a\n  - under a\n2. b"), "<1><li><p>a</p><ul><li><p>under a</p></><li><p>b</p></>");
  assert.equal(md("- [x] done\n- [ ] not"), "<ul><li x><p>done</p><li o><p>not</p></>");
  assert.equal(md("1. a\n   ```sh\n   ls\n   ```\n2. b"), "<1><li><p>a</p><pre sh>ls</pre><li><p>b</p></>");
  assert.equal(md("Born in\n1986. A year."), "<p>Born in 1986. A year.</p>");
});

test("a tab before a list's item is as far in as four spaces", () => {
  const nested = "<1><li><p>a</p><ul><li><p>b</p><li><p>c</p></><li><p>d</p></>";
  assert.equal(md("1. a\n\t- b\n\t- c\n2. d"), nested);
  assert.equal(md("1. a\n    - b\n\t- c\n2. d"), nested);
  assert.equal(md("- a\n\t- b\n\t\t- c\n\t\t\t- d\n- e"), "<ul><li><p>a</p><ul><li><p>b</p><ul><li><p>c</p><ul><li><p>d</p></></></><li><p>e</p></>");
  assert.equal(md("10. a\n\n\tmore\n\n11. b"), "<10><li><p>a</p><p>more</p><li><p>b</p></>");
  assert.equal(md("1. a\n\t```make\n\tb:\n\t\tc\n\t```\n2. d"), "<1><li><p>a</p><pre make>b:\n\tc</pre><li><p>d</p></>");
});

test("code keeps every character, and an unfinished fence is still code", () => {
  assert.equal(md("```ts\nconst a = `<b>`;\n\n# x\n```\nafter"), "<pre ts>const a = `<b>`;\n\n# x</pre><p>after</p>");
  assert.equal(md("text\n```js\nlet a"), "<p>text</p><pre js>let a</pre>");
  assert.equal(md("````\n```\n````"), "<pre >```</pre>");
});

test("code keeps its own indentation, however far in its fence is", () => {
  const python = "<pre py>if a:\n    b()</pre>";
  assert.equal(md("  ```py\n  if a:\n      b()\n  ```"), python);
  assert.equal(md("- a\n    ```py\n    if a:\n        b()\n    ```\n- c"), `<ul><li><p>a</p>${python}<li><p>c</p></>`);
  assert.equal(md("1. a\n  ```py\n  if a:\n      b()\n  ```\n2. c"), `<1><li><p>a</p>${python}<li><p>c</p></>`);
  assert.equal(md("10. a\n   ```py\n   if a:\n       b()\n   ```"), `<10><li><p>a</p>${python}</>`);
  assert.equal(md("- a\n  - b\n      ```py\n      if a:\n          b()\n      ```"), `<ul><li><p>a</p><ul><li><p>b</p>${python}</></>`);
  assert.equal(md("> - a\n>     ~~~py\n>     if a:\n>         b()\n>     ~~~"), `<quote><ul><li><p>a</p>${python}</></quote>`);
  assert.equal(md("  ```make\n  a:\n  \tb\n\tc\n d\n  ```"), "<pre make>a:\n\tb\n\tc\nd</pre>");
});

test("code that's indented less than its item changes nothing after it", () => {
  assert.equal(md("1. a\n  ```\n  b\n  ```\n      ```\n      c\n      ```"), "<1><li><p>a</p><pre >b</pre><pre >c</pre></>");
  assert.equal(md("1. a\n  ```\n  b\n  ```\n      ## c"), "<1><li><p>a</p><pre >b</pre><h2>c</h></>");
  assert.equal(md("1. a\n  ```\n  b\n  ```\n\n   - c\n  - d"), "<1><li><p>a</p><pre >b</pre><ul><li><p>c</p><li><p>d</p></></>");
  assert.equal(md("1. [ ] ```\n  a\n  ```\n      ```\n      b\n      ```"), "<1><li o><pre >a</pre><pre >b</pre></>");
  assert.equal(md("1. a\n   ````\n   b\n  ```\n   c\n   ````"), "<1><li><p>a</p><pre >b\n```\nc</pre></>");
});

test("a list item keeps all of its code, whatever is in it", () => {
  assert.equal(md("- a\n  ```\n  b\n\n\n\n  c\n  ```\n\nd"), "<ul><li><p>a</p><pre >b\n\n\n\nc</pre></><p>d</p>");
  assert.equal(md("- ```\n  a\n\n\n\n  b\n  ```\n- c"), "<ul><li><pre >a\n\n\n\nb</pre><li><p>c</p></>");
  assert.equal(md("- [ ] ```\n  a\n\n\n\n  b\n  ```"), "<ul><li o><pre >a\n\n\n\nb</pre></>");
  assert.equal(md("- a\n  - ```\n    b\n\n\n\n    c\n    ```"), "<ul><li><p>a</p><ul><li><pre >b\n\n\n\nc</pre></></>");
  assert.equal(md("- a\n  ```\n  b\n      ```\n\n\n\n  c\n  ```\n- d"), "<ul><li><p>a</p><pre >b\n    ```\n\n\n\nc</pre><li><p>d</p></>");
  assert.equal(md("- a\n  ```\n  b\n- c\n\nd"), "<ul><li><p>a</p><pre >b</pre><li><p>c</p></><p>d</p>", "one that never ends");
  assert.equal(md("1. a\n  ```\n  b\n\n\n\n  c\n  ```"), "<1><li><p>a</p><pre >b\n\n\n\nc</pre></>");
  assert.equal(md("1. a\n\n\n\n   b\n\n\n\n  c"), "<1><li><p>a</p><p>b</p></><p>c</p>", "after a gap, only what's as far in as the item's text");
});

test("quotes, rules and tables", () => {
  assert.equal(md("> a\n> - b\n\n---"), "<quote><p>a</p><ul><li><p>b</p></></quote><hr>");
  assert.equal(md("| a | b |\n|---|:-:|\n| `x` | y \\| z |\n| only |"), "<table>a|b/<code>x</code>|y | z/only|</table>");
  assert.equal(md("a | b\nnot a table"), "<p>a | b not a table</p>");
});

test("a quote ends after a line without words, unless the next one is quoted too", () => {
  assert.equal(md("> a\n>\nafter"), "<quote><p>a</p></quote><p>after</p>");
  assert.equal(md("> a\nstill\n> b"), "<quote><p>a still b</p></quote>");
  assert.equal(md("> - a\nstill"), "<quote><ul><li><p>a still</p></></quote>");
  assert.equal(md("> ```\n> a\n>\n> b\n> ```\nafter"), "<quote><pre >a\n\nb</pre></quote><p>after</p>");
  assert.equal(md("> ```\n> a\nafter"), "<quote><pre >a</pre></quote><p>after</p>");
  assert.equal(md("> | a |\n> |---|\n> | 1 |\nafter"), "<quote><table>a/1</table></quote><p>after</p>");
  assert.equal(md("> - ```\n>   a\n>   ```\n>\n> b\nstill"), "<quote><ul><li><pre >a</pre></><p>b still</p></quote>");
  assert.equal(md("> # a\nafter"), "<quote><h1>a</h></quote><p>after</p>");
  assert.equal(md("> [!NOTE]\n> a\n>\nafter"), "<quote><p><strong>Note</strong></p><p>a</p></quote><p>after</p>");
});

test("details fold, with whatever is in them", () => {
  assert.equal(md("<details><summary>All of `it`</summary>\n\n```\nlog\n```\n\n</details>\n\nafter"), "<fold All of <code>it</code>><pre >log</pre></fold><p>after</p>");
  assert.equal(md("Before\n<details>\n<summary>\n<b>More</b>\n</summary>\ntext\n</details>"), "<p>Before</p><fold <strong>More</strong>><p>text</p></fold>");
  assert.equal(md("<details open><summary>a</summary>b</details>"), "<fold open a><p>b</p></fold>");
  assert.equal(md("<details>\n\nb\n</details> c"), "<fold Details><p>b c</p></fold>");
  assert.equal(md("<details><summary>a</summary>\n<details><summary>b</summary>\nc\n</details>\nd\n</details>\ne"), "<fold a><fold b><p>c</p></fold><p>d</p></fold><p>e</p>");
  assert.equal(md("<details><summary>a</summary>\n```\n</details>\n```\n`</details>`\n</details>\nb"), "<fold a><pre ></details></pre><p><code></details></code></p></fold><p>b</p>");
  assert.equal(md("- a\n  <details><summary>b</summary>\n\n  c\n  </details>\n- d"), "<ul><li><p>a</p><fold b><p>c</p></fold><li><p>d</p></>");
  assert.equal(md("<details><summary>[a](https://x.test)</summary>b"), "<fold a><p>b</p></fold>", "one that never ends");
  assert.equal(md("Use `<details>` or <detailsview>."), "<p>Use <code><details></code> or <detailsview>.</p>");
});

test("the tags that only change how words look, and no others", () => {
  assert.equal(md("| a |\n|---|\n| x<br>y<br/>z |"), "<table>a/x⏎y⏎z</table>");
  assert.equal(md("<kbd>Ctrl</kbd> H<sub>2</sub>O <b>b *c*</b> <code>&lt;T&gt;</code>"), "<p><kbd>Ctrl</kbd> H<sub>2</sub>O <strong>b <em>c</em></strong> <code><T></code></p>");
  assert.equal(md("Vec<T>, Map<b> and <name>"), "<p>Vec<T>, Map<b> and <name></p>");
  assert.equal(md("<b onclick=x>y</b> <u>z</u>"), "<p><b onclick=x>y</b> <u>z</u></p>");
});

test("comments don't show, unless they never end", () => {
  assert.equal(md("<!-- one\n\ntwo -->\nthree <!-- four -->five"), "<p>three five</p>");
  assert.equal(md("<!-- one\n\ntwo"), "<p><!-- one</p><p>two</p>");
  assert.equal(md("`<!-- a -->`"), "<p><code><!-- a --></code></p>");
});

test("named and numbered characters, but not in code", () => {
  assert.equal(md("a &lt;b&gt; &amp;amp; &#8594; &#x2192; &hellip;"), "<p>a <b> &amp; → → …</p>");
  assert.equal(md("`&lt;` &nope; &constructor; &#0; &#xd800; &#x110000; AT&T;"), "<p><code>&lt;</code> &nope; &constructor; &#0; &#xd800; &#x110000; AT&T;</p>");
  assert.equal(md("[a](https://x.test/?b=1&amp;c=2)"), "<p><a https://x.test/?b=1&c=2>a</a></p>");
});

test("a callout says what it is", () => {
  assert.equal(md("> [!WARNING]\n> Mind this."), "<quote><p><strong>Warning</strong></p><p>Mind this.</p></quote>");
  assert.equal(md("> [!note] Before you `start`\n> - a"), "<quote><p><strong>Before you <code>start</code></strong></p><ul><li><p>a</p></></quote>");
  assert.equal(md("> [!nothing] a"), "<quote><p>[!nothing] a</p></quote>");
});

test("a pipe in code doesn't start another cell when that would lose one", () => {
  assert.equal(md("| a | b |\n|---|---|\n| `x | y` | z |"), "<table>a|b/<code>x | y</code>|z</table>");
  assert.equal(md("| a | b |\n|---|---|\n| ` | ` |"), "<table>a|b/`|`</table>");
});

test("links go to the web, to mail or to a file", () => {
  assert.equal(md("[a](https://x.test/a_(b) \"t\")"), "<p><a https://x.test/a_(b)>a</a></p>");
  assert.equal(md("see https://x.test/a?b=1&c=2). ok"), "<p>see <a https://x.test/a?b=1&c=2>https://x.test/a?b=1&c=2</a>). ok</p>");
  assert.equal(md("<https://x.test> [b](src/refresh.rs:41)"), "<p><a https://x.test/>https://x.test</a> <a file src/refresh.rs:41>b</a></p>");
  assert.equal(md("[a](<my docs/a b.md>) [c](my%20docs/100%.md)"), "<p><a file my docs/a b.md>a</a> <a file my%20docs/100%.md>c</a></p>");
  assert.equal(md("[a](C:\\work\\_a\\a.rs:41)"), "<p><a file C:\\work\\_a\\a.rs:41>a</a></p>");
  assert.equal(md("[a](my%20docs/a.md)"), "<p><a file my docs/a.md>a</a></p>");
  assert.equal(md("[notes.md](file:///work/notes.md#L10-L20)"), "<p><a file /work/notes.md#L10-L20>notes.md</a></p>");
  assert.equal(md("[a](file:///C:/work/my%20file.rs:4)"), "<p><a file C:/work/my file.rs:4>a</a></p>");
});

test("a link to a heading of the text itself is only its words", () => {
  assert.equal(md("See [the `setup`](#setup), or [x](javascript:x)."), "<p>See the <code>setup</code>, or [x](javascript:x).</p>");
  assert.equal(md("- [One](#one)\n- [](#two)"), "<ul><li><p>One</p><li><p></p></>");
});

test("file paths stay plain text when file links are off, while web links stay clickable", () => {
  const withoutFiles = (source: string) => show(parse(source, { linkFiles: false }));
  assert.equal(
    withoutFiles("[Report and `31` sheets](~/.local/share/holdouts-models/critic/report.md), [](src/a.rs) and [PR](https://x.test/1)."),
    "<p>Report and <code>31</code> sheets, src/a.rs and <a https://x.test/1>PR</a>.</p>",
  );
  assert.equal(withoutFiles("[a](file:///tmp/a.md) [b](mailto:a@x.test)"), "<p>a <a mailto:a@x.test>b</a></p>");
});

test("an image is a link, because loading it would tell someone you looked", () => {
  assert.equal(md("![chart](https://x.test/p.png)"), "<p><a https://x.test/p.png>chart</a></p>");
});

test("what you typed is left as you typed it", () => {
  assert.equal(md("# not a heading\n*star* 1. x\n- y `code`", true), "<p># not a heading⏎*star* 1. x⏎- y <code>code</code></p>");
});

test("a link to a thread is one in every form a link can have", () => {
  const id = "01MB6WHK4PNRQ6F5EH04ENAH6M";
  const link = `meh://thread/${id}`;
  assert.equal(md(`> Overlap: [Islands *UI*](${link}) and more`), `<quote><p>Overlap: <a thread ${id}>Islands <em>UI</em></a> and more</p></quote>`);
  for (const plain of [false, true]) assert.equal(md(`Continue “Islands”: ${link}.`, plain), `<p>Continue “Islands”: <a thread ${id}>${link}</a>.</p>`);
  assert.equal(md(`<${link}>`), `<p><a thread ${id}>${link}</a></p>`);
  assert.deepEqual(target(`${link}/`), { thread: id });
  assert.equal(show(inline(`[Islands](${link})`, { linkFiles: false })), `<a thread ${id}>Islands</a>`);
  for (const other of ["meh://thread/", "meh://thread/fix-login", `${link}0`, `${link}/../x`, `meh://page/${id}`, "meh://pair/x#K7Q4M2"]) {
    assert.equal(target(other), null, other);
    assert.equal(md(`See ${other} now`), `<p>See ${other} now</p>`);
  }
});

test("only http, https, mailto, threads and local paths are targets", () => {
  const url = (address: string) => target(address) as { url?: string; path?: string } | null;
  assert.equal(url("HTTPS://X.test/a")?.url, "https://x.test/a");
  assert.equal(url("mailto:a@x.test")?.url, "mailto:a@x.test");
  for (const path of [
    "./src/a.rs:4:2", "src/a.rs:10-20", "a.rs:41", "a.rs:10-20", "a.rs#L10-L20", "/work/src/a.rs:4",
    "C:\\work\\src\\a.rs", "c:/work/src/a.rs:4", "\\\\wsl.localhost\\Ubuntu\\work\\a.rs:4", "\\\\wsl$\\Ubuntu\\a.rs",
  ]) assert.equal(url(path)?.path, path);
  for (const [address, expected] of [
    ["file:///work/src/a.rs#L10-L20", "/work/src/a.rs#L10-L20"],
    ["FILE://localhost/work/my%20docs/a.md:4", "/work/my docs/a.md:4"],
    ["file:///C:/work/src/a.rs", "C:/work/src/a.rs"],
    ["file:///C%3A/work/src/a.rs#L4", "C:/work/src/a.rs#L4"],
  ] as const) assert.deepEqual(target(address), { path: expected }, address);
  for (const bad of [
    "javascript:alert(1)", "JaVaScRiPt:alert(1)", "java\nscript:alert(1)", "\u0001javascript:alert(1)", " javascript:alert(1)",
    "data:text/html,x", "vbscript:x", "blob:http://x/1", "file://evil.test/x", "file://localhost.evil/x", "file:////evil/x",
    "file:///%2f/evil/x", "file:///\\\\evil\\x", "file:///", "file://localhost/", "file:x", "fi\tle:///x",
    "meh-app://x/", "//evil.test/x", "\\\\evil\\x", "\\\\wsl.localhost.evil\\x", "C:", "C:x",
    "https://", "#top", "", "x.y:javascript",
  ]) assert.equal(target(bad), null, bad);
});

test("hostile markdown makes no target but safe ones, and tags stay text", () => {
  const targets: Target[] = [];
  const texts: string[] = [];
  const walk = (value: unknown) => {
    if (typeof value !== "object" || value === null) return;
    const node = value as Inline;
    if (node.is === "link") targets.push(node.to);
    if (node.is === "text" || node.is === "code") texts.push(node.text);
    Object.values(value).forEach(walk);
  };
  parse(HOSTILE_MARKDOWN).forEach(walk);
  for (const to of targets) {
    if ("url" in to) assert.match(to.url, /^https?:\/\//);
    else assert.deepEqual(to, { path: "/etc/passwd" });
  }
  assert.ok(texts.join("").includes(`<script>pwned()</script><img src=x onerror="pwned()">`));
});

test("fence filenames are extracted while preserving list indentation and plain code blocks", () => {
  const [named] = parse("```rust crates/mehd/src/prices.rs\nlet x = 1;\n```");
  assert.equal(named?.is, "code");
  if (named?.is === "code") {
    assert.equal(named.lang, "rust");
    assert.equal(named.title, "crates/mehd/src/prices.rs");
    assert.equal(named.text, "let x = 1;");
  }
  const [titled] = parse('```ts title="src/app.ts"\nconst a = 1;\n```');
  assert.equal(titled?.is === "code" && titled.title, "src/app.ts");
  const [plain] = parse("```rust\nlet x = 1;\n```");
  assert.equal(plain?.is === "code" && "title" in plain, false);
  const [listed] = parse("- item\n\n    ```python src/run.py\n    if True:\n        print(1)\n    ```");
  assert.equal(listed?.is, "list");
  if (listed?.is === "list") {
    const code = listed.items[0]!.of[1];
    assert.equal(code?.is, "code");
    if (code?.is === "code") {
      assert.equal(code.lang, "python");
      assert.equal(code.title, "src/run.py");
      assert.equal(code.text, "if True:\n    print(1)");
    }
  }
});

test("bare file paths inside inline code auto-link only when enabled and safe", () => {
  const linked = (source: string) => show(parse(source, { linkCodePaths: true }));
  assert.equal(
    linked("See `crates/meh-client/src/link.rs:697-714`, `hub.rs:236-239`, `Option<u64>`, `Told::Offline`, `http://localhost:7433`, and `module_0.rs`."),
    "<p>See <a file crates/meh-client/src/link.rs:697-714><code>crates/meh-client/src/link.rs:697-714</code></a>, <a file hub.rs:236-239><code>hub.rs:236-239</code></a>, <code>Option<u64></code>, <code>Told::Offline</code>, <code>http://localhost:7433</code>, and <code>module_0.rs</code>.</p>",
  );
  assert.equal(
    show(parse("See `crates/meh-client/src/link.rs:697-714`.", { linkCodePaths: true, linkFiles: false })),
    "<p>See <code>crates/meh-client/src/link.rs:697-714</code>.</p>",
  );
  assert.equal(
    show(parse("See `crates/meh-client/src/link.rs:697-714`.", { linkCodePaths: true, plain: true })),
    "<p>See <code>crates/meh-client/src/link.rs:697-714</code>.</p>",
  );
  assert.equal(
    linked("Explicit [`src/a.rs`](https://example.com/a) and [**`src/b.rs`**](https://example.com/b)."),
    "<p>Explicit <a https://example.com/a><code>src/a.rs</code></a> and <a https://example.com/b><strong><code>src/b.rs</code></strong></a>.</p>",
  );
});

test("text made to be slow isn't", () => {
  const n = 20_000;
  const slow = [
    "*a ".repeat(n), "**".repeat(n), "_a".repeat(n), "~~a ".repeat(n), "[".repeat(n), "[a](".repeat(n), "![".repeat(n),
    "`a ``b ".repeat(n / 4), Array.from({ length: 200 }, (_, i) => "`".repeat(i + 1)).join(" "), "> ".repeat(n), "- ".repeat(n), "> " + "- ".repeat(n),
    `# ${" ".repeat(n)}x`, `|\n${"-".repeat(n)}x`, `|\n${" ".repeat(n)}-x`, "a|b\n".repeat(n), "- a\n".repeat(n), "* * ".repeat(n) + "x",
    "(".repeat(n), `[a](${"(".repeat(n)}`, "https://x.test/" + ")".repeat(2000), "\\".repeat(n), "<https://".repeat(n), "1. a\n\n".repeat(n / 4),
    `[a](${"a(".repeat(2000)}`, "- a\n" + "\n".repeat(n) + "b",
    "<details>\n".repeat(n), "<details><summary>".repeat(n), "<details>a</details>\n".repeat(n), "<details ".repeat(n), "<b>".repeat(n), "<b>".repeat(n) + "</b>".repeat(n),
    "<!--".repeat(n), "<!--\n".repeat(n), "<!-- a -->\n".repeat(n), "&lt".repeat(n), "&lt;".repeat(n), "> [!note]\n".repeat(n), `- \`\`\`${" ".repeat(n)}\``, "- ```\n" + "\n".repeat(n) + "  a", `|a|\n|-|\n|${"`a ``b |".repeat(n / 4)}`,
  ];
  for (const source of slow) {
    const took = Math.min(...[1, 2].map(() => {
      const start = process.cpuUsage();
      parse(source);
      return process.cpuUsage(start).user / 1000;
    }));
    assert.ok(took < 400, `${Math.round(took)} ms for ${JSON.stringify(source.slice(0, 12))}`);
  }
});
