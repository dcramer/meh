import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { connect, createServer } from "node:net";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { canFilm, film } from "./video_stream.mjs";

const IDLE_MS = 10 * 60 * 1000;
const STARTS_WITHIN_MS = 20_000;
const GPU_ANSWERS_WITHIN_MS = 5_000;
const GPU_FLAGS = ["--enable-features=Vulkan", "--use-angle=gl-egl"];
const DISPLAY_STARTS_WITHIN_MS = 5_000;
const DISPLAY_SIZE = "3840x2160x24";
const CLOSES_WITHIN_MS = 2_000;
const FRAMES_ANSWER_WITHIN_MS = 300;
const POINTS_WITHIN_MS = 1500;
const MOVES_EVERY_MS = 30;
const BLOCK_CHECKED_WITHIN_MS = 5_000;
const ACCESS_NOTES = {
  challenge: `### Access
- Blocked by: the site's bot protection
- Kind: challenge, which can pass by itself
- Next: wait up to 15 seconds once. If it's still here, don't retry. Use another source, or ask the person to try it in the browser's live screen.`,
  refusal: `### Access
- Blocked by: the site's bot protection
- Kind: refused
- Next: don't retry. Use another source, or ask the person for what you need.`,
};
const TOLD_WITHIN_MS = 300;
const DRAGS_WITHIN_MS = 10_000;
const LONGEST_NAME = 40;
const LONGEST_FACT = 1000;
const IS_MAC = process.platform === "darwin";
const SIZE = { width: 1280, height: 800 };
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

const NOT_THEIR_NPM_SETTINGS = {
  npm_config_registry: "https://registry.npmjs.org/",
  npm_config_min_release_age: "0",
  npm_config_ignore_scripts: "true",
  npm_config_update_notifier: "false",
};

const WORLD = "meh";


const inPage = () => {
  const isMac = navigator.platform.startsWith("Mac");
  const tell = (what) => globalThis.meh(JSON.stringify(what));

  let title;
  const titled = () => {
    if (document.title === title) return;
    title = document.title;
    tell({ title });
  };
  const follow = () => {
    titled();
    if (document.head) new MutationObserver(titled).observe(document.head, { childList: true, characterData: true, subtree: true });
  };
  if (window === top) {
    if (document.readyState === "loading") addEventListener("DOMContentLoaded", follow);
    else follow();
  }

  if (globalThis.isListening) return;
  globalThis.isListening = true;
  let open;

  const close = () => {
    if (!open) return;
    open.box.remove();
    open = undefined;
    tell({ list: false });
  };
  globalThis.close = close;

  const mark = (at) => {
    if (open.at === at) return;
    open.rows.get(open.at)?.classList.remove("at");
    open.at = at;
    const row = open.rows.get(at);
    row?.classList.add("at");
    row?.scrollIntoView({ block: "nearest" });
  };

  const choose = () => {
    const { select, at } = open;
    close();
    if (at < 0 || at === select.selectedIndex) return;
    select.selectedIndex = at;
    select.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    select.dispatchEvent(new Event("change", { bubbles: true }));
  };

  const show = (select) => {
    const its = getComputedStyle(select);
    const box = document.createElement("div");
    box.popover = "manual";
    box.ariaHidden = "true";
    const root = box.attachShadow({ mode: "closed" });
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(`
      div { padding: 3px 10px; white-space: pre; border-radius: 3px; }
      .head { font-weight: bold; }
      .in { padding-left: 22px; }
      .off { opacity: 0.5; }
      .at { background: Highlight; color: HighlightText; }
      hr { margin: 4px 0; border: 0; border-top: 1px solid; opacity: 0.3; }
    `);
    root.adoptedStyleSheets = [sheet];
    const rows = new Map();
    const add = (text, names) => {
      const row = document.createElement("div");
      row.textContent = text || " ";
      row.className = names.filter(Boolean).join(" ");
      root.append(row);
      return row;
    };
    const hides = (it) => it.hidden || getComputedStyle(it).display === "none";
    for (const it of select.querySelectorAll("option, optgroup, hr")) {
      const group = it.parentElement.closest("optgroup");
      if (hides(it) || (group && hides(group))) continue;
      if (it.localName === "hr") root.append(document.createElement("hr"));
      else if (it.localName === "optgroup") add(it.label, ["head", it.disabled && "off"]);
      else {
        const isOff = it.disabled || group?.disabled;
        const row = add(it.label, [group && "in", isOff && "off"]);
        if (!isOff) rows.set(it.index, row);
      }
    }
    const around = select.getBoundingClientRect();
    const style = {
      all: "initial",
      position: "fixed",
      inset: "auto",
      left: `${Math.max(0, around.left)}px`,
      "min-width": `${around.width}px`,
      "max-width": `${innerWidth - Math.max(0, around.left)}px`,
      "box-sizing": "border-box",
      padding: "4px",
      "overflow-x": "hidden",
      "overflow-y": "auto",
      "scrollbar-width": "thin",
      "overscroll-behavior": "contain",
      border: "1px solid GrayText",
      "border-radius": "6px",
      "box-shadow": "0 4px 16px rgb(0 0 0 / 0.3)",
      background: "Field",
      color: "FieldText",
      cursor: "default",
      font: its.font,
      direction: its.direction,
      "color-scheme": its.colorScheme,
    };
    const put = (all) => Object.entries(all).forEach(([name, value]) => box.style.setProperty(name, value, "important"));
    put(style);
    (select.closest("dialog") ?? document.documentElement).append(box);
    box.showPopover();
    const [above, below] = [around.top - 8, innerHeight - around.bottom - 8];
    const wants = Math.min(400, box.offsetHeight);
    const isBelow = wants <= below || below >= above;
    put({
      [isBelow ? "top" : "bottom"]: `${isBelow ? around.bottom + 2 : innerHeight - around.top + 2}px`,
      "max-height": `${Math.min(400, Math.max(60, isBelow ? below : above))}px`,
    });
    if (box.scrollHeight > box.clientHeight) put({ "overflow-y": "scroll" });
    open = { select, box, root, rows, at: undefined, typed: "", typedAt: 0 };
    mark(select.selectedIndex);
    tell({ list: true });
  };

  const opens = (event) => {
    const it = event.composedPath()[0];
    if (event.defaultPrevented || !event.isTrusted || it?.localName !== "select") return;
    if (it.multiple || it.size > 1 || it.matches(":disabled") || getComputedStyle(it).appearance === "base-select") return;
    event.preventDefault();
    it.focus({ preventScroll: true });
    show(it);
  };

  const step = (by) => {
    const all = [...open.rows.keys()];
    const now = all.indexOf(open.at);
    mark(all[Math.min(all.length - 1, Math.max(0, now + by))] ?? -1);
  };

  const finds = (letter) => {
    const isNew = Date.now() - open.typedAt > 1000;
    open.typed = (isNew ? "" : open.typed) + letter.toLowerCase();
    open.typedAt = Date.now();
    const all = [...open.rows.keys()];
    const from = all.indexOf(open.at) + (isNew ? 1 : 0);
    const starts = (at) => open.select.options[at].label.trim().toLowerCase().startsWith(open.typed);
    const found = [...all.slice(from), ...all.slice(0, from)].find(starts);
    if (found !== undefined) mark(found);
  };

  const KEYS = {
    ArrowDown: () => step(1),
    ArrowUp: () => step(-1),
    PageDown: () => step(10),
    PageUp: () => step(-10),
    Home: () => step(-Infinity),
    End: () => step(Infinity),
    Escape: close,
    Enter: choose,
    Tab: choose,
    " ": choose,
  };

  const stop = (event) => {
    event.preventDefault();
    event.stopImmediatePropagation();
  };

  const mouse = (event) => {
    if (!open) return;
    if (!event.composedPath().includes(open.box)) {
      if (event.type !== "mousedown") return;
      if (event.composedPath()[0] === open.select) stop(event);
      return close();
    }
    stop(event);
    const row = open.root.elementFromPoint(event.clientX, event.clientY);
    const at = [...open.rows].find(([, its]) => its === row)?.[0];
    if (at === undefined) return;
    mark(at);
    if (event.type === "click") choose();
  };
  for (const type of ["pointerdown", "pointerup", "pointermove", "mousedown", "mouseup", "mousemove", "click"]) {
    addEventListener(type, mouse, true);
  }

  const key = (event) => {
    if (!open || event.ctrlKey || event.metaKey) return;
    if (KEYS[event.key]) KEYS[event.key]();
    else if (event.key.length === 1) finds(event.key);
    if (event.key !== "Tab") stop(event);
  };
  addEventListener("keydown", key, true);
  addEventListener("scroll", (event) => event.target !== open?.box && close(), true);
  addEventListener("resize", close);

  addEventListener("mousedown", (event) => event.button === 0 && opens(event));
  addEventListener("keydown", (event) => {
    const isArrow = event.key === "ArrowDown" || event.key === "ArrowUp";
    if (event.key === " " || event.key === "F4" || (isArrow && (event.altKey || isMac))) opens(event);
  });

  const picked = (it) => {
    if (it?.localName !== "input" && it?.localName !== "textarea") return getSelection().toString();
    return it.type === "password" ? "" : it.value.slice(it.selectionStart ?? 0, it.selectionEnd ?? 0);
  };
  const copied = (event) => {
    const its = event.defaultPrevented ? event.clipboardData.getData("text/plain") : picked(event.composedPath()[0]);
    tell({ copied: its });
  };
  addEventListener("copy", copied);
  addEventListener("cut", copied);

  const inWhole = ({ x, y }) => {
    let its = window;
    for (; its.frameElement; its = its.parent) {
      const { left, top } = its.frameElement.getBoundingClientRect();
      x += left + its.frameElement.clientLeft;
      y += top + its.frameElement.clientTop;
    }
    return its === top ? { x, y } : undefined;
  };
  const worksAt = (at, clicks = false) => {
    const place = inWhole(at);
    if (place) tell({ at: place, clicks });
  };
  addEventListener("mousemove", (event) => event.isTrusted && worksAt(event), true);
  addEventListener("mousedown", (event) => event.isTrusted && worksAt(event, true), true);
  addEventListener(
    "input",
    (event) => {
      const { left, top, width, height } = event.composedPath()[0].getBoundingClientRect();
      worksAt({ x: left + Math.min(width / 2, 40), y: top + height / 2 });
    },
    true,
  );
};

const isUnder = function (x, y) {
  const deepest = (root, left, top) => {
    const it = root.elementFromPoint(x - left, y - top);
    if (!it || it === root.host) return undefined;
    if (it.shadowRoot) return deepest(it.shadowRoot, left, top) ?? it;
    if (!it.contentDocument) return it;
    const around = it.getBoundingClientRect();
    return deepest(it.contentDocument, left + around.left + it.clientLeft, top + around.top + it.clientTop) ?? it;
  };
  const around = (it, what) => {
    for (let at = it; at; at = at.getRootNode().host) {
      const found = at.closest(what);
      if (found) return found;
    }
  };
  const it = deepest(this, 0, 0);
  const uses =
    "button, a, label, input, textarea, select, summary, [role=button], [role=tab], [role=menuitem], [role=option]";
  return around(it, uses) ?? around(it, "svg") ?? it;
};

const itsFacts = function () {
  const MOST_HTML = 800;
  const MOST_WORDS = 200;
  const MOST_AROUND = 6;
  const LONGEST_VALUE = 100;
  const cut = (text, most) => (text.length > most ? `${text.slice(0, most - 1)}…` : text);
  const called = (it) => {
    const its = it.id ? `#${it.id}` : [...it.classList].slice(0, 2).map((name) => `.${name}`).join("");
    return `${it.localName}${its}`;
  };
  let html = "";
  let words = "";
  const write = (node) => {
    if (html.length > MOST_HTML) return;
    if (node.nodeType === Node.TEXT_NODE) {
      const text = node.data.replace(/\s+/g, " ");
      html += text;
      words += text;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const name = node.localName;
    const says = [...node.attributes].filter((its) => name !== "input" || its.name !== "value");
    html += `<${name}${says.map((its) => ` ${its.name}="${cut(its.value.replace(/\s+/g, " "), LONGEST_VALUE)}"`).join("")}>`;
    if (!["script", "style", "textarea"].includes(name) && !node.isContentEditable) node.childNodes.forEach(write);
    if (!["input", "img", "br", "hr", "meta", "link"].includes(name)) html += `</${name}>`;
    if (getComputedStyle(node).display !== "inline") words += " ";
  };
  write(this);
  const path = [];
  for (let at = this; at && at !== document.documentElement && path.length < MOST_AROUND; at = at.parentElement ?? at.getRootNode().host) {
    path.unshift(called(at));
  }
  const { left, top, width, height } = this.getBoundingClientRect();
  const area = { x: left, y: top, width, height };
  for (let its = this.ownerDocument.defaultView; its?.frameElement; its = its.parent) {
    const { left, top } = its.frameElement.getBoundingClientRect();
    area.x += left + its.frameElement.clientLeft;
    area.y += top + its.frameElement.clientTop;
  }
  const [w, h, x, y] = [width, height, left, top].map(Math.round);
  return {
    tag: this.localName,
    called: called(this),
    words: cut(words.replace(/\s+/g, " ").trim(), MOST_WORDS),
    path: path.join(" > "),
    size: `${w} x ${h} at ${x}, ${y}`,
    area,
    html: cut(html, MOST_HTML),
    place: this.ownerDocument.URL,
  };
};

const itsSource = function () {
  const MOST_AROUND = 3;
  const short = (file) => file.replace(/^.*\/\.\//, "").replace(/^https?:\/\/[^/]+\//, "").replace(/\?.*$/, "");
  const says = (names, file, line) => {
    const [first, ...around] = names;
    const others = around.filter(Boolean);
    const at = `${short(file)}${line ? `:${line}` : ""}`;
    const by = others.length ? `, used by ${others.join(", in ")}` : "";
    return first ? `${first} in ${at}${by}` : at;
  };
  const upFrom = (first, next, name) => {
    const names = [];
    for (let at = first; at && names.length < MOST_AROUND; at = next(at)) names.push(name(at));
    return names;
  };
  const inReact = (it) => {
    const key = Object.keys(it).find((name) => name.startsWith("__reactFiber$"));
    const fiber = key && it[key];
    if (!fiber) return;
    const names = upFrom(fiber._debugOwner, (at) => at._debugOwner, (at) => at.name ?? at.type?.displayName ?? at.type?.name);
    if (fiber._debugSource) return says(names, fiber._debugSource.fileName, fiber._debugSource.lineNumber);
    const lines = (fiber._debugStack?.stack ?? "").split("\n").slice(1);
    const files = lines.map((line) => line.match(/((?:https?|webpack-internal|file):\/\/.+?):\d+:\d+\)?$/)?.[1]);
    const file = files.find((file) => file && !/\/(node_modules|_next\/static|chunks)\//.test(file));
    return file && says(names, file);
  };
  const inVue = (it) => {
    const its = it.__vueParentComponent;
    if (!its?.type?.__file) return;
    const name = ({ type }) => type.__name ?? type.name ?? type.__file?.match(/([^/\\]+)\.vue$/)?.[1];
    return says(upFrom(its, (at) => at.parent, name), its.type.__file);
  };
  const inSvelte = (it) => {
    const loc = it.__svelte_meta?.loc;
    return loc && says([], loc.file, loc.line);
  };
  for (let at = this; at; at = at.parentElement ?? at.getRootNode().host) {
    const found = inReact(at) ?? inVue(at) ?? inSvelte(at);
    if (found) return found;
  }
};

const data = process.env.PLUGIN_DATA;
const [, command, ...args] = process.argv.slice(2);

const [CHROME] = Object.values(JSON.parse(process.env.MEH_PROGRAMS));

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
const pages = new Map();
const lists = new Map();
const frames = new Map();
let shown = "[]";
let lastUsed = Date.now();
let lastTouched = 0;
let lastScrolled = 0;
let lastCalled = 0;

const devtools = (url) =>
  new Promise((done, failed) => {
    const socket = new WebSocket(url);
    const waiting = new Map();
    let last = 0;
    const link = {
      hears: () => {},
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

const BLANK = "about:blank";
const PRESSES = [
  { id: "back", name: "Back in the browser", icon: "arrow-left" },
  { id: "reload", name: "Reload", icon: "rotate-cw" },
];

const quietly = (asked) => asked?.catch(() => {});

const words = (url) => {
  const its = URL.parse(url);
  if (!its?.host) return "New page";
  return `${its.host}${its.pathname === "/" ? "" : its.pathname}`;
};

const tell = () => {
  const open = [...pages.values()].filter(({ url }) => url !== BLANK);
  const all = open.map(({ id, title, url, used, agent }) => ({
    id,
    title: title || words(url),
    icon: "globe",
    about: words(url),
    address: url,
    buttons: PRESSES,
    video: chrome?.films ?? false,
    points: true,
    hovers: true,
    agent,
    used,
  }));
  const now = JSON.stringify(all);
  if (now === shown) return;
  shown = now;
  show({ open: all });
};

const isWatched = (page) => page.givesPictures || page.givesVideo;

const cast = async (link, page) => {
  page.unanswered = undefined;
  page.waiting = undefined;
  page.wantsNext = true;
  await quietly(link.ask("Page.stopScreencast", {}, page.session));
  if (!isWatched(page)) return;
  const how = { format: "jpeg", quality: 75, maxWidth: SIZE.width * 2, maxHeight: SIZE.height * 2 };
  return quietly(link.ask("Page.startScreencast", how, page.session));
};

const isOurs = async (link, session) => {
  const how = { autoAttach: true, waitForDebuggerOnStart: false, flatten: true, filter: [{ type: "iframe" }] };
  await Promise.all([
    link.ask("Target.setAutoAttach", how, session),
    link.ask("Page.enable", {}, session),
    link.ask("Runtime.enable", {}, session),
    link.ask("Runtime.addBinding", { name: "meh", executionContextName: WORLD }, session),
    link.ask(
      "Page.addScriptToEvaluateOnNewDocument",
      { source: `(${inPage})()`, worldName: WORLD, runImmediately: true },
      session,
    ),
  ]);
};

const opened = async (link, page) => {
  const { sessionId } = await link.ask("Target.attachToTarget", { targetId: page.id, flatten: true });
  page.session = sessionId;
  await isOurs(link, sessionId);
  page.isReady = true;
  await watches(link, page);
};

const watches = (link, page) => {
  if (page.givesVideo && !page.film) {
    page.film = film(link, {
      fits: page.fits,
      shows: (frame) => show({ screen: page.id, ...frame }),
      hasRoom: () => goesOn(link, page),
      fails: ({ message }) => {
        console.error(`The video of a page stopped: ${message}`);
        page.film = undefined;
      },
    });
  } else if (!page.givesVideo) {
    page.film?.close();
    page.film = undefined;
  }
  return cast(link, page);
};

const answerCopy = (copy, text) => {
  if (!copy?.page.pendingCopies.delete(copy)) return;
  show({ screen: copy.page.id, ask: copy.ask, copied: text });
};

const copySelection = async (link, page, { cut, ask }) => {
  const copy = { page, ask };
  (page.pendingCopies ??= new Set()).add(copy);
  const keys = inputs.key({ key: cut ? "x" : "c", held: { ctrl: true } });
  await Promise.allSettled(keys.map(([method, params]) => link.ask(method, params, page.session)));
  const handled = (session) => quietly(link.ask("Runtime.evaluate", { expression: "0" }, session));
  const inside = [...frames.values()].filter((frame) => frame.page === page);
  await Promise.all([
    handled(page.session),
    within(FRAMES_ANSWER_WITHIN_MS, Promise.all(inside.map(({ session }) => handled(session)))),
  ]);
  answerCopy(copy, "");
};

const closeLists = () => {
  const open = [...lists];
  lists.clear();
  const close = ([session, contextId]) =>
    quietly(chrome?.link.ask("Runtime.evaluate", { expression: "close()", contextId }, session));
  return Promise.all(open.map(close));
};

const pageOf = (session) => [...pages.values()].find((page) => page.session === session);
const pageAround = (session) => pageOf(session) ?? [...frames.values()].find((frame) => frame.session === session)?.page;

const agentIsAt = (page, { at, clicks }) => {
  const isAtWork = calls.size > 0 || Date.now() - lastCalled < TOLD_WITHIN_MS;
  if (!page || !isAtWork || Date.now() - lastTouched < TOLD_WITHIN_MS) return;
  if (!clicks && Date.now() - lastScrolled < TOLD_WITHIN_MS) return;
  const { agent } = page;
  page.agent = { ...at, clicks: (agent?.clicks ?? 0) + (clicks ? 1 : 0) };
  if (clicks) return tell();
  page.isMoving ??= setTimeout(() => {
    page.isMoving = undefined;
    tell();
  }, MOVES_EVERY_MS);
};

const dialogOf = (page) => (page.dialog ??= Promise.withResolvers());

const hears = (link) => (method, params, session) => {
  const its = params.targetInfo;
  if (method === "Page.screencastFrame") {
    const page = pageOf(session);
    if (!page) return;
    const { deviceWidth: width, deviceHeight: height } = params.metadata;
    page.unanswered = params.sessionId;
    const size = { width: Math.round(width), height: Math.round(height) };
    const picture = { screen: page.id, picture: params.data, ...size };
    if (page.film) {
      page.waiting = picture;
      givesPicture(page);
      page.film.takes({ data: params.data, ...size });
    } else if (page.givesPictures) {
      show(picture);
    }
    goesOn(link, page);
  } else if (method === "Runtime.bindingCalled") {
    const told = JSON.parse(params.payload);
    if (told.list) lists.set(session, params.executionContextId);
    else if (told.list === false) lists.delete(session);
    if (told.copied !== undefined) {
      const [oldest] = pageAround(session)?.pendingCopies ?? [];
      answerCopy(oldest, told.copied);
    }
    if (told.at) agentIsAt(pageOf(session), told);
    const page = told.title === undefined ? undefined : pageOf(session);
    if (page) {
      page.title = told.title.slice(0, 200);
      tell();
    }
  } else if (method === "Page.javascriptDialogOpening") {
    const page = pageOf(session);
    if (page) dialogOf(page).resolve();
  } else if (method === "Page.javascriptDialogClosed") {
    const page = pageOf(session);
    if (page) page.dialog = undefined;
  } else if (method === "Target.targetDestroyed") {
    pages.get(params.targetId)?.film?.close();
    if (pages.delete(params.targetId)) tell();
  } else if (its?.type === "iframe" && method === "Target.attachedToTarget") {
    frames.set(its.targetId, { session: params.sessionId, page: pageAround(session) });
    quietly(isOurs(link, params.sessionId));
  } else if (method === "Target.detachedFromTarget") {
    if (frames.get(params.targetId)?.session === params.sessionId) frames.delete(params.targetId);
  } else if (its?.type === "page" && method !== "Target.attachedToTarget") {
    const known = pages.get(its.targetId);
    const page = known ?? { id: its.targetId, wantsNext: true };
    if (page.url !== its.url) page.title = its.title;
    page.url = its.url;
    pages.set(page.id, page);
    tell();
    if (!known) quietly(opened(link, page));
  }
};

const givesPicture = (page) => {
  if (!page.waiting || !page.givesPictures || !page.wantsNext) return;
  show(page.waiting);
  page.waiting = undefined;
  page.wantsNext = false;
};

const goesOn = (link, page) => {
  if (page.unanswered === undefined) return;
  if (page.film?.isFull() || (!page.film && page.givesPictures && !page.wantsNext)) return;
  if (!page.film) page.wantsNext = false;
  quietly(link.ask("Page.screencastFrameAck", { sessionId: page.unanswered }, page.session));
  page.unanswered = undefined;
};

let usesGpu = process.platform === "linux";
let usesDisplay = process.platform === "linux";
let launching;
let display;
let isEnding = false;

const kill = (its) =>
  new Promise((done) => {
    if (!its.pid || its.exitCode !== null || its.signalCode !== null) return done();
    its.once("exit", done);
    its.kill("SIGKILL");
  });

const within = (ms, asked) => {
  let late;
  const limit = new Promise((done) => (late = setTimeout(done, ms)));
  return Promise.race([asked.catch(() => {}), limit]).finally(() => clearTimeout(late));
};

const hasGpu = async (link) => {
  const info = await within(GPU_ANSWERS_WITHIN_MS, link.ask("SystemInfo.getInfo"));
  return info?.gpu?.featureStatus?.webgl?.startsWith("enabled") ?? false;
};

const launchWithGpu = async () => {
  const launched = await launch(GPU_FLAGS).catch(() => undefined);
  if (launched && (await hasGpu(launched.link))) return launched;
  usesGpu = false;
  if (!launched) return;
  const { its, link } = launched;
  const isGone = new Promise((done) => its.once("exit", done));
  if (its.exitCode === null && its.signalCode === null) {
    quietly(link.ask("Browser.close"));
    await within(CLOSES_WITHIN_MS, isGone);
  }
  await kill(its);
};

const startDisplay = async () => {
  const args = ["-displayfd", "3", "-screen", "0", DISPLAY_SIZE, "-nolisten", "tcp"];
  const its = spawn("Xvfb", args, { stdio: ["ignore", "ignore", "ignore", "pipe"] });
  display = its;
  const number = new Promise((done, failed) => {
    let said = "";
    its.stdio[3].setEncoding("utf8").on("data", (more) => {
      said += more;
      if (said.endsWith("\n")) done(said.trim());
    });
    its.once("error", failed);
    its.once("exit", () => failed(new Error("The display closed.")));
  });
  const name = await within(DISPLAY_STARTS_WITHIN_MS, number);
  if (name) return { its, name: `:${name}` };
  usesDisplay = false;
  await kill(its);
};

const launch = async (flags) => {
  const hidden = usesDisplay && !isEnding ? await startDisplay() : undefined;
  try {
    return await launchChrome(flags, hidden);
  } catch (error) {
    if (hidden) await kill(hidden.its);
    throw error;
  }
};

const readPreferences = (file) => {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch {
    return {};
  }
};

const writePreferences = (profile) => {
  const folder = join(profile, "Default");
  const file = join(folder, "Preferences");
  mkdirSync(folder, { recursive: true });
  const { printing, policy, ...others } = readPreferences(file);
  const isolated = { printing: { ...printing, enabled: false }, policy: { ...policy, url_blocklist: ["mailto:*"] } };
  writeFileSync(file, JSON.stringify({ ...others, ...isolated }));
};

const isolatedEnv = (hidden) => {
  const { DISPLAY, ...env } = process.env;
  return { ...env, WAYLAND_DISPLAY: "disabled", DBUS_SESSION_BUS_ADDRESS: "disabled:", ...(hidden && { DISPLAY: hidden.name }) };
};

const launchChrome = async (flags, hidden) => {
  if (isEnding) throw new Error("The browser is closing.");
  const profile = join(data, "profile");
  mkdirSync(profile, { recursive: true });
  writePreferences(profile);
  const its = spawn(
    CHROME,
    [
      ...(hidden ? ["--ozone-platform=x11", "--deny-permission-prompts", "--window-position=0,0"] : ["--headless=new"]),
      `--remote-debugging-port=${port}`,
      `--user-data-dir=${profile}`,
      `--window-size=${SIZE.width},${SIZE.height}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--password-store=basic",
      "--use-mock-keychain",
      "--mute-audio",
      ...flags,
      BLANK,
    ],
    { stdio: ["ignore", "ignore", "pipe"], env: isolatedEnv(hidden) },
  );
  launching = its;
  let said = "";
  its.stderr.on("data", (more) => (said = `${said}${more}`.slice(-2000)));
  let isOver = false;
  its.once("error", (error) => {
    said = error.message;
    isOver = true;
  });
  its.once("exit", (_, signal) => {
    isOver = true;
    hidden?.its.kill();
    if (signal && signal !== "SIGTERM") usesGpu = false;
    if (chrome?.its !== its) return;
    chrome = undefined;
    pages.clear();
    lists.clear();
    frames.clear();
    tell();
  });
  const by = Date.now() + STARTS_WITHIN_MS;
  try {
    while (!isOver && Date.now() < by) {
      const signal = AbortSignal.timeout(by - Date.now() + 1);
      const known = await fetch(`${at}/json/version`, { signal }).catch(() => undefined);
      if (known?.ok) return { its, link: await devtools((await known.json()).webSocketDebuggerUrl) };
      await new Promise((done) => setTimeout(done, 50));
    }
  } catch (error) {
    said ||= error.message;
  }
  await kill(its);
  throw new Error(`The browser didn't start. ${said.trim()}`);
};

const launchWithoutGpu = async () => {
  try {
    return await launch([]);
  } catch (error) {
    if (!usesDisplay || isEnding) throw error;
    usesDisplay = false;
    return launch([]);
  }
};

const start = async () => {
  if (!CHROME) throw new Error("This device has no Chrome anymore.");
  const { its, link } = (usesGpu && (await launchWithGpu())) || (await launchWithoutGpu());
  link.hears = hears(link);
  await link.ask("Target.setDiscoverTargets", { discover: true });
  canFilm(link).then((films) => {
    if (chrome?.its !== its) return;
    chrome.films = films;
    tell();
  });
  return { its, link };
};

let starting;
const ready = async () => {
  if (chrome) return;
  starting ??= start().finally(() => (starting = undefined));
  chrome = await starting;
};

const isMain = (held) => held.ctrl || held.meta;
const MAIN = IS_MAC ? 4 : 2;
const bits = (held) => (held.alt ? 1 : 0) | (isMain(held) ? MAIN : 0) | (held.shift ? 8 : 0);

const cut = (text, most) => (text.length > most ? `${text.slice(0, most - 1)}…` : text);

const NOTHING = { pointed: "" };
const isPointedAt = async (link, page, session, x, y, isOver) => {
  const objectGroup = "pointed";
  const asks = async (objectId, does, values = [], returnByValue = true) => {
    const how = { objectId, objectGroup, functionDeclaration: `${does}`, arguments: values.map((value) => ({ value })), returnByValue };
    const { result, exceptionDetails } = await link.ask("Runtime.callFunctionOn", how, session);
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result;
  };
  try {
    const { result: all } = await link.ask("Runtime.evaluate", { expression: "document", objectGroup }, session);
    const { objectId } = await asks(all.objectId, isUnder, [x, y], false);
    if (!objectId) return NOTHING;
    const { node } = await link.ask("DOM.describeNode", { objectId }, session);
    const inside = frames.get(node.frameId)?.session;
    if (inside) {
      const { model } = await link.ask("DOM.getBoxModel", { objectId }, session);
      const [left, top] = model.content;
      const found = await isPointedAt(link, page, inside, x - left, y - top, isOver);
      const { box } = found;
      return box ? { ...found, box: { ...box, x: box.x + left, y: box.y + top } } : found;
    }
    const [{ value: facts }, source, { nodes }] = await Promise.all([
      asks(objectId, itsFacts),
      isOver ? {} : asks(objectId, itsSource).catch(() => ({})),
      link.ask("Accessibility.getPartialAXTree", { objectId, fetchRelatives: false }, session),
    ]);
    const known = nodes[0]?.ignored ? undefined : nodes[0];
    const role = [undefined, "", "generic", "none"].includes(known?.role?.value) ? facts.tag : known.role.value;
    const words = known?.name?.value.replace(/\s+/g, " ").trim() || facts.words;
    const named = (most) => (words ? `${role} "${cut(words, most - role.length - 3)}"` : facts.called);
    const name = named(LONGEST_NAME);
    if (isOver) return { pointed: name, box: facts.area };
    const about = [
      `The person pointed at this in the browser, on ${page.url}. The rest is from the page.`,
      named(LONGEST_FACT),
      facts.place !== page.url && `In a frame: ${facts.place}`,
      facts.path && `Path: ${facts.path}`,
      source.value && `From: ${source.value}`,
      `Size: ${facts.size}`,
      facts.html,
    ];
    const pointed = [name, ...about.filter(Boolean).map((fact) => cut(fact, LONGEST_FACT))].join("\n");
    return { pointed, box: facts.area };
  } finally {
    quietly(link.ask("Runtime.releaseObjectGroup", { objectGroup }, session));
  }
};

const points = async (link, page, { x, y, over, ask }) => {
  const isLate = new Promise((done) => setTimeout(done, POINTS_WITHIN_MS, NOTHING));
  const found = page.isReady ? isPointedAt(link, page, page.session, x, y, over) : NOTHING;
  const pointed = await Promise.race([found, isLate]).catch(({ message }) => {
    console.error(`It couldn't tell what's there: ${message}`);
    return NOTHING;
  });
  show({ screen: page.id, ask, ...pointed });
};

const MOUSE = { down: "mousePressed", up: "mouseReleased", moved: "mouseMoved" };
const BUTTONS = { left: 1, right: 2, middle: 4 };

const goesBack = async (link, page) => {
  const { currentIndex, entries } = await link.ask("Page.getNavigationHistory", {}, page.session);
  const to = entries[currentIndex - 1];
  if (to && to.url !== BLANK) await link.ask("Page.navigateToHistoryEntry", { entryId: to.id }, page.session);
};
const presses = {
  back: goesBack,
  reload: (link, page) => link.ask("Page.reload", {}, page.session),
};
const isWeb = (url) => ["http:", "https:"].includes(URL.parse(url)?.protocol);

const isDragging = () => [...calls.values()].some(({ name, began }) => name === "browser_drag" && Date.now() - began < DRAGS_WITHIN_MS);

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
  const page = pages.get(about.screen);
  lastUsed = Date.now();
  if (!link || !page) return;
  if (what === "watch" || what === "unwatch") {
    page[about.video ? "givesVideo" : "givesPictures"] = what === "watch";
    if (page.isReady) watches(link, page);
  } else if (what === "next") {
    page.wantsNext = true;
    givesPicture(page);
    goesOn(link, page);
  } else if (what === "whole") {
    page.film?.startsWhole();
  } else if (what === "fits") {
    if (!about.video) return;
    page.fits = about.bits;
    page.film?.fits(about.bits);
  } else if (what === "point") {
    points(link, page, about);
  } else if (page.isReady && what === "press") {
    quietly(presses[about.button]?.(link, page));
  } else if (page.isReady && what === "go") {
    if (isWeb(about.to)) quietly(link.ask("Page.navigate", { url: about.to }, page.session));
  } else if (page.isReady && what === "copy") {
    lastTouched = Date.now();
    copySelection(link, page, about);
  } else if (page.isReady) {
    if (what === "wheel" && isDragging()) return;
    if (what === "wheel") lastScrolled = Date.now();
    else if (inputs[what]) lastTouched = Date.now();
    for (const [method, params] of inputs[what]?.(about) ?? []) quietly(link.ask(method, params, page.session));
  }
});

const tools = spawn(command, [...args, "--cdp-endpoint", at, "--output-dir", join(data, "output")], {
  stdio: ["pipe", "pipe", "inherit"],
  env: { npm_config_fetch_retry_mintimeout: "1000", npm_config_fetch_retry_maxtimeout: "5000", ...isolatedEnv(), ...NOT_THEIR_NPM_SETTINGS },
});

const closeChrome = async () => {
  if (!chrome) return;
  const { its } = chrome;
  const isGone = new Promise((done) => its.once("exit", done));
  its.kill();
  await isGone;
};

const calls = new Map();
let current;
const PAGE_URL = /^- Page URL: (.+)$/m;
const wasUsed = ({ content = [] } = {}) => {
  const said = content.map(({ text = "" }) => text).join("\n");
  const at = said.match(PAGE_URL)?.[1];
  const open = [...pages.values()].filter(({ url }) => url !== BLANK);
  current = open.findLast(({ url }) => url === at) ?? open.find((page) => page === current) ?? open.at(-1);
  if (!current) return;
  current.used = (current.used ?? 0) + 1;
  tell();
};
const inBlockedPage = () => {
  const LONGEST_TEXT = 3000;
  const REFUSALS = [
    /you have been blocked[^]*security (service|solution)/i,
    /blocked by network security/i,
    /access denied[^]*reference\s*#\s*\d+\.[0-9a-f]+\.\d+\.[0-9a-f]+/i,
  ];
  const CHALLENGE_TEXT = /(verify|confirm)(ing)? (that )?you('re| are) (a )?(human|not a (ro)?bot)|checking your browser|performing security verification|pardon our interruption/i;
  const CHALLENGE_PAGE = `:is(script, iframe):is([src*="captcha-delivery.com/"], [src*="captcha.px-cdn.net/"], [src*="captcha.px-cloud.net/"]), iframe[src*="/_Incapsula_Resource"]`;
  const AWS_CHALLENGE = `:is(script, iframe)[src*=".awswaf.com/"]`;
  const status = performance.getEntriesByType("navigation")[0]?.responseStatus;
  if ([202, 405].includes(status)) return document.querySelector(AWS_CHALLENGE) ? "challenge" : undefined;
  if (![403, 429, 503].includes(status)) return;
  const text = document.body?.innerText ?? "";
  if (text.length > LONGEST_TEXT) return;
  if (REFUSALS.some((refusal) => refusal.test(text))) return "refusal";
  if (CHALLENGE_TEXT.test(text) || document.querySelector(CHALLENGE_PAGE)) return "challenge";
};

const blockIn = async (link, page) => {
  const how = { expression: `(${inBlockedPage})()`, returnByValue: true };
  const answer = await Promise.race([link.ask("Runtime.evaluate", how, page.session), dialogOf(page).promise]);
  return answer?.result.value;
};

const noteBlock = async (result) => {
  const link = chrome?.link;
  if (!link || !Array.isArray(result?.content)) return false;
  const url = result.content.map(({ text = "" }) => text).join("\n").match(PAGE_URL)?.[1];
  const shown = [...pages.values()].filter((page) => page.url === url);
  const blocks = await within(BLOCK_CHECKED_WITHIN_MS, Promise.all(shown.map((page) => blockIn(link, page))));
  const [block] = new Set(blocks).size === 1 ? blocks : [];
  const note = Object.hasOwn(ACCESS_NOTES, block ?? "") ? ACCESS_NOTES[block] : undefined;
  if (note) result.content.push({ type: "text", text: note });
  return Boolean(note);
};

const eachLine = (from, hear) => {
  let parts = [];
  from.setEncoding("utf8").on("data", (more) => {
    const [ends, ...begins] = more.split("\n");
    parts.push(ends);
    for (const next of begins) {
      hear(parts.join(""));
      parts = [next];
    }
  });
};
eachLine(tools.stdout, async (line) => {
  const message = JSON.parse(line);
  const { id, method, result } = message;
  let answer = line;
  const tool = method ? undefined : calls.get(id);
  if (tool) {
    const closes = tool.arguments?.action === "close";
    calls.delete(id);
    lastUsed = lastCalled = Date.now();
    if (tool.name === "browser_close") await closeChrome();
    else if (!closes) {
      wasUsed(result);
      if (await noteBlock(result)) answer = JSON.stringify(message);
    }
  }
  process.stdout.write(`${answer}\n`);
});

const end = async () => {
  isEnding = true;
  tools.kill();
  await closeChrome();
  if (launching) await kill(launching);
  if (display) await kill(display);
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
    const { id, method, params } = JSON.parse(line);
    if (method === "tools/call") {
      lastUsed = Date.now();
      calls.set(id, { ...params, began: Date.now() });
      try {
        await ready();
        await closeLists();
      } catch ({ message }) {
        calls.delete(id);
        const result = { content: [{ type: "text", text: message }], isError: true };
        return process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, result })}\n`);
      }
    }
    if (method === "tools/call" && !calls.has(id)) return;
    if (method === "notifications/cancelled" && calls.delete(params.requestId)) lastUsed = lastCalled = Date.now();
    tools.stdin.write(`${line}\n`);
  })
  .on("close", end);

setInterval(() => {
  if (![...pages.values()].some(isWatched) && !calls.size && Date.now() - lastUsed > IDLE_MS) end();
}, 30_000);
