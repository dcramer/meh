import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, rmSync, writeFileSync } from "node:fs";
import { createServer as createSite } from "node:http";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";
import { until as comes } from "../../../scripts/until.mjs";

const at = (top) => `position: fixed; left: 0; top: ${top}px; width: 200px; height: 30px; margin: 0; box-sizing: border-box`;
const PAGE = `<!doctype html><title>ready</title>
<select style="${at(0)}" id="list"><option>one<option selected>two<option disabled>off<option>three</select>
<input style="${at(300)}" value="some words">
<input style="${at(340)}" type="password" value="a secret">
<button style="${at(380)}" onclick="getSelection().selectAllChildren(document.body); document.execCommand('copy'); document.title = 'pressed'">Copy</button>
<input style="${at(420)}" value="slow words" onkeydown="if (event.key === 'c') for (const began = Date.now(); Date.now() - began < 1000;);">
<script>new MutationObserver(() => document.title = list.value + (document.querySelector("[popover]") ? " open" : " closed")).observe(document.documentElement, { childList: true })</script>`;

const isBuiltFromFiles = () => {
  const at = (file) => `\n    at Its (${location.origin}/${file}:12:3)`;
  document.querySelector(".primary").__reactFiber$1 = {
    _debugStack: { stack: `Error${at("node_modules/.vite/deps/react.js")}${at("src/Buy.jsx?t=1")}` },
    _debugOwner: { type: { name: "BuyButton" }, _debugOwner: { type: { name: "NextFerry" } } },
  };
  document.querySelector("label").__vueParentComponent = {
    type: { __file: "/code/src/Password.vue" },
    parent: { type: { __name: "SignIn" } },
  };
  document.querySelector("p").__svelte_meta = { loc: { file: "src/Words.svelte", line: 2 } };
};
const POINTS = `<!doctype html><title>ready</title><body style="height: 5000px">
<main><p style="${at(0)}">Words about ferries</p>
<button style="${at(40)}" class="primary big" onclick="document.title = 'pressed'"><svg width="30" height="30"><path d="M0 0h30v30H0z"/></svg>Buy a ticket</button>
<label style="${at(80)}">Password <input type="password" value="a secret" style="width: 100px"></label>
<textarea style="${at(120)}" aria-label="Notes">what I typed</textarea>
<iframe style="${at(160)}" srcdoc="<body style='margin: 0'><button>Inside</button>"></iframe>
<iframe style="${at(200)}" id="other"></iframe>
<div style="${at(240)}" id="host"></div></main>
<a href="#far" style="position: absolute; left: 0; top: 2300px; width: 200px; height: 30px">Far down</a>
<script>
other.src = location.href.replace("127.0.0.1", "localhost").replace("points", "other");
(${isBuiltFromFiles})();
host.attachShadow({ mode: "open" }).innerHTML = "<button>In the shadows</button>";
</script>`;
const HELD_BACK = {
  challenge: {
    "/challenge": [403, "<title>Just a moment...</title><p>Performing security verification"],
    "/captcha-script": [403, `<title>x</title><script src="https://ct.captcha-delivery.com/c.js"></script>`],
    "/captcha-frame": [405, `<title>x</title><iframe src="https://a.b.captcha.awswaf.com/x"></iframe>`],
    "/incident-frame": [403, `<title>x</title><iframe src="/_Incapsula_Resource?x=1"></iframe>`],
    "/unknown-vendor": [429, "<title>x</title><p>Please verify that you are not a robot"],
  },
  refused: {
    "/block": [403, "<title>x</title><p>Sorry, you have been blocked<p>This website is using a security service to protect itself"],
    "/edge-block": [403, "<title>x</title><h1>Access Denied</h1><p>Reference #18.2d351ab8.1557333295.a4e16ab"],
  },
  none: {
    "/forbidden": [403, "<title>Forbidden</title><p>Access denied. Ask an administrator."],
    "/busy": [503, "<title>Busy</title><p>We'll be back soon."],
    "/edge-outage": [503, "<title>x</title><h1>Service Unavailable</h1><p>Reference #15.2d351ab8.1557333295.a4e16ab"],
    "/own-widget": [403, `<title>x</title><p>Not for you<script src="https://www.google.com/recaptcha/api.js"></script>`],
    "/own-limit": [429, `<title>x</title><p>Too many tries<iframe src="https://newassets.hcaptcha.com/x"></iframe>`],
    "/own-turnstile": [503, `<title>x</title><p>Maintenance<script src="https://challenges.cloudflare.com/turnstile/v0/api.js"></script>`],
    "/own-sdk": [403, `<title>x</title><p>No<script src="https://a.edge.sdk.awswaf.com/challenge.js"></script><script src="/_Incapsula_Resource?x=1"></script>`],
    "/blocked-by-person": [403, "<title>x</title><p>You have been blocked by its owner"],
    "/sign-in": [200, "<title>Sign in</title><p>Verify you are human"],
    "/article": [403, `<title>About bots</title><p>Verify you are human ${"and more words ".repeat(300)}`],
  },
};
const HELD_BACK_PAGES = Object.assign({}, ...Object.values(HELD_BACK));
const OTHER = `<!doctype html><body style="margin: 0"><button>Elsewhere</button>`;

const from = (endpoint) => {
  const sends = async (id, method, params) => {
    const socket = new WebSocket(`${endpoint.replace("http", "ws")}/devtools/page/${id}`);
    const closed = new Promise((_, failed) => (socket.onclose = () => failed(new Error(`${method}: the page closed`))));
    await Promise.race([new Promise((done) => (socket.onopen = done)), closed]);
    const answered = new Promise((done, failed) => {
      socket.onmessage = ({ data }) => {
        const said = JSON.parse(data);
        if (said.id) done(said);
        else if (said.method === "Inspector.targetCrashed") failed(new Error(`${method}: the page crashed`));
      };
    });
    socket.send(JSON.stringify({ id: 1, method, params }));
    const { result, error } = await Promise.race([answered, closed]).finally(() => socket.close());
    if (error) throw new Error(`${method}: ${error.message}`);
    return result;
  };
  const touch = async ({ id, y }) => {
    const at = { x: 30, y, button: "left", clickCount: 1 };
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await sends(id, "Input.dispatchMouseEvent", { type, ...at });
    return "touched";
  };
  return { sends, touch };
};

const pretendTools = (endpoint) => {
  let letsGo;
  const ask = async (path, method) => (await fetch(`${endpoint}/json/${path}`, { method })).text();
  const { sends, touch } = from(endpoint);
  const emulatesFocus = (id) =>
    new Promise((done, failed) => {
      const socket = new WebSocket(`${endpoint.replace("http", "ws")}/devtools/page/${id}`);
      socket.onopen = () => socket.send(JSON.stringify({ id: 1, method: "Emulation.setFocusEmulationEnabled", params: { enabled: true } }));
      socket.onmessage = ({ data }) => {
        const { error } = JSON.parse(data);
        if (error) failed(new Error(error.message));
        else done();
      };
      socket.onclose = () => failed(new Error("the page closed"));
    });
  const openLoaded = async (url) => {
    const { id } = JSON.parse(await ask("new?about:blank", "PUT"));
    await emulatesFocus(id);
    const { errorText } = await sends(id, "Page.navigate", { url });
    if (errorText) throw new Error(`${url}: ${errorText}`);
    return id;
  };
  const does = {
    touch,
    never: () => new Promise(() => {}),
    browser_drag: () => new Promise((done) => (letsGo = () => done("dragged"))),
    drop: () => {
      letsGo();
      return "dropped";
    },
    endpoint: () => endpoint,
    mail: async ({ url }) => {
      const id = await openLoaded(url);
      await sends(id, "Runtime.evaluate", { expression: `location.href = "mailto:x@example.invalid"`, userGesture: true });
      const address = async () => (await sends(id, "Runtime.evaluate", { expression: "location.href" })).result.value;
      return comes(address, { is: (shown) => shown !== url });
    },
    identity: async ({ url }) => {
      const id = await openLoaded(url);
      const expression = `new Promise((done) => document.readyState === "complete" ? done() : addEventListener("load", done)).then(async () => {
        const permission = await Notification.requestPermission();
        print();
        return JSON.stringify({ url: location.href, userAgent: navigator.userAgent, webdriver: navigator.webdriver, permission });
      })`;
      const { result } = await sends(id, "Runtime.evaluate", { expression, awaitPromise: true, userGesture: true });
      return result.value;
    },
    drawn: async ({ id }) => {
      const expression = `new Promise((done) => document.readyState === "complete" ? done() : addEventListener("load", done))
        .then(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))))`;
      await sends(id, "Runtime.evaluate", { expression, awaitPromise: true });
      return "drawn";
    },
    fill: async ({ id }) => {
      const expression = `document.querySelector("textarea").dispatchEvent(new Event("input", { bubbles: true }))`;
      await sends(id, "Runtime.evaluate", { expression });
      return "filled";
    },
    open: async ({ url }) => JSON.stringify({ id: await openLoaded(url) }),
    shut: ({ id }) => ask(`close/${id}`),
    list: () => ask("list"),
    use: ({ url }) => `### Page\n- Page URL: ${url}`,
    keep_busy: ({ id, url, ms }) => {
      sends(id, "Runtime.evaluate", { expression: `for (const end = performance.now() + ${ms}; performance.now() < end; );` });
      return does.use({ url });
    },
    alert: ({ id, url }) => {
      sends(id, "Runtime.evaluate", { expression: "alert()" }).catch(() => {});
      return does.use({ url });
    },
    navigate: async ({ id, url }) => {
      await sends(id, "Page.navigate", { url });
      const expression = `new Promise((done) => document.readyState === "loading" ? addEventListener("DOMContentLoaded", done) : done())`;
      await sends(id, "Runtime.evaluate", { expression, awaitPromise: true });
      return "went";
    },
    link: async ({ id, url }) => {
      const expression = `document.body.innerHTML = '<a target="_blank" href="${url}">x</a>'; document.querySelector("a").click()`;
      await sends(id, "Runtime.evaluate", { expression, userGesture: true });
      return "clicked";
    },
    rename: async ({ id, url }) => {
      await sends(id, "Runtime.evaluate", { expression: `history.replaceState(null, "", "${url}")` });
      return "renamed";
    },
    browser_tabs: ({ url }) => `### Page\n- Page URL: ${url}`,
    browser_close: () => "closed",
    registry: () => process.env.npm_config_registry,
    poem: () => "one line\u2028another",
  };
  createInterface({ input: process.stdin }).on("line", async (line) => {
    const { id, method, params } = JSON.parse(line);
    if (method !== "tools/call") return;
    const result = await Promise.resolve(params.arguments).then(does[params.name]).then(
      (text) => ({ content: [{ text }] }),
      ({ message }) => ({ content: [{ text: message }], isError: true }),
    );
    process.stdout.write(`${JSON.stringify({ id, result })}\n`);
  });
};

const installed = () => {
  const { extensions } = JSON.parse(readFileSync(join(import.meta.dirname, "..", "plugin.json"), "utf8"));
  const [{ program, app }] = extensions["tools.meh"].server.requires;
  const inPath = program.flatMap((name) => process.env.PATH.split(delimiter).map((folder) => join(folder, name)));
  const apps = app.map((name) => `/Applications/${name}.app/Contents/MacOS/${name}`);
  return { name: program[0], path: [...inPath, ...apps].find((path) => existsSync(path)) };
};

const answerBeforeExit = (server, name, answered) => {
  const ended = () => new Error(`the server ended before it answered ${name}`);
  if (server.exitCode !== null || server.signalCode !== null) throw ended();
  return new Promise((done, failed) => {
    const fail = () => failed(ended());
    server.once("exit", fail);
    answered.then((answer) => {
      server.off("exit", fail);
      done(answer);
    });
  });
};

const textOf = ({ content, isError }) => {
  const text = content.map(({ text }) => text).join("\n");
  if (isError) throw new Error(text);
  return text;
};

const tests = ({ name, path }) => {
  const folder = mkdtempSync(join(tmpdir(), "meh-browser-"));
  const said = [];
  const answers = new Map();
  let site;
  let screen;
  let server;
  let last = 0;
  let clockOffset = 0;
  const clockFile = join(folder, "clock-offset");
  const advance = (ms) => {
    clockOffset += ms;
    writeFileSync(clockFile, String(clockOffset));
  };

  before(async () => {
    writeFileSync(clockFile, "0");
    const clockScript = join(folder, "clock.mjs");
    writeFileSync(
      clockScript,
      `import { readFileSync } from "node:fs"; const realNow = Date.now; Date.now = () => realNow() + Number(readFileSync(process.env.MEH_TEST_CLOCK_FILE, "utf8") || 0);\n`,
    );
    site = createSite(({ url }, answer) => {
      const [status, held] = HELD_BACK_PAGES[url] ?? [];
      if (held) return answer.writeHead(status, { "content-type": "text/html" }).end(held);
      const page = { "/points": POINTS, "/other": OTHER }[url] ?? PAGE;
      answer.setHeader("content-type", "text/html").end(page);
    });
    await new Promise((done) => site.listen(0, "127.0.0.1", done));
    const listening = createServer();
    await new Promise((done) => listening.listen(join(folder, "screen"), done));
    const connected = new Promise((done) => listening.once("connection", done));
    server = spawn(process.execPath, ["--import", clockScript, join(import.meta.dirname, "..", "server.mjs"), "video_stream.mjs", process.execPath, import.meta.filename, "tools"], {
      env: { ...process.env, MEH_TEST_CLOCK_FILE: clockFile, npm_config_registry: "http://127.0.0.1:1/", NODE_TEST_CONTEXT: "", PLUGIN_DATA: folder, MEH_SCREEN: join(folder, "screen"), MEH_PROGRAMS: JSON.stringify({ [name]: path }) },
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

  let isOver;
  const end = () => {
    isOver ??= new Promise((done) => server.once("exit", done));
    server.stdin.end();
    return isOver;
  };

  after(async () => {
    await end();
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
    return textOf(await answerBeforeExit(server, name, answered));
  };
  const until = (what, is) => comes(what, { is });
  const onScreen = () => said.findLast((it) => it.open)?.open ?? [];
  const lists = (is) => until(onScreen, is);
  const titled = (id, title) => lists((all) => all.find((page) => page.id === id)?.title === title);
  const look = async (id) => {
    if (looksAt) use({ do: "unwatch" });
    looksAt = id;
    const before = said.length;
    use({ do: "watch" });
    await until(() => said.slice(before).some((it) => it.picture && it.screen === id), Boolean);
  };
  const open = async (path) => {
    const { id } = JSON.parse(await call("open", { url: `http://127.0.0.1:${site.address().port}/${path}` }));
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

  test("each copy gets its own words, also while the page is busy", async () => {
    await open("slow");
    const before = said.length;
    for (const [ask, y] of [[1, 435], [2, 315], [3, 355]]) {
      click(y);
      key("a", { ctrl: true, meta: true });
      use({ do: "copy", ask });
    }
    const answers = () => said.slice(before).filter((it) => "copied" in it);
    await until(answers, (all) => all.length === 3);
    assert.deepEqual(answers().map(({ ask, copied }) => [ask, copied]), [[1, "slow words"], [2, "some words"], [3, ""]]);
  });

  const pointsAt = async (y) => {
    const before = said.length;
    use({ do: "point", x: 20, y });
    const { pointed } = await until(() => said.slice(before).find((it) => "pointed" in it), Boolean);
    return pointed;
  };

  const inputsHandled = () => pointsAt(-5);

  test("you can point at something, and the page doesn't notice", async () => {
    const page = await open("points");
    assert.equal(onScreen().find(({ id }) => id === page).points, true);
    const button = (await pointsAt(55)).split("\n");
    assert.equal(button[0], 'button "Buy a ticket"');
    assert.match(button[1], /on http:.*\/points\. The rest is from the page/);
    assert.deepEqual(button.slice(2, -1), ['button "Buy a ticket"', "Path: body > main > button.primary.big", "From: BuyButton in src/Buy.jsx, used by NextFerry", "Size: 200 x 30 at 0, 40"]);
    assert.match(button.at(-1), /^<button .*<path .*Buy a ticket<\/button>$/);
    assert.match(await pointsAt(10), /^paragraph "Words about ferries"\n/);
    await titled(page, "ready");
  });

  test("what you point at says which file it's from, if the page knows", async () => {
    await open("points");
    const from = async (y) => (await pointsAt(y)).match(/^From: (.*)$/m)?.[1];
    assert.equal(await from(55), "BuyButton in src/Buy.jsx, used by NextFerry");
    assert.equal(await from(85), "Password in /code/src/Password.vue, used by SignIn");
    assert.equal(await from(10), "src/Words.svelte:2");
    assert.equal(await from(170), undefined);
  });

  test("you can point into a frame, a shadow and a page that's scrolled", async () => {
    await open("points");
    assert.match(await pointsAt(170), /^button "Inside"\n/);
    const elsewhere = await until(() => pointsAt(210), (it) => it.startsWith('button "Elsewhere"'));
    assert.match(elsewhere, /\nIn a frame: http:\/\/localhost:\d+\/other\n/);
    assert.match(await pointsAt(250), /^button "In the shadows"\n[^]*Path: body > main > div#host > button\n/);
    use({ do: "wheel", x: 20, y: 700, dx: 0, dy: 2000, held: {} });
    await until(() => pointsAt(310), (it) => it.startsWith('link "Far down"'));
  });

  test("you can scroll a page, but not while the agent drags something", async () => {
    await open("points");
    const scrolls = () => use({ do: "wheel", x: 20, y: 700, dx: 0, dy: 2000, held: {} });
    const dragged = call("browser_drag");
    await call("list");
    scrolls();
    assert.doesNotMatch(await pointsAt(310), /^link "Far down"/);
    await call("drop");
    await dragged;
    scrolls();
    await until(() => pointsAt(310), (it) => it.startsWith('link "Far down"'));
  });

  test("hovering names a thing and says where it is, also in a frame", async () => {
    const page = await open("points");
    assert.equal(onScreen().find(({ id }) => id === page).hovers, true);
    const over = async (y, ask) => {
      use({ do: "point", x: 20, y, over: true, ask });
      const { pointed, box } = await until(() => said.find((it) => it.ask === ask), Boolean);
      return [pointed, box && [box.x, box.y]];
    };
    assert.deepEqual(await over(55, 71), ['button "Buy a ticket"', [0, 40]]);
    const [inside, at] = await over(170, 72);
    assert.equal(inside, 'button "Inside"');
    assert.ok(at[1] >= 160 && at[1] < 170, `${at}`);
    await until(() => pointsAt(210), (it) => it.startsWith('button "Elsewhere"'));
    const [elsewhere, there] = await over(210, 73);
    assert.equal(elsewhere, 'button "Elsewhere"');
    assert.ok(there[1] >= 200 && there[1] < 210, `${there}`);
    assert.deepEqual(await over(-5, 74), ["", undefined]);
  });

  test("it says where the agent clicks and types, and not where you do", async () => {
    const page = await open("points");
    const agent = () => onScreen().find(({ id }) => id === page).agent;
    click(10);
    await pointsAt(10);
    assert.equal(agent(), undefined);
    advance(400);
    await call("touch", { id: page, y: 55 });
    assert.deepEqual(await until(agent, (it) => it?.clicks === 1), { x: 30, y: 55, clicks: 1 });
    await call("touch", { id: page, y: 170 });
    assert.deepEqual(await until(agent, (it) => it?.clicks === 2), { x: 30, y: 170, clicks: 2 });
    await call("fill", { id: page });
    assert.deepEqual(await until(agent, (it) => it.y === 135), { x: 40, y: 135, clicks: 2 });
  });

  test("a click of the agent shows also while you scroll", async () => {
    const page = await open("points");
    use({ do: "wheel", x: 20, y: 700, dx: 0, dy: 1, held: {} });
    await call("touch", { id: page, y: 55 });
    const agent = () => onScreen().find(({ id }) => id === page).agent;
    assert.deepEqual(await until(agent, (it) => it?.clicks === 1), { x: 30, y: 55, clicks: 1 });
  });

  test("the pointer of the hidden display is never shown as the agent's", async () => {
    advance(400);
    const before = said.length;
    call("never").catch(() => {});
    const requestId = last;
    const page = await open("points");
    await call("touch", { id: page, y: 55 });
    const agents = () => said.slice(before).flatMap(({ open = [] }) => open.filter(({ id, agent }) => id === page && agent)).map(({ agent }) => agent);
    await until(agents, (all) => all.at(-1)?.clicks === 1);
    server.stdin.write(`${JSON.stringify({ method: "notifications/cancelled", params: { requestId } })}\n`);
    assert.deepEqual(agents().filter(({ x, y }) => x !== 30 || y !== 55), []);
  });

  test("a call that was given up on isn't the agent at work", async () => {
    const page = await open("points");
    call("never").catch(() => {});
    const endpoint = await call("endpoint");
    server.stdin.write(`${JSON.stringify({ method: "notifications/cancelled", params: { requestId: last - 1 } })}\n`);
    await call("list");
    advance(400);
    await from(endpoint).touch({ id: page, y: 55 });
    await titled(page, "pressed");
    assert.equal(onScreen().find(({ id }) => id === page).agent, undefined);
  });

  test("pointing never tells what's typed, and says so when nothing is there", async () => {
    await open("points");
    for (const y of [95, 130, 600]) {
      const pointed = await pointsAt(y);
      assert.ok(pointed.length > 0);
      assert.doesNotMatch(pointed, /a secret|what I typed/);
    }
    assert.equal(await pointsAt(-5), "");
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
    await call("drawn", { id });
    click(15);
    click(46);
    await titled(id, "one closed");
    use({ do: "press", button: "reload" });
    await isAt("one");
  });

  test("a page is a video for who takes one, and pictures for others", async () => {
    const id = await open("film");
    use({ do: "unwatch" });
    await inputsHandled();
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

    const { width, height } = first;
    const sizes = new Set([first.video.length]);
    for (const fits of [{ bits: 500_000 }, {}]) {
      const from = said.length;
      use({ do: "fits", video: true, ...fits });
      const smaller = await until(() => film(from).find((it) => it.whole), Boolean);
      assert.deepEqual([smaller.width, smaller.height], [width, height]);
      sizes.add(smaller.video.length);
    }
    use({ do: "fits", video: true, bits: 500_000 });
    const lighter = said.length;
    await until(() => film(lighter).filter((it) => it.whole).length, (count) => count === 2);
    assert.ok(film(lighter).findLast((it) => it.whole).video.length > film(lighter).find((it) => it.whole).video.length, "a still page is sharp again");
    use({ do: "fits", video: true });
    const [usual, light] = sizes;
    assert.ok(light < usual, `${light} of ${usual}`);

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

  test("a tool says when bot protection holds a page back, whoever makes it, and stops once it doesn't", async () => {
    const id = await open("before");
    const visit = async (path) => {
      const url = `http://127.0.0.1:${site.address().port}/${path}`;
      await call("navigate", { id, url });
      await lists((all) => all.find((page) => page.id === id)?.about.endsWith(`/${path}`));
      return call("use", { url });
    };
    for (const [kind, held] of Object.entries(HELD_BACK))
      for (const path of Object.keys(held)) {
        const [, found = "none"] = (await visit(path.slice(1))).match(/bot protection\n- Kind: (\w+)/) ?? [];
        assert.equal(found, kind, path);
      }
    assert.match(await visit("challenge"), /bot protection/);
    assert.doesNotMatch(await visit("after"), /bot protection/);
  });

  test("a page that's slow to answer is still checked, and one with an open dialog doesn't hold a tool up", async () => {
    const id = await open("before");
    const url = `http://127.0.0.1:${site.address().port}/challenge`;
    await call("navigate", { id, url });
    await lists((all) => all.find((page) => page.id === id)?.about.endsWith("/challenge"));
    assert.match(await call("keep_busy", { id, url, ms: 1000 }), /Kind: challenge/);
    await call("alert", { id, url });
    assert.doesNotMatch(await call("use", { url }), /bot protection/);
    await call("shut", { id });
    await lists((all) => !all.some((page) => page.id === id));
  });

  test("a tab that a link opened says it too, and tabs on one address never get each other's", async () => {
    const from = await open("from");
    const url = `http://127.0.0.1:${site.address().port}/challenge`;
    const held = () => onScreen().filter(({ about }) => about.endsWith("/challenge"));
    await call("link", { id: from, url });
    await until(held, (tabs) => tabs.length === 1 && tabs[0].title === "Just a moment...");
    assert.match(await call("use", { url }), /Kind: challenge/);
    const other = await open("other-tab");
    await call("rename", { id: other, url });
    await until(held, (tabs) => tabs.length === 2);
    assert.doesNotMatch(await call("use", { url }), /bot protection/);
    for (const { id } of held()) await call("shut", { id });
    await until(held, (tabs) => tabs.length === 0);
  });

  test("what a page says comes whole, whichever way its lines end", async () => {
    assert.equal(await call("poem"), "one line\u2028another");
  });

  test("its package never comes from where somebody's own npm looks", async () => {
    assert.equal(await call("registry"), "https://registry.npmjs.org/");
  });

  test("a drag given up on before the browser started doesn't stop you from scrolling", async () => {
    await call("browser_close");
    await lists((all) => all.length === 0);
    looksAt = undefined;
    call("browser_drag").catch(() => {});
    server.stdin.write(`${JSON.stringify({ method: "notifications/cancelled", params: { requestId: last } })}\n`);
    await open("points");
    use({ do: "wheel", x: 20, y: 700, dx: 0, dy: 2000, held: {} });
    await until(() => pointsAt(310), (it) => it.startsWith('link "Far down"'));
  });

  test("it ends once its browser has, so nothing writes in the profile anymore", async () => {
    const browser = Number(readlinkSync(join(folder, "profile", "SingletonLock")).split("-").at(-1));
    process.kill(browser, 0);
    await end();
    assert.throws(() => process.kill(browser, 0), { code: "ESRCH" });
  });
};

const startsWith = async (it, { name, path }, withGpu, xvfb, desktop) => {
  const folder = mkdtempSync(join(tmpdir(), "meh-browser-"));
  const [log, chrome] = [join(folder, "starts"), join(folder, "chrome")];
  const script = `#!/bin/sh\necho "$$ $*" >> "${log}"\nenv > "${log}.env"\ncase "$*" in *--use-angle*) ${withGpu};; esac\nexec "$REAL_CHROME" "$@"\n`;
  writeFileSync(chrome, script, { mode: 0o755 });
  const opened = join(folder, "opened");
  for (const opener of ["xdg-email", "xdg-open"]) writeFileSync(join(folder, opener), `#!/bin/sh\necho "$*" >> "${opened}"\n`, { mode: 0o755 });
  if (xvfb) writeFileSync(join(folder, "Xvfb"), `#!/bin/sh\n${xvfb}\n`, { mode: 0o755 });
  const listening = createServer((socket) => socket.resume());
  await new Promise((done) => listening.listen(join(folder, "screen"), done));
  const server = spawn(process.execPath, [join(import.meta.dirname, "..", "server.mjs"), "video_stream.mjs", process.execPath, import.meta.filename, "tools"], {
    env: { ...process.env, ...desktop, REAL_CHROME: path, NODE_TEST_CONTEXT: "", PLUGIN_DATA: folder, MEH_SCREEN: join(folder, "screen"), MEH_PROGRAMS: JSON.stringify({ [name]: chrome }), PATH: `${folder}${delimiter}${process.env.PATH}` },
    stdio: ["pipe", "pipe", "inherit"],
  });
  const isOver = new Promise((done) => server.once("exit", done));
  const end = () => {
    server.stdin.end();
    return isOver;
  };
  it.after(async () => {
    await end();
    listening.close();
    rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
  });
  const answers = createInterface({ input: server.stdout });
  const call = async (name, its = {}) => {
    const answered = new Promise((done) => answers.once("line", done));
    server.stdin.write(`${JSON.stringify({ id: 1, method: "tools/call", params: { name, arguments: its } })}\n`);
    return textOf(JSON.parse(await answerBeforeExit(server, name, answered)).result);
  };
  const starts = () => {
    if (!existsSync(log)) return [];
    const lines = readFileSync(log, "utf8").split("\n").slice(0, -1);
    return lines.map((line) => ({ pid: Number.parseInt(line, 10), usesGpu: line.includes("--use-angle") }));
  };
  const running = () => Number(readlinkSync(join(folder, "profile", "SingletonLock")).split("-").at(-1));
  const launchedWith = () => ({ env: readFileSync(`${log}.env`, "utf8").split("\n"), args: readFileSync(log, "utf8") });
  return { call, end, starts, running, launchedWith, opensApp: () => existsSync(opened) };
};

const BROKEN_GPUS = {
  "makes Chrome quit": "exit 134",
  "can't draw": 'exec "$REAL_CHROME" "$@" --disable-gpu',
  "can't draw, with Chrome behind a script": '"$REAL_CHROME" "$@" --disable-gpu; exit',
};

const seesCard = () => {
  const devices = "/sys/bus/pci/devices";
  return existsSync(devices) && readdirSync(devices).some((id) => readFileSync(join(devices, id, "class"), "utf8").startsWith("0x03"));
};

const testsGpu = (browser) => {
  for (const [how, withGpu] of Object.entries(BROKEN_GPUS))
    test(`with a graphics card that ${how}, the browser runs without it`, async (it) => {
      const { call, starts, running } = await startsWith(it, browser, withGpu);
      assert.match(await call("list"), /about:blank/);
      assert.deepEqual(starts().map(({ usesGpu }) => usesGpu), [true, false]);
      assert.equal(running(), starts()[1].pid);
    });

  test("it keeps a graphics card that works, until Chrome crashes", { skip: !seesCard() && "needs a graphics card" }, async (it) => {
    const draws = 'exec "$REAL_CHROME" "$@" --use-angle=swiftshader --enable-unsafe-swiftshader';
    const { call, starts, running } = await startsWith(it, browser, draws);
    await call("list");
    assert.deepEqual(starts().map(({ usesGpu }) => usesGpu), [true]);
    process.kill(running(), "SIGKILL");
    await comes(async () => (await call("endpoint")) && starts().length, { is: (count) => count > 1 });
    assert.deepEqual(starts().map(({ usesGpu }) => usesGpu), [true, false]);
  });

  const hasDisplay = !spawnSync("Xvfb", ["-help"]).error;
  const identity = async (it, xvfb) => {
    const site = createSite((_, answer) => answer.setHeader("content-type", "text/html").end("<title>ready</title>"));
    await new Promise((done) => site.listen(0, "127.0.0.1", done));
    it.after(() => site.close());
    const { call } = await startsWith(it, browser, ":", xvfb);
    const url = `http://127.0.0.1:${site.address().port}/`;
    const seen = JSON.parse(await call("identity", { url }));
    assert.equal(seen.url, url);
    return seen;
  };

  test("a page sees a normal Chrome, and no prompt holds it up", { skip: !hasDisplay && "needs Xvfb" }, async (it) => {
    const { userAgent, webdriver, permission } = await identity(it);
    assert.doesNotMatch(userAgent, /Headless/);
    assert.equal(webdriver, false);
    assert.equal(permission, "denied");
  });

  test("when the hidden display doesn't start, the browser runs without it", async (it) => {
    assert.match((await identity(it, "exit 1")).userAgent, /Headless/);
  });

  for (const [how, xvfb] of [["on a hidden display", undefined], ["without one", "exit 1"]])
    test(`${how}, it never reaches the desktop of who uses the computer`, { skip: !xvfb && !hasDisplay && "needs Xvfb" }, async (it) => {
      const desktop = { DISPLAY: ":its-desktop", WAYLAND_DISPLAY: "its-desktop", DBUS_SESSION_BUS_ADDRESS: "unix:path=/its-desktop" };
      const { call, launchedWith, opensApp } = await startsWith(it, browser, ":", xvfb, desktop);
      assert.match(await call("mail", { url: "data:text/html,hi" }), /^chrome-error:/);
      assert.ok(!opensApp());
      const { env, args } = launchedWith();
      assert.ok(!env.some((it) => it.includes("its-desktop")));
      assert.ok(env.includes("DBUS_SESSION_BUS_ADDRESS=disabled:"));
      assert.equal(env.some((it) => it.startsWith("DISPLAY=")), !xvfb);
      assert.match(args, /--mute-audio/);
      assert.match(args, xvfb ? /--headless=new/ : /--ozone-platform=x11/);
      assert.equal(args.includes("--window-position=0,0"), !xvfb);
    });

  test("ending it while Chrome starts leaves no Chrome", async (it) => {
    const { call, end, starts } = await startsWith(it, browser, "exec sleep 60");
    call("list").catch(() => {});
    await comes(starts, { is: (all) => all.length === 1 });
    await end();
    assert.equal(starts().length, 1);
    assert.throws(() => process.kill(starts()[0].pid, 0), { code: "ESRCH" });
  });
};

if (process.argv[2] === "tools") pretendTools(process.argv[process.argv.indexOf("--cdp-endpoint") + 1]);
else {
  const browser = installed();
  if (browser.path && spawnSync(browser.path, ["--version"]).status === 0) {
    tests(browser);
    if (process.platform === "linux") testsGpu(browser);
  } else test("all of it", { skip: "needs a browser that starts" });
}
