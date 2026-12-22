import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer as createSite } from "node:http";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";

const PATIENCE_MS = 20_000;
const at = (top) => `position: fixed; left: 0; top: ${top}px; width: 200px; height: 30px; margin: 0; box-sizing: border-box`;
const PAGE = `<!doctype html><title>ready</title>
<select style="${at(0)}" id="list"><option>one<option selected>two<option disabled>off<option>three</select>
<input style="${at(300)}" value="some words">
<input style="${at(340)}" type="password" value="a secret">
<button style="${at(380)}" onclick="getSelection().selectAllChildren(document.body); document.execCommand('copy'); document.title = 'pressed'">Copy</button>
<script>new MutationObserver(() => document.title = list.value + (document.querySelector("[popover]") ? " open" : " closed")).observe(document.documentElement, { childList: true })</script>`;

const pretendTools = (endpoint) => {
  const ask = async (path, method) => (await fetch(`${endpoint}/json/${path}`, { method })).text();
  const does = {
    open: ({ url }) => ask(`new?${url}`, "PUT"),
    shut: ({ id }) => ask(`close/${id}`),
    list: () => ask("list"),
    use: ({ url }) => `### Page\n- Page URL: ${url}`,
    browser_tabs: ({ url }) => `### Page\n- Page URL: ${url}`,
    browser_close: () => "closed",
    registry: () => process.env.npm_config_registry,
    poem: () => "one line\u2028another",
  };
  createInterface({ input: process.stdin }).on("line", async (line) => {
    const { id, params } = JSON.parse(line);
    const text = await does[params.name](params.arguments);
    process.stdout.write(`${JSON.stringify({ id, result: { content: [{ text }] } })}\n`);
  });
};

const tests = () => {
  const folder = mkdtempSync(join(tmpdir(), "meh-browser-"));
  const said = [];
  const answers = new Map();
  let site;
  let screen;
  let server;
  let last = 0;

  before(async () => {
    site = createSite((_, answer) => answer.setHeader("content-type", "text/html").end(PAGE));
    await new Promise((done) => site.listen(0, "127.0.0.1", done));
    const listening = createServer();
    await new Promise((done) => listening.listen(join(folder, "screen"), done));
    const connected = new Promise((done) => listening.once("connection", done));
    server = spawn(process.execPath, [join(import.meta.dirname, "server.mjs"), process.execPath, import.meta.filename, "tools"], {
      env: { ...process.env, npm_config_registry: "http://127.0.0.1:1/", NODE_TEST_CONTEXT: "", PLUGIN_DATA: folder, MEH_SCREEN: join(folder, "screen") },
      stdio: ["pipe", "pipe", "inherit"],
    });
    let begun = "";
    server.stdout.setEncoding("utf8").on("data", (more) => {
      const lines = `${begun}${more}`.split("\n");
      begun = lines.pop();
      for (const line of lines) {
        const { id, result } = JSON.parse(line);
        answers.get(id)(result);
      }
    });
    screen = await connected;
    listening.close();
    createInterface({ input: screen }).on("line", (line) => {
      const it = JSON.parse(line);
      if (it.picture && takesNext) tell({ screen: it.screen, do: "next" });
      said.push(it);
    });
  });

  after(async () => {
    const isOver = new Promise((done) => server.once("exit", done));
    server.stdin.end();
    await isOver;
    site.close();
    rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
  });

  let looksAt;
  let takesNext = true;
  const tell = (what) => screen.write(`${JSON.stringify(what)}\n`);
  const use = (...inputs) => inputs.forEach((input) => tell({ screen: looksAt, ...input }));
  const call = async (name, its = {}) => {
    last += 1;
    const answered = new Promise((done) => answers.set(last, done));
    server.stdin.write(`${JSON.stringify({ id: last, method: "tools/call", params: { name, arguments: its } })}\n`);
    const { content } = await answered;
    return content[0].text;
  };
  const until = async (what, is) => {
    const by = Date.now() + PATIENCE_MS;
    for (;;) {
      const now = await what();
      if (is(now)) return now;
      assert.ok(Date.now() < by, `still ${JSON.stringify(now)}`);
      await new Promise((done) => setTimeout(done, 50));
    }
  };
  const titled = (id, title) => {
    const its = async () => JSON.parse(await call("list")).find((page) => page.id === id)?.title;
    return until(its, (now) => now === title);
  };
  const onScreen = () => said.findLast((it) => it.open)?.open ?? [];
  const lists = (is) => until(onScreen, is);
  const look = async (id) => {
    if (looksAt) use({ do: "unwatch" });
    looksAt = id;
    const before = said.length;
    use({ do: "watch" });
    await until(() => said.slice(before).some((it) => it.picture && it.screen === id), Boolean);
  };
  const open = async (path) => {
    const { id } = JSON.parse(await call("open", { url: `http://127.0.0.1:${site.address().port}/${path}` }));
    await titled(id, "ready");
    await lists((all) => all.some((it) => it.id === id && it.title === "ready" && it.about.endsWith(`/${path}`)));
    await look(id);
    return id;
  };
  const mouse = (is, y) => ({ do: "mouse", is, x: 20, y, button: "left", clicks: 1, held: {} });
  const click = (y) => use(mouse("down", y), mouse("up", y));
  const key = (key, held = {}) => use({ do: "key", key, held });
  const copies = async (y) => {
    const before = said.length;
    click(y);
    key("a", { ctrl: true, meta: true });
    use({ do: "copy" });
    const answer = await until(() => said.slice(before).find((it) => "copied" in it), Boolean);
    return answer.copied;
  };

  test("you can pick from a list, with the mouse and with keys", async () => {
    const page = await open("list");
    click(15);
    click(46);
    await titled(page, "one closed");
    click(15);
    for (const name of ["ArrowDown", "ArrowDown", "Enter"]) key(name);
    await titled(page, "three closed");
  });

  test("a list you left open is gone before an agent goes on", async () => {
    const page = await open("left");
    const pages = async () => JSON.parse(await call("list")).find(({ id }) => id === page).title;
    click(15);
    await until(pages, (title) => title === "two closed");
  });

  test("each page is on its own, also one that isn't in front", async () => {
    const first = await open("first");
    const second = await open("second");
    assert.deepEqual(onScreen().filter(({ id }) => [first, second].includes(id)).map(({ id }) => id), [first, second]);
    await look(first);
    const before = said.length;
    click(15);
    click(46);
    await titled(first, "one closed");
    await lists((all) => all.find(({ id }) => id === first).title === "one closed");
    assert.equal(onScreen().find(({ id }) => id === second).title, "ready");
    assert.ok(said.slice(before).every((it) => !it.picture || it.screen === first));
    await call("shut", { id: first });
    await lists((all) => all.every(({ id }) => id !== first));
  });

  test("you get what you copy, and nothing a page copies by itself", async () => {
    const page = await open("copy");
    assert.equal(await copies(315), "some words");
    assert.equal(await copies(355), "");
    const before = said.length;
    click(395);
    await titled(page, "pressed");
    assert.deepEqual(said.slice(before).filter((it) => "copied" in it), []);
  });

  test("somebody goes places from a page, back, and reloads it", async () => {
    await call("browser_close");
    await lists((all) => all.length === 0);
    looksAt = undefined;
    const id = await open("zero");
    const place = (path) => `http://127.0.0.1:${site.address().port}/${path}`;
    const isAt = (path) => lists((all) => all.length === 1 && all[0].address === place(path) && all[0].title === "ready");
    for (const path of ["one", "two"]) {
      use({ do: "go", to: place(path) });
      const [{ buttons }] = await isAt(path);
      assert.deepEqual(buttons.map(({ id }) => id), ["back", "reload"]);
    }
    use({ do: "go", to: "file:///etc/hosts" }, { do: "press", button: "back" });
    await isAt("one");
    click(15);
    click(46);
    await titled(id, "one closed");
    use({ do: "press", button: "reload" });
    await isAt("one");
  });

  test("a page is a video for who takes one, and pictures for others", async () => {
    const id = await open("film");
    use({ do: "unwatch" });
    await lists((all) => all.find((it) => it.id === id)?.video);
    const film = (from) => said.slice(from).filter((it) => it.video && it.screen === id);
    const start = said.length;
    use({ do: "watch", video: true });
    const [first] = await until(() => film(start), (all) => all.length > 0);
    assert.equal(first.whole, true);
    assert.deepEqual([...Buffer.from(first.video, "base64").subarray(0, 4)], [0, 0, 0, 1]);
    assert.ok(first.width > 0 && first.height > 0);
    assert.ok(said.slice(start).every((it) => !it.picture));

    const asked = said.length;
    use({ do: "whole" });
    await until(() => film(asked).some((it) => it.whole), Boolean);

    const both = said.length;
    use({ do: "watch" });
    await until(() => said.slice(both).some((it) => it.picture && it.screen === id), Boolean);
    click(15);
    await until(() => film(both).length, (count) => count > 0);

    use({ do: "unwatch", video: true });
    click(46);
    await titled(id, "one closed");
    const over = said.length;
    click(15);
    await until(() => said.slice(over).some((it) => it.picture), Boolean);
    assert.deepEqual(film(over), []);
    const kinds = JSON.parse(await call("list")).map(({ url }) => url);
    assert.ok(kinds.every((url) => !url.startsWith("chrome://version")), `${kinds}`);
  });

  test("who takes pictures slowly doesn't hold up the video of others", async () => {
    const id = await open("both");
    takesNext = false;
    use({ do: "watch", video: true });
    click(315);
    const from = said.length;
    const frames = (kind) => said.slice(from).filter((it) => it[kind] && it.screen === id).length;
    const types = () => {
      use({ do: "key", key: "a", text: "a", held: {} });
      return frames("video");
    };
    await until(types, (count) => count > 30);
    assert.ok(frames("picture") < 3);
    takesNext = true;
    use({ do: "next" });
    await until(() => frames("picture"), (count) => count > 0);
    use({ do: "unwatch", video: true });
  });

  test("it says which page a tool used, but not which is left when it closed one", async () => {
    const first = await open("used");
    const second = await open("unused");
    const used = (id) => onScreen().find((page) => page.id === id).used ?? 0;
    const { about } = onScreen().find(({ id }) => id === first);
    const url = `http://${about}`;
    const before = [used(first), used(second)];
    await call("use", { url });
    await lists(() => used(first) === before[0] + 1);
    await call("browser_tabs", { action: "close", url });
    await call("use", { url });
    await lists(() => used(first) >= before[0] + 2);
    assert.deepEqual([used(first), used(second)], [before[0] + 2, before[1]]);
  });

  test("what a page says comes whole, whichever way its lines end", async () => {
    assert.equal(await call("poem"), "one line\u2028another");
  });

  test("its package never comes from where somebody's own npm looks", async () => {
    assert.equal(await call("registry"), "https://registry.npmjs.org/");
  });

  test("closing it ends the browser, and the next page starts one", async () => {
    await call("browser_close");
    await lists((all) => all.length === 0);
    looksAt = undefined;
    await open("again");
  });
};

if (process.argv[2] === "tools") pretendTools(process.argv[process.argv.indexOf("--cdp-endpoint") + 1]);
else tests();
