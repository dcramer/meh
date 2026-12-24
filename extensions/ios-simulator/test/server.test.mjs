import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer as createHttp } from "node:http2";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";
import { until as comes } from "../../../scripts/until.mjs";

const FOLDER = process.env.PRETEND_FOLDER;
const TYPES = ["iPhone 16 Pro", "iPhone 17", "iPhone 17 Pro", "iPad Pro"].map((name) => ({ name, identifier: name.replaceAll(" ", "-") }));

const devicesIn = (folder) => JSON.parse(readFileSync(join(folder, "devices"), "utf8"));
const keepsDevices = (folder, all) => {
  const next = join(folder, `devices-${process.pid}`);
  writeFileSync(next, JSON.stringify(all));
  renameSync(next, join(folder, "devices"));
};
const changes = (folder, id, state) => {
  const all = devicesIn(folder).filter(({ udid }) => udid !== id);
  const its = devicesIn(folder).find(({ udid }) => udid === id);
  keepsDevices(folder, state ? [...all, { ...its, state }] : all);
};
const notes = (what) => appendFileSync(join(FOLDER, "log"), `${JSON.stringify(what)}\n`);

const pretendXcrun = async (_, what, ...args) => {
  notes({ [what]: args });
  const all = devicesIn(FOLDER);
  if (what === "list" && args.includes("runtimes")) {
    if (existsSync(join(FOLDER, "not-agreed"))) throw new Error("You have not agreed to the Xcode license agreements.");
    if (existsSync(join(FOLDER, "broken"))) throw new Error("CoreSimulatorService connection became invalid.");
    const its = { platform: "iOS", isAvailable: true, supportedDeviceTypes: TYPES };
    const none = existsSync(join(FOLDER, "no-ios"));
    return { runtimes: none ? [] : [{ ...its, version: "18.6", identifier: "old" }, { ...its, version: "27.3", identifier: "new" }] };
  }
  if (what === "list") return { devices: { new: args.includes("booted") ? all.filter(({ state }) => state === "Booted") : all } };
  if (what === "create") {
    keepsDevices(FOLDER, [...all, { name: args[0], udid: `ID-${all.length}`, state: "Shutdown" }]);
    return `ID-${all.length}`;
  }
  if (what === "delete") changes(FOLDER, args[0]);
  if (what === "shutdown") changes(FOLDER, args[0], "Shutdown");
  if (what === "openurl" && existsSync(join(FOLDER, "opens-nothing"))) throw new Error("(LSApplicationWorkspaceErrorDomain error 115.)");
  if (what === "openurl" && args[1].startsWith("https:")) writeFileSync(join(FOLDER, "page-at"), `${Date.now() + 5000}`);
  if (what === "launch") writeFileSync(join(FOLDER, "draws-at"), `${Date.now() + 600}`);
  if (what === "pbcopy") {
    let text = "";
    process.stdin.setEncoding(process.env.LC_ALL?.endsWith("UTF-8") ? "utf8" : "latin1");
    for await (const more of process.stdin) text += more;
    if (text) notes({ copied: text });
  }
  return what === "pbpaste" ? "selected" : "";
};

const decode = (from) => {
  const all = [];
  let at = 0;
  const number = () => {
    let value = 0;
    for (let by = 1; ; by *= 128) {
      const byte = from[at++];
      value += (byte & 127) * by;
      if (byte < 128) return value;
    }
  };
  while (at < from.length) {
    const key = number();
    const kind = key & 7;
    if (kind === 0) all.push([key >> 3, number()]);
    else if (kind === 1) all.push([key >> 3, from.readDoubleLE((at += 8) - 8)]);
    else {
      const length = number();
      all.push([key >> 3, from.subarray(at, (at += length))]);
    }
  }
  return Object.fromEntries(all);
};
const place = (from) => Object.values(decode(from)).map(Math.round).join();
const eventOf = (from) => {
  const { 1: press, 2: swipe, 3: delay, 4: pinch, 5: turn, 6: shake, 9: text } = decode(from);
  if (turn) return `turn ${decode(turn)[1]}`;
  if (shake) return "shake";
  if (press) {
    const { 1: action, 2: direction = 0 } = decode(press);
    const { 1: touch, 2: button, 3: key } = decode(action);
    const which = touch ? place(decode(touch)[1]) : button ? `button ${decode(button)[1]}` : `key ${decode(key)[1]}`;
    return `${direction ? "up" : "down"} ${which}`;
  }
  if (swipe) return `swipe ${place(decode(swipe)[1])} ${place(decode(swipe)[2])}`;
  if (delay) return `wait ${decode(delay)[1]}`;
  if (pinch) return `pinch ${place(decode(pinch)[1])} ${decode(pinch)[2]}`;
  return `text ${decode(text)[1]}`;
};

const varint = (value) => (value < 128 ? [value] : [(value & 127) | 128, ...varint(value >> 7)]);
const bytes = (field, its) => Buffer.concat([Buffer.from([(field << 3) | 2, ...varint(its.length)]), its]);
const size = (width, height) => Buffer.from([8, ...varint(width), 16, ...varint(height)]);
const double = (field, value) => {
  const its = Buffer.alloc(9);
  its[0] = (field << 3) | 1;
  its.writeDoubleLE(value, 1);
  return its;
};
const WIDE = Buffer.from("ffc0001108025c0520", "hex");
const TALL = Buffer.from("ffc00011080520025c", "hex");
const isWide = () => existsSync(join(FOLDER, "wide"));
const jpeg = (text) => Buffer.concat([Buffer.from([0xff, 0xd8, 0xff]), Buffer.from(text), Buffer.from([0xff, 0xd9])]);
const FILM = {
  tall: Buffer.from("000000012764001fac131460260297be6a021a020f080426800000000128ee3cb00000000125b80040", "hex"),
  wide: Buffer.from("000000016764001facb200a409bf780880000003008000000301078c19240000000128ee3cb00000000125b80040", "hex"),
  more: Buffer.from("0000000121e000", "hex"),
};
const HOME_SCREEN = [{ type: "Button", AXLabel: "Safari", enabled: true, traits: ["LaunchIcon"], frame: { x: 100, y: 780, width: 60, height: 60 } }];
const PASTE = { type: "StaticText", AXLabel: "Paste", enabled: true, traits: ["MenuItem"], frame: { x: 60, y: 250, width: 80, height: 40 } };
const KEYBOARD = [
  { type: "Button", AXLabel: "The", traits: ["AutoCorrectCandidate"], frame: { x: 0, y: 700, width: 134, height: 44 } },
  { type: "Button", AXLabel: "q", traits: ["KeyboardKey"], frame: { x: 0, y: 750, width: 40, height: 54 } },
];
const LONG = "word ".repeat(100);
const PAGE = [
  { type: "UIView", AXLabel: "Not of a page", traits: ["Scrollable"], frame: { x: 0, y: 0, width: 402, height: 874 } },
  { type: "WebAccessibilityObjectWrapper", AXLabel: "News", AXValue: "1", traits: ["Header", "WebContent"], frame: { x: 0, y: 560, width: 402, height: 40 } },
  { type: "WKAccessibilityWebPageObject", traits: ["WebContent"], frame: { x: 0, y: 560, width: 402, height: 40 } },
  { type: "StaticText", AXLabel: "News", traits: ["StaticText", "Header", "WebContent"], frame: { x: 0, y: 562, width: 100, height: 36 } },
  { type: "StaticText", AXLabel: LONG, enabled: null, traits: ["StaticText", "WebContent"], frame: { x: 0, y: 600, width: 402, height: 1000 } },
  { type: "WebAccessibilityObjectWrapper", AXLabel: "Find", traits: ["TextEntry", "IsEditing", "WebContent"], frame: { x: 0, y: 650, width: 402, height: 20 } },
  { type: "Link", AXLabel: "Below", traits: ["Link", "WebContent"], frame: { x: 0, y: 1600, width: 100, height: 20 } },
];
const STATUS_BAR = [
  { type: "Application", AXLabel: " ", frame: { x: 0, y: 0, width: 402, height: 874 } },
  { type: "StaticText", AXLabel: "9:41", enabled: true, traits: ["StaticText", "StatusBarElement"], frame: { x: 64, y: 22, width: 36, height: 22 } },
];
const EMPTY_PAGE = [{ type: "WebAccessibilityObjectWrapper", AXLabel: "", AXValue: "", traits: ["WebContent"], frame: { x: 0, y: 62, width: 402, height: 874 } }];
const BENEATH = { type: "Link", AXLabel: "Beneath", traits: ["Link", "WebContent"], frame: { x: 190, y: 210, width: 30, height: 20 } };
const UNNAMED_TAB = { type: "RadioButton", AXLabel: null, AXValue: 1, enabled: true, frame: { x: 0, y: 60, width: 40, height: 30 } };
const COVERED = { type: "Button", AXLabel: "Screen Time", enabled: true, frame: { x: 0, y: 200, width: 402, height: 40 } };
const ELEMENTS = [
  { type: "Application", AXLabel: "Toy", frame: { x: 0, y: 0, width: 402, height: 874 } },
  ...KEYBOARD,
  { type: "TextField", AXValue: "Email", placeholder: "Email", enabled: true, traits: ["TextEntry"], frame: { x: 0, y: 100, width: 402, height: 40 } },
  { type: "CheckBox", AXLabel: "Wifi", AXValue: "0", enabled: true, traits: ["Toggle"], frame: { x: 16, y: 150, width: 370, height: 40 } },
  { type: "Button", AXLabel: "Log in", enabled: true, frame: { x: 100, y: 200, width: 100, height: 40 } },
  { type: "TextField", AXLabel: "Name", AXValue: "Ada", enabled: true, traits: ["TextEntry", "IsEditing"], frame: { x: 100, y: 300, width: 200, height: 40 } },
  { type: "Button", AXLabel: "Clear text", enabled: true, frame: { x: 275, y: 310, width: 20, height: 20 } },
  { type: "Button", AXLabel: "Remove", enabled: false, frame: { x: 0, y: 400, width: 100, height: 40 } },
  { type: "Button", AXLabel: "Remove", enabled: true, frame: { x: 0, y: 500, width: 100, height: 40 } },
];

const BAR = { x: 0, y: 62, width: 402, height: 121 };
const TAB_BAR = { x: 0, y: 791, width: 402, height: 83 };
const EVERYWHERE = { x: 0, y: 0, width: 402, height: 874 };
const TABBED = [
  ELEMENTS[0],
  { type: "Group", AXLabel: null, traits: ["Scrollable"], frame: BAR },
  { type: "Group", AXLabel: "Shared", traits: ["Scrollable"], frame: EVERYWHERE },
  { type: "Button", AXLabel: "Row", enabled: true, frame: { x: 0, y: 800, width: 402, height: 40 } },
  { type: "Group", AXLabel: "Tab Bar", traits: ["Scrollable"], frame: TAB_BAR },
];
const tab = (AXLabel, x, ...traits) => ({ type: "Button", AXLabel, traits: ["Button", "TabButton", ...traits], frame: { x, y: 795, width: 94, height: 54 } });
const VIEWS = [
  { type: "NavigationBar", AXLabel: null, traits: ["Scrollable"], frame: BAR },
  { type: "UILabel", AXLabel: "Files", traits: ["Header"], frame: { x: 16, y: 30, width: 112, height: 77 } },
  { type: "Button", AXLabel: "Forward", traits: ["Button", "NotEnabled"], frame: { x: 72, y: 66, width: 36, height: 36 } },
  { type: "Image", AXLabel: "magnifyingglass", traits: ["Image"], frame: { x: 28, y: 100, width: 20, height: 20 } },
  { type: "DayCell", AXLabel: "Sunday", traits: ["Selected"], frame: { x: 0, y: 133, width: 57, height: 43 } },
  { type: "UIView", AXLabel: null, traits: [], frame: EVERYWHERE },
  { type: "Button", AXLabel: "Behind", traits: ["Button"], frame: { x: 0, y: 100, width: 40, height: 40 } },
  { type: "TabBar", AXLabel: "Tab Bar", traits: ["Scrollable"], frame: TAB_BAR },
  tab("Recents", 68),
  { type: "Image", AXLabel: "clock", traits: ["Image"], frame: { x: 101, y: 801, width: 27, height: 27 } },
  tab("Shared", 154, "Selected"),
];
const STOP = { type: "Button", AXLabel: "Close", AXUniqueId: "StopButton", enabled: true, frame: { x: 281, y: 806, width: 18, height: 20 } };
const SILENT = [{ type: "Application", AXLabel: null, frame: { x: 0, y: 0, width: 0, height: 0 } }];
const row = (AXLabel, y, ...traits) => ({ type: "Button", AXLabel, enabled: true, traits: ["Button", ...traits], frame: { x: 16, y, width: 370, height: 50 } });
const TITLE_BAR = { x: 0, y: 62, width: 402, height: 54 };
const BACK = { type: "Button", AXLabel: "Back", enabled: true, traits: ["Button"], frame: { x: 16, y: 62, width: 44, height: 44 } };
const TITLE = { type: "Heading", AXLabel: "Sound", enabled: true, traits: ["Header"], frame: { x: 150, y: 74, width: 100, height: 20 } };
const CLOCK = { ...STATUS_BAR[1], frame: { x: 0, y: 0, width: 402, height: 50 } };
const BOLD = { type: "CheckBox", AXLabel: "Bold", AXValue: "0", enabled: true, traits: ["Button", "Toggle"], frame: { x: 16, y: 200, width: 370, height: 180 } };
const SCROLLED = [ELEMENTS[0], BACK, TITLE, row("Behind the clock", 5), row("Behind the title", 64), row("Half behind", 80), row("Ringtone", 140), BOLD];
const inside = (it, more) => ({ ...it, enabled: null, ...more });
const SCROLLED_INSIDE = [
  { type: "UIView", AXLabel: null, traits: ["Scrollable"], frame: EVERYWHERE },
  { type: "NavigationBar", AXLabel: null, traits: ["Scrollable"], frame: TITLE_BAR },
  inside(BACK),
  inside(TITLE, { type: "StaticText" }),
  ...SCROLLED.slice(3, 7).flatMap((it) => [
    inside(it, { type: "Cell" }),
    inside(it, { type: "StaticText", traits: ["StaticText"], frame: { ...it.frame, width: 300 } }),
    { type: "Image", AXLabel: "chevron", traits: ["Image", "Button"], frame: { ...it.frame, x: 350, width: 10 } },
  ]),
  inside(BOLD, { type: "Switch" }),
  { type: "Switch", AXLabel: null, AXValue: "0", traits: ["Button", "Toggle"], frame: { x: 305, y: 340, width: 63, height: 28 } },
  { type: "_UIScrollViewScrollIndicator", AXLabel: "Vertical scroll bar", AXValue: "0%", traits: ["Adjustable"], frame: { x: 369, y: 116, width: 30, height: 700 } },
];
const ON_TOP = [CLOCK, { ...TITLE, frame: TITLE_BAR }, TITLE, BACK];
const SLIDES_FOR_MS = 500;
const SLIDING = [ELEMENTS[0], { ...row("General", 400), frame: { x: -118, y: 400, width: 370, height: 50 } }, row("About", 400)];
const ARRIVED = [ELEMENTS[0], BACK, row("About", 400)];
const NO_ANSWER = "The application with pid 7 did not respond to an accessibility request before it timed out. Pid 7 is com.example.toy.";

const pretendIdb = (...args) => {
  const [what, id] = args;
  if (what === "--boot") {
    changes(FOLDER, id, "Booted");
    process.on("SIGTERM", () => {
      changes(FOLDER, id, "Shutdown");
      process.exit();
    });
    setInterval(() => {}, 1000);
    console.log("{}");
    return;
  }
  let homeAt = 0;
  let held = 0;
  const happens = (event) => {
    if (event === "down button 1") homeAt = Date.now() + 400;
    else if (/^down \d+,/.test(event)) homeAt = Infinity;
    if (event === "wait 0.8") held += 1;
    if (event === "down 100,270") held = 0;
  };
  const isHome = () => Date.now() > homeAt && !existsSync(join(FOLDER, "page-at"));
  const isBefore = (name) => existsSync(join(FOLDER, name)) && Date.now() < Number(readFileSync(join(FOLDER, name), "utf8"));
  const sinceSlide = () => Date.now() - Number(readFileSync(join(FOLDER, "slides-at"), "utf8"));
  const hasSlid = () => sinceSlide() > SLIDES_FOR_MS;
  const looks = () => {
    if (!existsSync(join(FOLDER, "slides-at"))) return isHome() ? "home" : "still";
    return hasSlid() ? "arrived" : sinceSlide() > 0 ? `sliding ${sinceSlide()}` : "still";
  };
  const isIn = ({ frame }, x, y) => x >= frame.x && x < frame.x + frame.width && y >= frame.y && y < frame.y + frame.height;
  const seen = (asked) => {
    if (existsSync(join(FOLDER, "slides-at"))) return asked[8] === 3 ? [] : hasSlid() ? ARRIVED : SLIDING;
    if (existsSync(join(FOLDER, "scrolled"))) {
      const isBlank = existsSync(join(FOLDER, "blank"));
      if (!asked[2]) return asked[8] === 3 ? SCROLLED_INSIDE : isBlank ? SILENT : SCROLLED;
      const [x, y] = Object.values(decode(asked[2]));
      return isBlank && asked[8] !== 3 ? [] : (ON_TOP.findLast((it) => isIn(it, x, y)) ?? SCROLLED.slice(1).find((it) => isIn(it, x, y)));
    }
    if (asked[2]) {
      const [x, y] = Object.values(decode(asked[2]));
      const layers = existsSync(join(FOLDER, "tabs")) ? [TABBED, VIEWS] : [seen({ 8: 3 }), seen({})];
      return layers.flat().findLast((it) => isIn(it, x, y)) ?? [];
    }
    if (isBefore("draws-at") || isBefore("icons-at")) return STATUS_BAR;
    if (isSilent()) return SILENT;
    if (existsSync(join(FOLDER, "tabs"))) return asked[8] === 3 ? VIEWS : TABBED;
    if (asked[8] === 3 && isBefore("page-at")) return EMPTY_PAGE;
    if (asked[8] === 3) return isHome() ? [] : existsSync(join(FOLDER, "covered")) ? [...PAGE, BENEATH] : PAGE;
    if (isHome()) return HOME_SCREEN;
    if (existsSync(join(FOLDER, "page-at"))) return [{ ...ELEMENTS[0], AXLabel: "Safari" }, ...ELEMENTS.slice(1), ...(isBefore("page-at") || existsSync(join(FOLDER, "loads")) ? [STOP] : [])];
    if (existsSync(join(FOLDER, "covered"))) return [...ELEMENTS, UNNAMED_TAB, COVERED, { ...COVERED, AXLabel: "Search", type: "TextField", frame: { x: 16, y: 200, width: 370, height: 40 } }];
    return held && held % 2 === 0 && !existsSync(join(FOLDER, "no-menu")) ? [...ELEMENTS, PASTE] : ELEMENTS;
  };
  let ignored = 0;
  const isSilent = () => existsSync(join(FOLDER, "ignores")) && ignored < Number(readFileSync(join(FOLDER, "ignores"), "utf8"));
  const answers = {
    screenshot: () => Buffer.concat([bytes(1, jpeg(looks())), bytes(4, isWide() ? size(2622, 1206) : size(1206, 2622)), double(5, 3)]),
    accessibility_info: (asked) => bytes(1, Buffer.from(JSON.stringify(seen(asked)))),
    hid: () => Buffer.alloc(0),
  };
  const server = createHttp();
  server.on("stream", (stream, headers) => {
    const method = headers[":path"].split("/").pop();
    const framed = (its) => Buffer.concat([Buffer.from([0, 0, 0, its.length >> 8, its.length & 255]), its]);
    const says = (its) => stream.write(framed(its));
    let waiting = Buffer.alloc(0);
    let refused;
    let asked = {};
    stream.respond({ ":status": 200, "content-type": "application/grpc" }, { waitForTrailers: true });
    stream.on("wantTrailers", () => stream.sendTrailers(refused ?? { "grpc-status": "0" }));
    stream.on("data", (more) => {
      waiting = Buffer.concat([waiting, more]);
      while (waiting.length >= 5 && waiting.length >= 5 + waiting.readUInt32BE(1)) {
        const its = waiting.subarray(5, 5 + waiting.readUInt32BE(1));
        waiting = waiting.subarray(5 + its.length);
        if (method === "accessibility_info") asked = decode(its);
        if (method === "hid") {
          const event = eventOf(its);
          if (event.includes("🎉")) refused = { "grpc-status": "3", "grpc-message": "no%20key" };
          notes({ hid: event });
          happens(event);
        }
        const starts = method === "video_stream" && decode(its)[1];
        if (starts && !decode(starts)[3]) {
          notes({ film: "on", bits: decode(starts)[6] });
          stream.isFilm = true;
          if (existsSync(join(FOLDER, "no-film"))) return;
          for (const part of [FILM.tall, ...(isWide() ? [FILM.wide] : []), FILM.more]) says(bytes(2, bytes(2, part)));
        } else if (starts) {
          notes({ video: "on", fps: decode(starts)[2] });
          const [one, two] = isWide() ? [jpeg(TALL), jpeg(WIDE)] : [jpeg("one"), jpeg("two")];
          for (const part of [one, one, two.subarray(0, 4), two.subarray(4)]) says(bytes(2, bytes(2, part)));
        } else if (method === "video_stream") notes({ [stream.isFilm ? "film" : "video"]: "off" });
      }
    });
    stream.on("end", async () => {
      if (method === "accessibility_info" && existsSync(join(FOLDER, "slides-at"))) await new Promise((done) => setTimeout(done, Math.max(0, 30 - sinceSlide())));
      if (method === "accessibility_info" && isBefore("app-at")) {
        refused = { "grpc-status": "13", "grpc-message": "The%20service%20named%20no%20frontmost%20application" };
      }
      if (method === "accessibility_info" && asked[8] === 3 && isSilent()) {
        ignored += 1;
        refused = { "grpc-status": "13", "grpc-message": encodeURIComponent(NO_ANSWER) };
      }
      const answer = answers[method]?.(asked);
      if (answer && !refused) says(answer);
      stream.end();
    });
  });
  const [, , , at] = args;
  server.listen(at, () => console.log("{}"));
};

const programs = {
  xcrun: async (...args) => {
    const answer = await pretendXcrun(...args);
    process.stdout.write(typeof answer === "string" ? answer : JSON.stringify(answer));
  },
  "xcode-select": () => {
    if (existsSync(join(FOLDER, "no-xcode"))) process.exit(1);
    console.log(existsSync(join(FOLDER, "only-tools")) ? "/Library/Developer/CommandLineTools" : "/Applications/Xcode.app/Contents/Developer");
  },
  plutil: () => console.log(existsSync(join(FOLDER, "bundle")) ? readFileSync(join(FOLDER, "bundle"), "utf8") : "com.example.toy"),
  idb_companion: pretendIdb,
};

const tests = () => {
  const folder = realpathSync(mkdtempSync(join(tmpdir(), "meh-ios-test-")));
  const cache = join(folder, "cache");
  const app = join(folder, "Toy.app");
  const said = [];
  const answers = new Map();
  const env = {
    ...process.env,
    NODE_TEST_CONTEXT: "",
    PRETEND_FOLDER: folder,
    HOME: folder,
    TMPDIR: folder,
    LC_ALL: "C",
    PATH: `${join(folder, "bin")}:${process.env.PATH}`,
    PLUGIN_DATA: join(folder, "data"),
    MEH_CACHE: cache,
    MEH_SCREEN: join(folder, "screen"),
    MEH_WORKTREE_NAME: "fix-login",
  };
  const server = join(import.meta.dirname, "..", "server.mjs");
  let screen;
  let running;
  let last = 0;

  before(async () => {
    for (const its of ["bin", "data", "cache/idb-1.8.0"]) mkdirSync(join(folder, its), { recursive: true });
    for (const name of Object.keys(programs)) {
      const at = join(folder, name === "idb_companion" ? "cache/idb-1.8.0" : "bin", name);
      writeFileSync(at, `#!/bin/sh\nexec "${process.execPath}" "${import.meta.filename}" ${name} "$@"\n`);
      chmodSync(at, 0o755);
    }
    keepsDevices(folder, []);
    const listening = createServer();
    await new Promise((done) => listening.listen(env.MEH_SCREEN, done));
    const connected = new Promise((done) => listening.once("connection", done));
    running = spawn(process.execPath, [server], { env, cwd: env.PLUGIN_DATA, stdio: ["pipe", "pipe", "inherit"] });
    createInterface({ input: running.stdout }).on("line", (line) => {
      const { id, result } = JSON.parse(line);
      answers.get(id)(result);
    });
    screen = await connected;
    listening.close();
    createInterface({ input: screen }).on("line", (line) => said.push(JSON.parse(line)));
  });

  after(async () => {
    if (running.exitCode === null) {
      const isOver = new Promise((done) => running.once("exit", done));
      running.stdin.end();
      await isOver;
    }
    rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
  });

  const ask = (method, params) => {
    last += 1;
    const answered = new Promise((done) => answers.set(last, done));
    running.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: last, method, params })}\n`);
    return answered;
  };
  const call = async (name, about = {}) => {
    const { content, isError = false } = await ask("tools/call", { name, arguments: about });
    return { text: content[0].text, content: content[0], isError };
  };
  const works = async (name, about) => {
    const { text, isError } = await call(name, about);
    assert.equal(isError, false, text);
    return text;
  };
  const tell = (what) => screen.write(`${JSON.stringify({ screen: "ID-0", ...what })}\n`);
  const log = () => (existsSync(join(folder, "log")) ? readFileSync(join(folder, "log"), "utf8").trim().split("\n").map((line) => JSON.parse(line)) : []);
  const until = (is) => comes(is, { last: () => log().slice(-10) });
  const tap = (at) => [`down ${at}`, "wait 0.05", `up ${at}`];
  const events = () => log().flatMap(({ hid }) => hid ?? []);
  const sees = async (does) => {
    const already = events().length;
    await does();
    return (...wanted) => until(() => events().slice(already).join("; ") === wanted.join("; "));
  };
  const states = () => devicesIn(folder).map(({ name, state }) => `${name}: ${state}`);
  const alone = (what, more = {}) => spawnSync(process.execPath, [server], { env: { ...env, [what]: "1", ...more }, cwd: folder, encoding: "utf8" });

  test("it only says a Mac is ready with Xcode and an iOS", () => {
    const tags = () => {
      assert.equal(alone("MEH_CHECK", { PLUGIN_DATA: cache }).status, 0);
      return readFileSync(join(cache, "tags"), "utf8").trim();
    };
    assert.equal(tags(), "ready");
    for (const lacks of ["no-xcode", "no-ios"]) {
      writeFileSync(join(folder, lacks), "");
      assert.equal(tags(), "", lacks);
      rmSync(join(folder, lacks));
    }
  });

  test("a check says what this Mac lacks", () => {
    const checks = (lack, more = { MEH_XCODE: join(folder, "none") }) => {
      if (lack) writeFileSync(join(folder, lack), "");
      const { status, stdout } = alone("MEH_FOR", { MEH_FOR: "check", PLUGIN_DATA: cache, ...more });
      if (lack) rmSync(join(folder, lack));
      return status === 0 ? JSON.parse(stdout) : status;
    };
    assert.deepEqual(checks(), { ready: true });
    assert.equal(checks("no-xcode").missing, "Xcode");
    assert.equal(checks("only-tools").missing, "Xcode");
    const there = checks("only-tools", { MEH_XCODE: folder });
    assert.deepEqual([there.missing, there.command], ["Xcode chosen", "sudo xcode-select -s /Applications/Xcode.app"]);
    assert.equal(checks("not-agreed").command, "sudo xcodebuild -license");
    const { missing, setup } = checks("no-ios");
    assert.equal(missing, "an iOS runtime");
    assert.match(setup, /downloadPlatform iOS/);
    assert.equal(checks("broken"), 1);
  });

  test("listing its tools starts nothing", async () => {
    const before = log().length;
    const { tools } = await ask("tools/list", {});
    assert.deepEqual(tools.map(({ name }) => name), ["open", "run", "look", "tap", "type", "swipe", "press", "close"]);
    assert.equal(log().length, before);
    assert.match((await call("look")).text, /Use open first/);
  });

  test("it opens the newest iPhone, named after the thread", async () => {
    writeFileSync(join(folder, "icons-at"), `${Date.now() + 3000}`);
    const text = await works("open");
    assert.equal(await works("look"), 'Button "Safari" at 130,810');
    rmSync(join(folder, "icons-at"));
    assert.match(text, /^iPhone 17 Pro with iOS 27.3 is on. Its screen is 402 by 874 points.*-destination 'generic\/platform=iOS Simulator' ARCHS=\w+, then give run the \.app/s);
    assert.deepEqual(states(), ["iPhone 17 Pro (meh, fix-login): Booted"]);
    const seen = said.map(({ open: [{ buttons, ...its }] }) => ({ ...its, buttons: buttons.map(({ id }) => id).join() }));
    const its = { id: "ID-0", title: "iPhone 17 Pro", about: "iOS 27.3", video: true, points: true, hovers: true, touch: true };
    const isOn = { ...its, buttons: "home,lock,rotate,more" };
    assert.deepEqual(seen, [{ ...its, buttons: "" }, isOn, { ...isOn, used: 1 }, { ...isOn, used: 2 }]);
    const leaves = readFileSync(join(folder, "data/clean-up"), "utf8");
    assert.match(leaves, /^\/.*\/CoreSimulator\/Devices\/ID-0\n$/);
    await works("open");
    assert.equal(states().length, 1);
  });

  test("an agent finds things by name, and hears what else there is", async () => {
    await works("tap", { x: 200, y: 600 });
    assert.equal(
      await works("look"),
      [
        'TextField "" with placeholder "Email" at 201,120',
        'CheckBox "Wifi" = "0" at 354,170',
        'Button "Log in" at 150,220',
        'TextField "Name" = "Ada" at 200,320, has the keyboard',
        'Button "Clear text" at 285,320',
        'Button "Remove" at 50,420, off',
        'Button "Remove" at 50,520',
        'Heading "News" at 201,580',
        `StaticText "${LONG.slice(0, 200)}…" at 201,650`,
        'TextField "Find" at 201,660',
      ].join("\n"),
    );
    const { content } = await call("look", { picture: true });
    assert.deepEqual([content.type, content.mimeType], ["image", "image/jpeg"]);
    const tapped = await sees(() => works("tap", { name: "log in" }));
    await tapped(...tap("150,220"), "wait 0.05");
    const field = await sees(() => works("tap", { name: "email" }));
    await field(...tap("201,120"), "wait 0.05");
    assert.match((await call("tap", { name: "Remove" })).text, /2 fit "Remove".*50,420.*50,520/s);
    assert.match((await call("tap", { name: "Sign up" })).text, /Nothing is called "Sign up".*Log in/s);
    assert.match((await call("tap", { x: 500, y: 1 })).text, /402 by 874/);
    assert.match((await call("tap")).text, /Give a name/);
    const swiped = await sees(() => works("swipe", { from_x: 200, from_y: 600, to_x: 200, to_y: 200 }));
    await swiped("swipe 200,600 200,200");
  });

  test("you can point at things, and see where the agent taps", async () => {
    const points = async (x, y, ask) => {
      tell({ do: "point", x, y, over: true, ask });
      return until(() => said.find((it) => it.ask === ask));
    };
    const { pointed, box } = await points(150, 220, 71);
    assert.match(pointed, /^button "Log in"\nThe person pointed at this on the screen of the iPhone 17 Pro\..*\nButton "Log in" at 150,220$/s);
    assert.ok(box.x < 150 && box.y < 220 && box.width > 0 && box.height > 0);
    assert.equal((await points(-5, -5, 72)).pointed, "");
    const agent = () => said.findLast((it) => it.open).open[0].agent;
    const { clicks } = agent();
    await works("tap", { x: 200, y: 600 });
    assert.deepEqual(agent(), { x: 200, y: 600, clicks: clicks + 1 });
  });

  test("what's in a bar can be tapped by name, and is listed once", async () => {
    writeFileSync(join(folder, "tabs"), "");
    assert.equal(
      await works("look"),
      [
        'Heading "Files" at 72,69',
        'Button "Forward" at 90,84, off',
        'GenericElement "Sunday" at 29,155, chosen',
        'Group "Shared" at 201,437',
        'Button "Row" at 201,820, under "Shared"',
        'Tab "Recents" at 115,822',
        'Tab "Shared" at 201,822, chosen',
      ].join("\n"),
    );
    const tapped = await sees(() => works("tap", { name: "Recents" }));
    await tapped(...tap("115,822"), "wait 0.05");
    rmSync(join(folder, "tabs"));
  });

  const SOUND = [
    'Button "Back" at 38,84',
    'Heading "Sound" at 200,84',
    'Button "Half behind" at 201,123',
    'Button "Ringtone" at 201,165',
    'CheckBox "Bold" = "0" at 337,354',
  ].join("\n");

  test("a row behind the title bar is left out, or tapped where it shows", async () => {
    writeFileSync(join(folder, "scrolled"), "");
    assert.equal(await works("look"), SOUND);
    assert.match((await call("tap", { name: "Behind the title" })).text, /Nothing is called/);
    const tapped = await sees(() => works("tap", { name: "Half behind" }));
    await tapped(...tap("201,123"), "wait 0.05");
    rmSync(join(folder, "scrolled"));
  });

  test("a switch is tapped where it is in its row", async () => {
    writeFileSync(join(folder, "scrolled"), "");
    const tapped = await sees(() => works("tap", { name: "Bold" }));
    await tapped(...tap("337,354"), "wait 0.05");
    rmSync(join(folder, "scrolled"));
  });

  test("an app that says nothing to the outside is read from the inside", async () => {
    for (const its of ["scrolled", "blank"]) writeFileSync(join(folder, its), "");
    assert.equal(await works("look"), SOUND);
    const tapped = await sees(() => works("tap", { name: "Ringtone" }));
    await tapped(...tap("201,165"), "wait 0.05");
    for (const its of ["scrolled", "blank"]) rmSync(join(folder, its));
  });

  test("a page that slides in late is waited for", async () => {
    writeFileSync(join(folder, "slides-at"), `${Date.now() + 1500}`);
    assert.equal(await works("tap", { x: 201, y: 425 }), 'Button "Back" at 38,84\nButton "About" at 201,425');
    rmSync(join(folder, "slides-at"));
  });

  test("a tap that changes nothing says so", async () => {
    assert.match(await works("tap", { x: 200, y: 600 }), /^The screen didn't change\.\nTextField/);
    assert.doesNotMatch(await works("look"), /didn't change/);
  });

  test("an app that never answers is named, without waiting for it", async () => {
    writeFileSync(join(folder, "ignores"), "12");
    const stuck = /^com\.example\.toy doesn't answer.*start it again with run/;
    assert.match(await works("run", { url: "toy://1" }), stuck);
    assert.match((await call("tap", { name: "Log in" })).text, stuck);
    rmSync(join(folder, "ignores"));
    assert.match(await works("look"), /Log in/);
  });

  test("what's under something else can't be tapped by name", async () => {
    writeFileSync(join(folder, "covered"), "");
    const seen = await works("look");
    assert.match(seen, /Button "Screen Time" at 201,220, under "Search"\n/);
    assert.match(seen, /TextField "Search" at 201,220\n/);
    assert.match(seen, /Link "Beneath" at 205,220, under "Search"/);
    const { text, isError } = await call("tap", { name: "Screen Time" });
    assert.ok(isError);
    assert.match(text, /"screen time" is under "Search"/i);
    rmSync(join(folder, "covered"));
  });

  test("a phone that has no app on its screen yet is waited for", async () => {
    writeFileSync(join(folder, "app-at"), `${Date.now() + 1500}`);
    assert.match(await works("look"), /Log in/);
    rmSync(join(folder, "app-at"));
  });

  test("a locked phone says so, and how to get back in", async () => {
    assert.match(await works("press", { button: "lock" }), /^The phone is locked/);
    assert.match(await works("look"), /^The phone is locked/);
    const refused = await sees(async () => {
      for (const [name, about] of [["tap", { x: 200, y: 600 }], ["type", { key: "Enter" }], ["swipe", { from_x: 200, from_y: 870, to_x: 200, to_y: 300 }], ["run", { url: "toy://1" }]]) {
        const { text, isError } = await call(name, about);
        assert.deepEqual([isError, /^The phone is locked/.test(text)], [true, true], name);
      }
      assert.match(await works("press", { button: "volume_up" }), /^The phone is locked/);
    });
    await refused("down button 6", "up button 6");
    assert.match(await works("press", { button: "home" }), /^That only woke the phone/);
    assert.doesNotMatch(await works("look"), /locked/);
    await works("press", { button: "lock" });
    assert.match(await works("press", { button: "lock" }), /^That only woke the phone/);
    writeFileSync(join(folder, "opens-nothing"), "");
    const { text, isError } = await call("run", { url: "toy://1" });
    assert.ok(isError);
    assert.match(text, /^The phone didn't open toy:\/\/1. Either no app on it takes that address, or it's at its lock screen/);
    rmSync(join(folder, "opens-nothing"));
    await works("tap", { x: 200, y: 600 });
  });

  test("it types, and pastes what no keyboard has", async () => {
    const typed = await sees(() => works("type", { text: "héllo", key: "Enter" }));
    await typed("text héllo", "down key 40", "up key 40");
    const pasted = await sees(() => works("type", { text: "🎉" }));
    const hold = ["down 241,328", "wait 0.8", "up 241,328"];
    await pasted("text 🎉", ...hold, ...hold, ...tap("100,270"));
    assert.deepEqual(log().findLast(({ copied }) => copied), { copied: "🎉" });
    writeFileSync(join(folder, "no-menu"), "");
    const { text, isError } = await call("type", { text: "🎉" });
    assert.ok(isError);
    assert.match(text, /no Paste.*Nothing was typed/);
    rmSync(join(folder, "no-menu"));
  });

  test("it waits for the screen to change before it says what's on it", async () => {
    assert.equal(await works("press", { button: "home" }), 'Button "Safari" at 130,810');
    assert.deepEqual(events().slice(-2), ["down button 1", "up button 1"]);
    assert.match(await works("press", { button: "rotate" }), /^Its screen is 402 by 874 points now/);
    assert.equal(events().at(-1), "turn 3");
    await works("press", { button: "rotate" });
    assert.equal(events().at(-1), "turn 0");
  });

  test("it runs an app and opens a link", async () => {
    const already = log().length;
    assert.match(await works("run", { app }), /^Button "Safari" at 130,810$/);
    await works("run", { url: "toy://1" });
    const ran = log().slice(already).flatMap(({ install, launch, openurl }) => [install, launch, openurl]).filter(Boolean);
    assert.deepEqual(ran, [
      ["ID-0", app],
      ["--terminate-running-process", "ID-0", "com.example.toy"],
      ["ID-0", "toy://1"],
    ]);
    assert.match((await call("run")).text, /Give an app or a url/);
    writeFileSync(join(folder, "bundle"), "--console");
    const refused = log().length;
    assert.match((await call("run", { app })).text, /^--console isn't a bundle ID/);
    assert.deepEqual(log().slice(refused).filter(({ install, launch }) => install || launch), []);
    rmSync(join(folder, "bundle"));
    const loaded = await works("run", { url: "https://example.com" });
    assert.match(loaded, /Heading "News"/);
    assert.doesNotMatch(loaded, /still loading/);
    writeFileSync(join(folder, "loads"), "");
    assert.match(await works("look"), /^The page is still loading\.\nTextField/);
    rmSync(join(folder, "loads"));
    rmSync(join(folder, "page-at"));
  });

  test("a tool says which input is a file or an address, and how far a number goes", async () => {
    const { tools } = await ask("tools/list", {});
    const marked = tools.filter(({ _meta }) => _meta).map(({ name, _meta }) => [name, _meta]);
    assert.deepEqual(marked, [["run", { "tools.meh/takes": { files: ["app"], addresses: ["url"] } }]]);
    assert.match((await call("tap", { x: 9, y: 9, times: 1e9 })).text, /times goes from 1 to 3/);
    assert.match((await call("tap", { x: 9, y: 9, seconds: 1e9 })).text, /seconds goes from 0 to 10/);
    assert.match((await call("swipe", { from_x: 9, from_y: 9, to_x: 9, to_y: 99, seconds: 1e9 })).text, /seconds goes from 0.05 to 5/);
  });

  test("pictures are only sent while somebody watches, and only new ones", async () => {
    const pictures = () => said.filter(({ picture }) => picture).map(({ picture }) => Buffer.from(picture, "base64").subarray(3, -2).toString());
    assert.deepEqual(pictures(), []);
    tell({ do: "watch" });
    await until(() => pictures().length === 1);
    tell({ do: "next" });
    await until(() => pictures().length === 2);
    assert.deepEqual(pictures(), ["one", "two"]);
    assert.deepEqual(said.findLast(({ picture }) => picture).width, 402);
    tell({ do: "next" });
    tell({ do: "unwatch" });
    await until(() => log().some(({ video }) => video === "off"));
    assert.equal(pictures().length, 2);
    assert.deepEqual(log().filter(({ video }) => video === "on"), [{ video: "on" }]);
  });

  test("somebody who looks again never sees the picture from last time", async () => {
    const pictures = () => said.filter(({ picture }) => picture).map(({ picture }) => Buffer.from(picture, "base64").subarray(3, -2).toString());
    const already = pictures().length;
    tell({ do: "watch" });
    tell({ do: "next" });
    await until(() => pictures().length > already);
    assert.equal(pictures()[already], "one");
    tell({ do: "unwatch" });
  });

  test("video is only sent while somebody watches, and starts over with a whole picture", async () => {
    const film = () => said.filter(({ video }) => video);
    const streams = () => log().filter(({ film }) => film).map(({ film }) => film);
    tell({ do: "watch", video: true });
    await until(() => film().length === 2);
    const [first, second] = film();
    assert.deepEqual([first.whole, first.width, first.height], [true, 402, 874]);
    assert.equal(second.whole, false);
    assert.ok(said.findLast((it) => it.open).open[0].video);
    tell({ do: "whole" });
    await until(() => film().length === 4);
    assert.equal(film()[2].whole, true);
    await until(() => streams().filter((it) => it === "off").length === 1);
    writeFileSync(join(folder, "wide"), "");
    tell({ do: "whole" });
    await until(() => film().length === 7);
    assert.deepEqual(film().slice(4).map(({ width }) => width), [402, 874, 874]);
    tell({ do: "whole" });
    await until(() => film().length === 9);
    assert.deepEqual(film().slice(7).map(({ whole, width }) => [whole, width]), [[true, 874], [false, 874]]);
    rmSync(join(folder, "wide"));
    tell({ do: "whole" });
    await until(() => film().length === 11);
    assert.deepEqual(film().slice(9).map(({ whole, width }) => [whole, width]), [[true, 402], [false, 402]]);
    tell({ do: "unwatch", video: true });
    await until(() => streams().filter((it) => it === "off").length === 5);
    tell({ do: "whole" });
    await new Promise((done) => setTimeout(done, 50));
    assert.equal(film().length, 11);
  });

  test("a lighter video takes over once it has a whole picture", async () => {
    const [saidSo, noted] = [said.length, log().length];
    const film = () => said.slice(saidSo).filter(({ video }) => video);
    const streams = () => log().slice(noted).filter(({ film }) => film).map(({ film, bits }) => (film === "on" ? (bits ?? "any") : film));
    const none = join(folder, "no-film");
    tell({ do: "watch", video: true });
    await until(() => film().length === 2);
    writeFileSync(none, "");
    tell({ do: "fits", bits: 100 });
    tell({ do: "fits", video: true, bits: 1_200_000 });
    await until(() => streams().length === 2);
    assert.deepEqual(streams(), ["any", 1_000_000], "the old one goes on");
    tell({ do: "fits", video: true });
    await until(() => streams().length === 3);
    assert.deepEqual(streams(), ["any", 1_000_000, "off"]);
    const isAsked = streams().length;
    tell({ do: "fits", video: true, bits: 1_200_000 });
    tell({ do: "whole" });
    await until(() => streams().length === isAsked + 1);
    rmSync(none);
    tell({ do: "fits", video: true });
    await until(() => film().length === 4 && streams().length === isAsked + 4);
    assert.equal(film()[2].whole, true, "it was asked for");
    tell({ do: "fits", video: true, bits: 1_200_000 });
    await until(() => film().length === 6 && streams().length === isAsked + 6);
    assert.deepEqual(streams().slice(-2), [1_000_000, "off"]);
    assert.equal(film()[4].whole, true);
    tell({ do: "unwatch", video: true });
    await until(() => streams().length === isAsked + 7);
    tell({ do: "watch", video: true });
    await until(() => film().length === 8);
    assert.equal(streams().at(-1), 1_000_000, "what fits is known until it's told again");
    tell({ do: "fits", video: true });
    await until(() => film().length === 10);
    tell({ do: "unwatch", video: true });
  });

  test("places follow a screen that turns", async () => {
    writeFileSync(join(folder, "wide"), "");
    const already = said.length;
    const widths = () => said.slice(already).map(({ width }) => width);
    tell({ do: "watch" });
    await until(() => widths().length === 1);
    tell({ do: "next" });
    await until(() => widths().length === 2);
    tell({ do: "unwatch" });
    tell({ do: "watch" });
    await until(() => widths().length === 3);
    assert.deepEqual(widths(), [402, 874, 874]);
    tell({ do: "unwatch" });
    await works("tap", { x: 800, y: 100 });
    rmSync(join(folder, "wide"));
    await works("look");
    assert.match((await call("tap", { x: 800, y: 100 })).text, /402 by 874/);
  });

  const mouse = (is, x, y, held = {}) => tell({ do: "mouse", is, x, y, button: "left", clicks: 1, held });

  test("a mouse is a finger, live", async () => {
    const down = await sees(() => mouse("down", 10, 20));
    await down("down 10,20");
    mouse("moved", 30, 40);
    await down("down 10,20", "down 30,40");
    mouse("up", 31, 41);
    await down("down 10,20", "down 30,40", "up 31,41");
    const over = await sees(() => mouse("moved", 1, 1));
    mouse("down", 5, 5);
    mouse("up", 5, 5);
    await over("down 5,5", "up 5,5");
  });

  test("an agent's tap lifts a finger that somebody holds", async () => {
    const both = await sees(async () => {
      mouse("down", 10, 20);
      await until(() => events().at(-1) === "down 10,20");
      await works("tap", { x: 1, y: 2 });
    });
    await both("down 10,20", "up 10,20", ...tap("1,2"), "wait 0.05");
    mouse("up", 10, 20);
  });

  test("the wheel, Alt and the bottom edge are what a hand does", async () => {
    const wheel = await sees(() => tell({ do: "wheel", x: 200, y: 400, dx: 0, dy: 50, held: {} }));
    await wheel("down 200,400", "down 200,350", "up 200,350");
    const turn = (dy) => tell({ do: "wheel", x: 200, y: 400, dx: 0, dy, held: {} });
    const pulled = await sees(() => turn(5));
    turn(4);
    turn(6);
    await pulled("down 200,400", "down 200,385", "up 200,385");
    const small = await sees(() => turn(5));
    mouse("down", 100, 200);
    mouse("up", 100, 200);
    await small("down 100,200", "up 100,200");
    const pinched = await sees(() => mouse("down", 201, 537, { alt: true }));
    mouse("moved", 201, 600);
    mouse("up", 201, 637);
    await pinched("pinch 201,437 2");
    const home = await sees(() => mouse("down", 200, 870));
    mouse("up", 200, 700);
    await home("down button 1", "up button 1");
    const tapped = await sees(() => mouse("down", 200, 870));
    mouse("up", 200, 869);
    await tapped(...tap("200,870"));
  });

  test("keys, paste and copy work as on a computer", async () => {
    const key = (name, more = {}) => tell({ do: "key", key: name, held: {}, ...more });
    const already = events().length;
    for (const letter of "abcdef") key(letter, { text: letter });
    key("Backspace");
    key("Backspace");
    key("a", { held: { ctrl: true } });
    key("h", { held: { meta: true, shift: true } });
    await until(() => events().at(-1) === "up button 1");
    const typed = events().slice(already);
    const words = typed.filter((event) => event.startsWith("text "));
    assert.equal(words.map((event) => event.slice(5)).join(""), "abcdef");
    assert.ok(words.length < 6, words.join());
    const backspace = ["down key 42", "up key 42"];
    const all = ["down key 227", "down key 4", "up key 4", "up key 227"];
    assert.deepEqual(typed.slice(words.length), [...backspace, ...backspace, ...all, "down button 1", "up button 1"]);
    const clicked = await sees(() => mouse("down", 10, 20));
    mouse("up", 10, 20);
    await clicked("down 10,20", "up 10,20");
    const pasted = await sees(() => tell({ do: "text", text: "words" }));
    await pasted("text words");
    const lines = await sees(() => tell({ do: "text", text: "two\nlines" }));
    await lines("down 241,328", "wait 0.8", "up 241,328", ...tap("100,270"));
    tell({ do: "copy", cut: false });
    await until(() => said.some(({ copied }) => copied === "selected"));
  });

  test("it never goes past what the Mac has room for", async () => {
    await works("close");
    assert.deepEqual(states(), ["iPhone 17 Pro (meh, fix-login): Shutdown"]);
    assert.deepEqual(said.at(-1), { open: [] });
    const others = Array.from({ length: 200 }, (_, at) => ({ name: `Yours ${at}`, udid: `Y-${at}`, state: "Booted" }));
    const own = devicesIn(folder);
    keepsDevices(folder, [...own, ...others]);
    const { text, isError } = await call("open");
    assert.ok(isError);
    assert.match(text, /^200 simulators are on, and this Mac has memory for \d+\. Wait/);
    keepsDevices(folder, own);
    assert.match((await call("open", { model: "iPhone 3" })).text, /no iPhone 3. There is: iPhone 16 Pro/);
  });

  test("an agent hears that somebody turned the phone off while it used it", async () => {
    await works("open");
    const running = call("run", { url: "toy://off" });
    await until(() => log().some(({ openurl }) => openurl?.[1] === "toy://off"));
    tell({ do: "press", button: "more", choice: "off" });
    const { text, isError } = await running;
    assert.ok(isError);
    assert.match(text, /^The phone went off meanwhile/);
    await until(() => states().every((state) => state.endsWith("Shutdown")));
  });

  test("a phone that a crash left on doesn't count, and is turned off first", async () => {
    changes(folder, "ID-0", "Booted");
    await works("open");
    assert.ok(log().some(({ shutdown }) => shutdown?.[0] === "ID-0"));
    await works("close");
  });

  test("somebody presses its buttons and turns it off", async () => {
    await works("open");
    const presses = await sees(() => tell({ do: "press", button: "lock" }));
    tell({ do: "press", button: "more", choice: "volume_up" });
    tell({ do: "press", button: "more", choice: "shake" });
    await presses("down button 2", "up button 2", "down button 6", "up button 6", "shake");
    tell({ do: "press", button: "more", choice: "off" });
    await until(() => said.at(-1).open?.length === 0);
    await until(() => states().every((state) => state.endsWith("Shutdown")));
  });

  test("the same phone comes back, and another model is one more", async () => {
    await works("open", { model: "iphone 17 pro" });
    assert.equal(states().length, 1);
    await works("open", { model: "iPad Pro" });
    assert.deepEqual(states(), ["iPhone 17 Pro (meh, fix-login): Shutdown", "iPad Pro (meh, fix-login): Booted"]);
  });

  test("its phones are off once it ends, and gone once the thread is", async () => {
    const sockets = () => readdirSync(folder).filter((name) => name.startsWith("meh-ios-"));
    assert.equal(sockets().length, 1);
    const isOver = new Promise((done) => running.once("exit", done));
    running.kill();
    await isOver;
    assert.deepEqual(sockets(), []);
    mkdirSync(join(folder, "meh-ios-ID-0"));
    writeFileSync(join(folder, "meh-ios-ID-0/idb"), "");
    await until(() => states().every((state) => state.endsWith("Shutdown")));
    const logs = join(folder, "Library/Logs/CoreSimulator");
    for (const id of ["ID-0", "yours"]) mkdirSync(join(logs, id), { recursive: true });
    const { status, stderr } = alone("MEH_CLEAN_UP");
    assert.equal(status, 0, stderr);
    assert.deepEqual([existsSync(join(logs, "ID-0")), existsSync(join(logs, "yours"))], [false, true]);
    assert.deepEqual(sockets(), [], "one that a crash left goes too");
    assert.deepEqual(states(), []);
  });
};

const [as, ...args] = process.argv.slice(2);
if (as) await programs[as](...args);
else tests();
