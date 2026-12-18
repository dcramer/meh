import { spawn } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { connect, createServer } from "node:net";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";
import { createInterface } from "node:readline";

const IDLE_MS = 10 * 60 * 1000;
const STARTS_WITHIN_MS = 20_000;
const IS_MAC = process.platform === "darwin";
const SIZE = { width: 1280, height: 800 };
const NAMES = [
  "google-chrome-stable",
  "google-chrome",
  "microsoft-edge-stable",
  "microsoft-edge",
  "brave-browser",
  "chromium",
  "chromium-browser",
];
const APPS = ["Google Chrome", "Microsoft Edge", "Brave Browser", "Chromium"];
const CODES = {
  Backspace: 8,
  Tab: 9,
  Enter: 13,
  Escape: 27,
  " ": 32,
  PageUp: 33,
  PageDown: 34,
  End: 35,
  Home: 36,
  ArrowLeft: 37,
  ArrowUp: 38,
  ArrowRight: 39,
  ArrowDown: 40,
  Insert: 45,
  Delete: 46,
};
const COMMANDS = { a: "selectAll", c: "copy", x: "cut", z: "undo" };

const data = process.env.PLUGIN_DATA;
const [command, ...args] = process.argv.slice(2);

const found = () => {
  if (IS_MAC) {
    const folders = ["/Applications", join(homedir(), "Applications")];
    const all = APPS.flatMap((app) => folders.map((folder) => join(folder, `${app}.app/Contents/MacOS/${app}`)));
    return all.find(existsSync);
  }
  const folders = process.env.PATH.split(delimiter);
  return NAMES.flatMap((name) => folders.map((folder) => join(folder, name))).find(existsSync);
};

const freePort = () =>
  new Promise((done, failed) => {
    const server = createServer().once("error", failed);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });

const port = await freePort();
const at = `http://127.0.0.1:${port}`;

const screen = connect(process.env.MEH_SCREEN);
const show = (message) => screen.write(`${JSON.stringify(message)}\n`);
screen.on("error", () => {});

let chrome;
let page;
let isWatched = false;
let wantsNext = true;
let unanswered;
let lastUsed = Date.now();

const devtools = (url) =>
  new Promise((done, failed) => {
    const socket = new WebSocket(url);
    const waiting = new Map();
    let last = 0;
    const link = {
      hears: () => {},
      close: () => socket.close(),
      ask: (method, params = {}, sessionId) =>
        new Promise((done, failed) => {
          last += 1;
          waiting.set(last, { done, failed });
          socket.send(JSON.stringify({ id: last, method, params, sessionId }));
        }),
    };
    socket.onopen = () => done(link);
    socket.onerror = () => failed(new Error("the browser didn't answer"));
    socket.onclose = () => {
      for (const { failed } of waiting.values()) failed(new Error("the browser closed"));
    };
    socket.onmessage = ({ data }) => {
      const { id, result, error, method, params, sessionId } = JSON.parse(data);
      if (!id) return link.hears(method, params, sessionId);
      const asked = waiting.get(id);
      waiting.delete(id);
      if (error) asked?.failed(new Error(error.message));
      else asked?.done(result);
    };
  });

const quietly = (asked) => asked?.catch(() => {});

const words = (url) => {
  const its = URL.parse(url);
  if (!its?.host) return "New page";
  return `${its.host}${its.pathname === "/" ? "" : its.pathname}`;
};

const cast = (link) => {
  unanswered = undefined;
  wantsNext = true;
  const how = { format: "jpeg", quality: 75, maxWidth: SIZE.width * 2, maxHeight: SIZE.height * 2 };
  return quietly(link.ask("Page.startScreencast", how, page?.session));
};

const follow = async (link, target) => {
  const before = page;
  page = { target, session: undefined };
  const its = page;
  if (before?.session) quietly(link.ask("Target.detachFromTarget", { sessionId: before.session }));
  const { sessionId } = await link.ask("Target.attachToTarget", { targetId: target, flatten: true });
  if (page !== its) return;
  page.session = sessionId;
  await link.ask("Page.enable", {}, sessionId);
  if (isWatched) await cast(link);
};

const hears = (link) => {
  const pages = new Map();
  return (method, params, session) => {
    const its = params.targetInfo;
    if (method === "Page.screencastFrame" && session === page?.session) {
      const { deviceWidth: width, deviceHeight: height } = params.metadata;
      unanswered = params.sessionId;
      show({ picture: params.data, width: Math.round(width), height: Math.round(height) });
      if (wantsNext) next(link);
    } else if (method === "Target.targetDestroyed") {
      pages.delete(params.targetId);
      const left = [...pages.keys()].at(-1);
      if (page?.target !== params.targetId) return;
      page = undefined;
      if (left) {
        show({ says: words(pages.get(left)) });
        quietly(follow(link, left));
      }
    } else if (its?.type === "page") {
      const isMoved = pages.get(its.targetId) !== its.url;
      pages.set(its.targetId, its.url);
      if (!isMoved) return;
      show({ says: words(its.url) });
      if (page?.target !== its.targetId) quietly(follow(link, its.targetId));
    }
  };
};

const next = (link) => {
  if (unanswered === undefined) {
    wantsNext = true;
    return;
  }
  wantsNext = false;
  quietly(link.ask("Page.screencastFrameAck", { sessionId: unanswered }, page?.session));
  unanswered = undefined;
};

const start = async () => {
  const program = found();
  if (!program) throw new Error("This device has no Chrome, Edge, Brave or Chromium. Install one, then try again.");
  const profile = join(data, "profile");
  mkdirSync(profile, { recursive: true });
  const its = spawn(
    program,
    [
      "--headless=new",
      `--remote-debugging-port=${port}`,
      `--user-data-dir=${profile}`,
      `--window-size=${SIZE.width},${SIZE.height}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--password-store=basic",
      "--use-mock-keychain",
      "about:blank",
    ],
    { stdio: ["ignore", "ignore", "pipe"] },
  );
  let said = "";
  its.stderr.on("data", (more) => (said = `${said}${more}`.slice(-2000)));
  let isOver = false;
  its.once("error", (error) => {
    said = error.message;
    isOver = true;
  });
  its.once("exit", () => {
    isOver = true;
    if (chrome?.its !== its) return;
    chrome = undefined;
    page = undefined;
    show({ says: null });
  });
  const by = Date.now() + STARTS_WITHIN_MS;
  while (!isOver && Date.now() < by) {
    const known = await fetch(`${at}/json/version`).catch(() => undefined);
    if (!known?.ok) {
      await new Promise((done) => setTimeout(done, 50));
      continue;
    }
    const link = await devtools((await known.json()).webSocketDebuggerUrl);
    link.hears = hears(link);
    await link.ask("Target.setDiscoverTargets", { discover: true });
    return { its, link };
  }
  its.kill("SIGKILL");
  throw new Error(`The browser didn't start. ${said.trim()}`);
};

let starting;
const ready = async () => {
  if (chrome) return;
  starting ??= start().finally(() => (starting = undefined));
  chrome = await starting;
};

const isMain = (held) => (IS_MAC ? held.meta || held.ctrl : held.ctrl || held.meta);

const bits = (held) => {
  const main = isMain(held);
  const [ctrl, meta] = IS_MAC ? [false, main] : [main, false];
  return (held.alt ? 1 : 0) | (ctrl ? 2 : 0) | (meta ? 4 : 0) | (held.shift ? 8 : 0);
};

const MOUSE = { down: "mousePressed", up: "mouseReleased", moved: "mouseMoved" };
const BUTTONS = { left: 1, right: 2, middle: 4 };

const inputs = {
  mouse: ({ is, x, y, button, clicks, held }) => {
    const buttons = is === "up" ? 0 : (BUTTONS[button] ?? 0);
    const about = { type: MOUSE[is], x, y, button: button ?? "none", buttons, clickCount: clicks, modifiers: bits(held) };
    return [["Input.dispatchMouseEvent", about]];
  },
  wheel: ({ x, y, dx, dy, held }) => [
    ["Input.dispatchMouseEvent", { type: "mouseWheel", x, y, deltaX: dx, deltaY: dy, modifiers: bits(held) }],
  ],
  key: ({ key, text, held }) => {
    const code = CODES[key] ?? (/^[a-z0-9]$/i.test(key) ? key.toUpperCase().charCodeAt(0) : 0);
    const about = { key, modifiers: bits(held), windowsVirtualKeyCode: code, nativeVirtualKeyCode: code };
    const does = isMain(held) ? COMMANDS[key.toLowerCase()] : undefined;
    return [
      ["Input.dispatchKeyEvent", { ...about, type: text ? "keyDown" : "rawKeyDown", text, commands: does ? [does] : [] }],
      ["Input.dispatchKeyEvent", { ...about, type: "keyUp" }],
    ];
  },
  text: ({ text }) => [["Input.insertText", { text }]],
};

createInterface({ input: screen }).on("line", (line) => {
  const { do: what, ...about } = JSON.parse(line);
  const link = chrome?.link;
  lastUsed = Date.now();
  if (what === "watch" || what === "unwatch") {
    isWatched = what === "watch";
    if (!link || !page?.session) return;
    if (isWatched) cast(link);
    else quietly(link.ask("Page.stopScreencast", {}, page.session));
  } else if (what === "next") {
    if (link) next(link);
  } else if (link && page?.session) {
    for (const [method, params] of inputs[what]?.(about) ?? []) quietly(link.ask(method, params, page.session));
  }
});

const tools = spawn(command, [...args, "--cdp-endpoint", at, "--output-dir", join(data, "output")], {
  stdio: ["pipe", "inherit", "inherit"],
});

const end = () => {
  chrome?.its.kill();
  tools.kill();
  process.exit();
};
tools.once("error", (error) => {
  console.error(`${command} didn't start: ${error.message}`);
  end();
});
tools.once("exit", end);
for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) process.once(signal, end);

createInterface({ input: process.stdin })
  .on("line", async (line) => {
    const { id, method } = JSON.parse(line);
    if (method === "tools/call") {
      lastUsed = Date.now();
      try {
        await ready();
      } catch ({ message }) {
        const result = { content: [{ type: "text", text: message }], isError: true };
        return process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, result })}\n`);
      }
    }
    tools.stdin.write(`${line}\n`);
  })
  .on("close", end);

setInterval(() => {
  if (chrome && !isWatched && Date.now() - lastUsed > IDLE_MS) chrome.its.kill();
}, 30_000);
