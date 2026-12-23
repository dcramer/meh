import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { statfs } from "node:fs/promises";
import { connect as connectHttp } from "node:http2";
import { connect } from "node:net";
import { homedir, tmpdir, totalmem } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";

const IDLE_MS = 10 * 60 * 1000;
const ANSWERS_WITHIN_MS = 50_000;
const SETTLES_WITHIN_MS = 2_500;
const STARTS_WITHIN_MS = 700;
const OPENS_WITHIN_MS = 3_000;
const STILL_FOR_MS = 300;
const STILL_ONCE_READ_MS = 150;
const SAYS_THE_SAME_FOR_MS = 700;
const READS_WITHIN_MS = 3_000;
const DRAWS_WITHIN_MS = 10_000;
const ANSWERS_ONCE_STARTED_MS = 2_000;
const MENU_WITHIN_MS = 1_000;
const HOLDS_FOR_S = 0.8;
const TAPS_FOR_S = 0.05;
const COPIES_WITHIN_MS = 200;
const FINGER_RESTS_AFTER_MS = 120;
const TURNS_WITHIN_MS = 300;
const MEMORY_FOR_EACH = 8 * 1024 ** 3;
const DISK_TO_LEAVE = 10 * 1000 ** 3;
const MOST_LINES = 150;
const MOST_LETTERS = 200;
const LONGEST_NAME = 30;
const EDGE = 24;
const WIDEST_SWITCH = 100;
const SWITCH_FROM_RIGHT = 32;
const END_OF_FIELD = 12;
const FINGER = 44;
const TAPS_WITHIN = 12;
const REFUSED = 3;
const IDB = {
  version: "1.8.0",
  sha256: "0c6712efea15926e163160bce2295c02a01dd26b2e488089536e2f18028c4c3a",
};

const { PLUGIN_DATA: data, MEH_CACHE: cache, MEH_SCREEN, MEH_FOR, MEH_CHECK, MEH_CLEAN_UP, MEH_WORKTREE_NAME: worktree = "" } = process.env;
const known = join(data, "phones.json");
const devicesFolder = join(homedir(), "Library/Developer/CoreSimulator/Devices");
const idb = join(cache, `idb-${IDB.version}`);
const companion = join(idb, "idb_companion");
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const quietly = (asked) => asked?.catch(() => {});

const run = promisify(execFile);
const said = ({ stderr, message }) => stderr?.trim() || message;
const env = { ...process.env, LC_ALL: "en_US.UTF-8" };
const simctl = async (...args) => {
  const asked = run("xcrun", ["simctl", ...args], { env, maxBuffer: 32 * 1024 * 1024 });
  try {
    return (await asked).stdout;
  } catch (error) {
    throw new Error(said(error));
  }
};
const list = async (...what) => JSON.parse(await simctl("list", "-j", ...what));

const putsUp = async (text) => {
  const its = spawn("xcrun", ["simctl", "pbcopy", phone.id], { env, stdio: ["pipe", "ignore", "ignore"] });
  its.stdin.end(text);
  await once(its, "exit");
};

const lacks = (missing, fix = {}) => {
  const { setup, command } = fix;
  const runs = command && `The person has to run \`${command}\`, since it needs a password.`;
  const how = [`This device needs ${missing}.`, setup, runs ?? (setup && "Ask the person first.")];
  return Object.assign(new Error(how.filter(Boolean).join(" ")), { lack: { missing, ...fix } });
};
const NO_XCODE = {
  setup: "The person has to install Xcode from the App Store on that Mac, and open it once.",
};
const NOT_CHOSEN = {
  setup: "Xcode is there, but this Mac uses its command line tools instead.",
  command: "sudo xcode-select -s /Applications/Xcode.app",
};
const NOT_AGREED = {
  setup: "The person has to agree to Xcode's license, there or by opening Xcode once.",
  command: "sudo xcodebuild -license",
};
const NO_IOS = {
  setup: "`xcodebuild -downloadPlatform iOS` gets it, over 8 GB.",
};

const systems = async () => {
  if (process.platform === "darwin" && process.arch !== "arm64") throw lacks("a Mac with Apple silicon");
  const chosen = await run("xcode-select", ["-p"]).catch(() => undefined);
  if (!chosen || chosen.stdout.includes("CommandLineTools")) {
    const isThere = existsSync(process.env.MEH_XCODE ?? "/Applications/Xcode.app");
    throw isThere ? lacks("Xcode chosen", NOT_CHOSEN) : lacks("Xcode", NO_XCODE);
  }
  let runtimes;
  try {
    ({ runtimes } = await list("runtimes"));
  } catch (error) {
    if (/license/i.test(error.message)) throw lacks("Xcode's license agreed to", NOT_AGREED);
    throw new Error(`Xcode's simulators don't work on this Mac: ${error.message}`);
  }
  const ios = runtimes.filter((it) => it.isAvailable && it.platform === "iOS");
  if (!ios.length) throw lacks("an iOS runtime", NO_IOS);
  const byAge = (one, other) => one.version.localeCompare(other.version, undefined, { numeric: true });
  return ios.sort(byAge).reverse();
};

if (MEH_FOR === "check") {
  const works = await systems().then(
    () => ({ ready: true }),
    (error) => error.lack ?? Promise.reject(error),
  );
  console.log(JSON.stringify(works));
  process.exit();
}

if (MEH_CHECK) {
  const isReady = await systems().then(
    () => true,
    () => false,
  );
  writeFileSync(join(cache, "tags"), isReady ? "ready\n" : "");
  process.exit();
}

const phones = () => (existsSync(known) ? JSON.parse(readFileSync(known, "utf8")) : {});

const socketFolder = (id) => join(tmpdir(), `meh-ios-${id.slice(0, 8)}`);

if (MEH_CLEAN_UP) {
  for (const id of Object.values(phones()).filter(Boolean)) {
    await quietly(simctl("shutdown", id));
    await simctl("delete", id).catch(({ message }) => console.error(message));
    rmSync(join(homedir(), "Library/Logs/CoreSimulator", id), { recursive: true, force: true });
    rmSync(socketFolder(id), { recursive: true, force: true });
  }
  process.exit();
}

const varint = (value) => {
  const bytes = [];
  let rest = BigInt(value);
  for (; rest > 127n; rest >>= 7n) bytes.push(Number(rest & 127n) | 128);
  return Buffer.from([...bytes, Number(rest)]);
};
const bytes = (field, its) => Buffer.concat([varint((field << 3) | 2), varint(its.length), its]);
const message = (field, ...parts) => bytes(field, Buffer.concat(parts));
const text = (field, its) => bytes(field, Buffer.from(its));
const whole = (field, its) => Buffer.concat([varint(field << 3), varint(its)]);
const double = (field, its) => {
  const eight = Buffer.alloc(8);
  eight.writeDoubleLE(its);
  return Buffer.concat([varint((field << 3) | 1), eight]);
};
const point = (field, { x, y }) => message(field, double(1, x), double(2, y));

const fieldsOf = (from) => {
  const all = {};
  let at = 0;
  const number = () => {
    let value = 0n;
    for (let shift = 0n; ; shift += 7n) {
      const byte = from[at++];
      value |= BigInt(byte & 127) << shift;
      if (byte < 128) return Number(value);
    }
  };
  while (at < from.length) {
    const key = number();
    const kind = key & 7;
    let value;
    if (kind === 0) value = number();
    else if (kind === 1) value = from.readDoubleLE((at += 8) - 8);
    else if (kind === 2) {
      const length = number();
      value = from.subarray(at, (at += length));
    } else if (kind === 5) value = from.readFloatLE((at += 4) - 4);
    else throw new Error("idb said something odd");
    all[key >> 3] = value;
  }
  return all;
};

const framed = (its) => {
  const head = Buffer.alloc(5);
  head.writeUInt32BE(its.length, 1);
  return Buffer.concat([head, its]);
};

const asks = (link, method, hears = () => {}) => {
  const stream = link.request({
    ":method": "POST",
    ":path": `/idb.CompanionService/${method}`,
    "content-type": "application/grpc",
    te: "trailers",
  });
  let waiting = Buffer.alloc(0);
  let last = Buffer.alloc(0);
  let status;
  const reads = (headers) => {
    if (headers["grpc-status"] === undefined) return;
    status = { code: Number(headers["grpc-status"]), why: decodeURIComponent(headers["grpc-message"] ?? "") };
  };
  stream.on("response", reads).on("trailers", reads);
  stream.on("data", (more) => {
    waiting = Buffer.concat([waiting, more]);
    while (waiting.length >= 5 && waiting.length >= 5 + waiting.readUInt32BE(1)) {
      const end = 5 + waiting.readUInt32BE(1);
      last = waiting.subarray(5, end);
      waiting = waiting.subarray(end);
      hears(last);
    }
  });
  const answer = new Promise((done, failed) => {
    stream.once("error", failed);
    stream.once("close", () => {
      if (status?.code === 0) done(last);
      else failed(Object.assign(new Error(status?.why || "idb stopped answering"), { code: status?.code }));
    });
  });
  quietly(answer);
  return { answer, send: (its) => stream.write(framed(its)), end: () => stream.end(), stop: () => stream.close() };
};

const ask = (method, ...parts) => {
  const asked = asks(phone.link, method);
  asked.send(Buffer.concat(parts));
  asked.end();
  return asked.answer;
};

let phone;
let calls = 0;
let lastUsed = Date.now();
let shown = "[]";

const screen = connect(MEH_SCREEN);
const show = (its) => screen.write(`${JSON.stringify(its)}\n`);
screen.on("error", () => {});
const showsIfItWorks = (works) => MEH_FOR && show(works);
const choices = (all) => Object.entries(all).map(([id, name]) => ({ id, name }));
const PRESSES = [
  { id: "home", name: "Home", icon: "house" },
  { id: "lock", name: "Lock", icon: "lock" },
  { id: "rotate", name: "Rotate", icon: "rotate-cw" },
  {
    id: "more",
    name: "More",
    icon: "ellipsis",
    choices: choices({ volume_up: "Volume up", volume_down: "Volume down", shake: "Shake", off: "Turn off" }),
  },
];
const tell = () => {
  const open = phone ? [{ id: phone.id, title: phone.name, about: phone.system, buttons: phone.isReady ? PRESSES : [], video: true, points: true, hovers: true, touch: true, agent: phone.agent, used: phone.used }] : [];
  const now = JSON.stringify(open);
  if (now === shown) return;
  shown = now;
  show({ open });
};

const agentIsAt = ({ x, y }, clicks = 0) => {
  phone.agent = { x, y, clicks: (phone.agent?.clicks ?? 0) + clicks };
  tell();
};

let line = Promise.resolve();
const inTurn = (does) => {
  const done = line.then(does);
  line = quietly(done);
  return done;
};

const DOWN = whole(2, 0);
const UP = whole(2, 1);
const touch = (at, which) => message(1, message(1, message(1, point(1, at))), which);
const key = (code, which) => message(1, message(1, message(3, whole(1, code))), which);
const button = (code, which) => message(1, message(1, message(2, whole(1, code))), which);
const BUTTONS = { home: 1, lock: 2, volume_up: 6, volume_down: 7 };
const UPRIGHT = 0;
const SIDEWAYS = 3;
const turn = (which) => message(5, whole(1, which));
const SHAKE = message(6);

let finger;
const lift = async () => {
  if (!finger) return;
  const { hid, at } = finger;
  finger = undefined;
  hid.send(touch(at, UP));
  hid.end();
  await hid.answer;
};
const put = (at) => {
  finger = { hid: asks(phone.link, "hid"), at };
  finger.hid.send(touch(at, DOWN));
};
const move = (at) => {
  if (!finger) return;
  finger.at = at;
  finger.hid.send(touch(at, DOWN));
};

const does = async (...events) => {
  await lift();
  const hid = asks(phone.link, "hid");
  events.forEach(hid.send);
  hid.end();
  await hid.answer;
  if (events.includes(HOME[0])) phone.isLocked = false;
};
const pressed = (which) => [button(BUTTONS[which], DOWN), button(BUTTONS[which], UP)];
const HOME = pressed("home");
const press = async (which) => {
  if (which !== "rotate") {
    await does(...(which === "home" ? HOME : pressed(which)));
    if (which === "lock") phone.isLocked = !phone.isLocked;
    return;
  }
  phone.isTurned = !phone.isTurned;
  return does(turn(phone.isTurned ? SIDEWAYS : UPRIGHT));
};

const CODES = {
  Enter: 40,
  Escape: 41,
  Backspace: 42,
  Tab: 43,
  " ": 44,
  Home: 74,
  PageUp: 75,
  Delete: 76,
  End: 77,
  PageDown: 78,
  ArrowRight: 79,
  ArrowLeft: 80,
  ArrowDown: 81,
  ArrowUp: 82,
};
const HELD = { ctrl: 224, shift: 225, alt: 226, meta: 227 };
const codeOf = (name) => {
  if (CODES[name]) return CODES[name];
  if (/^[a-z]$/i.test(name)) return name.toLowerCase().charCodeAt(0) - 93;
  if (/^[0-9]$/.test(name)) return name === "0" ? 39 : Number(name) + 29;
  return undefined;
};
const chord = (name, held = []) => {
  const all = [...held.map((one) => HELD[one]), codeOf(name)];
  return [...all.map((code) => key(code, DOWN)), ...all.reverse().map((code) => key(code, UP))];
};
const holds = (at, seconds) => [touch(at, DOWN), message(3, double(1, seconds)), touch(at, UP)];
const taps = (at) => holds(at, TAPS_FOR_S);

const endOfField = async () => {
  const all = await elements();
  const field = all.find(({ isTyping }) => isTyping);
  if (!field) return phone.touched;
  const isInside = ({ kind, x, y }) => kind === "Button" && x > field.x && x < field.right && y > field.top && y < field.low;
  const beside = all.filter(isInside).map(({ x }) => x - FINGER);
  return { x: Math.max(field.left, Math.min(field.right - END_OF_FIELD, ...beside)), y: Math.max(field.y, field.low - END_OF_FIELD) };
};
const findsPaste = async () => {
  for (const by = Date.now() + MENU_WITHIN_MS; Date.now() < by; await pause(100)) {
    const its = (await elements()).find(({ label, isInMenu }) => isInMenu && label === "Paste");
    if (its) return its;
  }
  return undefined;
};
const pastes = async (its) => {
  await putsUp(its);
  const at = await endOfField();
  for (let holding = 0; at && holding < 3; holding += 1) {
    await does(...holds(at, HOLDS_FOR_S));
    const paste = await findsPaste();
    if (paste) return does(...taps(paste));
  }
  throw new Error("The phone's keyboard can't type all of that, and it offered no Paste there. Nothing was typed. Tap a field first, or leave out emoji and the like.");
};
const types = async (its) => {
  try {
    await does(message(9, text(1, its)));
  } catch (error) {
    if (error.code !== REFUSED) throw error;
    await pastes(its);
  }
};

let typing;
const typesSoon = (its) => {
  if (typing) {
    typing.push(its);
    return;
  }
  const all = [its];
  typing = all;
  const done = inTurn(async () => {
    if (typing === all) typing = undefined;
    const joined = all.reduce((parts, part) => {
      const last = parts.at(-1);
      return typeof last === typeof part ? [...parts.slice(0, -1), last.concat(part)] : [...parts, part];
    }, []);
    for (const part of joined) await (typeof part === "string" ? types(part) : does(...part));
  });
  quietly(done);
};

const pinch = (from, to) => {
  const center = { x: phone.width / 2, y: phone.height / 2 };
  const far = ({ x, y }) => Math.max(20, Math.hypot(x - center.x, y - center.y));
  const scale = Math.min(5, Math.max(0.2, far(to) / far(from)));
  return does(message(4, point(1, center), double(2, scale), double(3, 0.4), double(4, Math.min(far(from), 150))));
};

const inside = ({ x, y }) => ({
  x: Math.min(phone.width * 0.9, Math.max(phone.width * 0.1, x)),
  y: Math.min(phone.height * 0.85, Math.max(phone.height * 0.15, y)),
});

let gesture;
let resting;
let pulled;
const pulls = ({ x, y, dx, dy }) => {
  if (pulled?.x !== x || pulled.y !== y) pulled = { x, y, dx: 0, dy: 0 };
  pulled.dx += dx;
  pulled.dy += dy;
  if (Math.hypot(pulled.dx, pulled.dy) < TAPS_WITHIN) return undefined;
  const all = pulled;
  pulled = undefined;
  return all;
};
const uses = {
  mouse: async ({ is, x, y, button: which, held }) => {
    const at = { x, y };
    if (is === "down") {
      if (which !== "left") return;
      await lift();
      pulled = undefined;
      phone.touched = at;
      if (held.alt) gesture = { from: at, ends: pinch };
      else if (y > phone.height - EDGE) gesture = { from: at, ends: goesHome };
      else if (!phone.isLocked) put(at);
    } else if (is === "moved") {
      move(at);
    } else if (gesture) {
      const { from, ends } = gesture;
      gesture = undefined;
      await ends(from, at);
    } else {
      if (finger) finger.at = at;
      await lift();
    }
  },
  wheel: async (turned) => {
    if (phone.isLocked) return;
    let by = turned;
    if (!finger?.isWheel) {
      by = pulls(turned);
      if (!by) return;
      await lift();
      put(inside(by));
      finger.isWheel = true;
    }
    clearTimeout(resting);
    const to = { x: finger.at.x - by.dx, y: finger.at.y - by.dy };
    const at = inside(to);
    move(at);
    if (at.x !== to.x || at.y !== to.y) return lift();
    resting = setTimeout(() => inTurn(lift), FINGER_RESTS_AFTER_MS);
  },
  text: ({ text: its }) => (/[\n\t]/.test(its) ? pastes(its) : types(its)),
  copy: async ({ cut }) => {
    let copied = "";
    try {
      await putsUp("");
      await does(...chord(cut ? "x" : "c", ["meta"]));
      await pause(COPIES_WITHIN_MS);
      copied = await simctl("pbpaste", phone.id);
    } finally {
      show({ screen: phone.id, copied });
    }
  },
};
const keyed = ({ key: name, text: its, held }) => {
  const more = ["shift", "alt"].filter((one) => held[one]);
  if (held.ctrl || held.meta) {
    if (held.shift && name.toLowerCase() === "h") return HOME;
    return codeOf(name) && chord(name, ["meta", ...more]);
  }
  return CODES[name] ? chord(name, more) : its;
};
const goesHome = async (from, to) => {
  if (from.y - to.y > EDGE) return press("home");
  await does(...taps(from));
};

const turns = (isWide) => {
  if (isWide === phone.width > phone.height) return;
  [phone.width, phone.height] = [phone.height, phone.width];
};
const SIZE_OF_JPEG = Buffer.from([0xff, 0xc0]);
const isWidePicture = (picture) => {
  const size = picture.indexOf(SIZE_OF_JPEG);
  return size < 0 ? undefined : picture.readUInt16BE(size + 7) > picture.readUInt16BE(size + 5);
};
const sends = () => {
  const { picture, sent } = phone;
  if (!phone.wantsNext || !picture || (sent && picture.equals(sent))) return;
  const isWide = isWidePicture(picture);
  if (isWide !== undefined) turns(isWide);
  const { width, height } = phone;
  phone.sent = picture;
  phone.wantsNext = false;
  show({ screen: phone.id, picture: picture.toString("base64"), width, height });
};

const END_OF_JPEG = Buffer.from([0xff, 0xd9]);
const START_OF_JPEG = Buffer.from([0xff, 0xd8, 0xff]);
const pictures = (its) => {
  let waiting = Buffer.alloc(0);
  its.wantsNext = true;
  its.picture = undefined;
  its.sent = undefined;
  return (more) => {
    const all = [];
    waiting = Buffer.concat([waiting, more]);
    for (;;) {
      const start = waiting.indexOf(START_OF_JPEG);
      const end = start < 0 ? -1 : waiting.indexOf(END_OF_JPEG, start);
      if (end < 0) return all;
      all.push(waiting.subarray(start, end + 2));
      waiting = waiting.subarray(end + 2);
    }
  };
};
const showsPicture = (its, picture) => {
  its.picture = picture;
  sends();
};

const START_CODE = Buffer.from([0, 0, 0, 1]);
const SEQUENCE = 7;
const HIGH = 100;
const isWideIn = (sequence) => {
  const its = sequence.filter((byte, at) => byte !== 3 || at < 2 || sequence[at - 1] || sequence[at - 2]);
  let at = 8 * 4;
  const bit = () => ((its[at >> 3] ?? 255) >> (7 - (at++ & 7))) & 1;
  const number = () => {
    let zeros = 0;
    while (!bit()) zeros += 1;
    let value = 1;
    for (; zeros > 0; zeros -= 1) value = value * 2 + bit();
    return value - 1;
  };
  const skips = (count) => Array.from({ length: count }, number);
  skips(1);
  if (its[1] >= HIGH) {
    skips(3);
    at += 2;
  }
  skips(1);
  if (number() === 0) skips(1);
  skips(1);
  at += 1;
  return number() > number();
};
const isWideFilm = (more) => {
  const isWhole = more.indexOf(START_CODE) === 0 && (more[4] & 31) === SEQUENCE;
  return isWhole ? isWideIn(more.subarray(4, more.indexOf(START_CODE, 4))) : undefined;
};
const film = () => (more) => [more];
const showsFilm = (its, more) => {
  const isWide = isWideFilm(more);
  const isWhole = isWide !== undefined;
  if (isWhole) turns(isWide);
  const { id, width, height } = its;
  show({ screen: id, video: more.toString("base64"), whole: isWhole, width, height });
};

const SHOWS = {
  pictures: { starts: message(1, whole(3, 2), double(4, 0.7), double(5, 0.5)), reads: pictures, isWide: isWidePicture, shows: showsPicture },
  video: { starts: message(1, double(5, 0.66)), reads: film, isWide: isWideFilm, shows: showsFilm },
};
const ends = (stream) => {
  stream?.send(message(2));
  stream?.end();
};
const watches = (its, kind) => {
  const { starts, reads, isWide, shows } = SHOWS[kind];
  const framesIn = reads(its);
  let uprightFirst = its.width > its.height ? [] : undefined;
  const before = its.streams[kind];
  const isCurrent = () => phone === its && its.streams[kind] === stream;
  const begins = (...all) => {
    uprightFirst = undefined;
    stream.hasBegun = true;
    all.forEach((frame) => shows(its, frame));
  };
  const takes = (frame) => {
    if (!uprightFirst || isWide(frame)) return begins(frame);
    if (uprightFirst.push(frame) === 1) setTimeout(() => uprightFirst && isCurrent() && begins(...uprightFirst), TURNS_WITHIN_MS);
  };
  const stream = asks(its.link, "video_stream", (told) => {
    const { 2: payload } = fieldsOf(told);
    const { 2: more } = payload ? fieldsOf(payload) : {};
    if (more && isCurrent()) framesIn(more).forEach(takes);
  });
  its.streams[kind] = stream;
  stream.send(starts);
  ends(before);
  const again = async () => {
    if (its.streams[kind] !== stream) return;
    its.streams[kind] = undefined;
    await pause(1000);
    if (phone === its && its.watched.has(kind) && !its.streams[kind]) watches(its, kind);
  };
  stream.answer.then(again, again);
};
const looksAway = (its, kind) => {
  const stream = its.streams[kind];
  its.streams[kind] = undefined;
  ends(stream);
};

createInterface({ input: screen }).on("line", (told) => {
  const { do: what, screen: which, ...about } = JSON.parse(told);
  lastUsed = Date.now();
  if (!phone || phone.id !== which) {
    if (what === "copy") show({ screen: which, copied: "" });
    if (what === "point") show({ screen: which, ask: about.ask, pointed: "" });
    return;
  }
  if (what === "watch" || what === "unwatch") {
    const kind = about.video ? "video" : "pictures";
    if (what === "unwatch") {
      phone.watched.delete(kind);
      looksAway(phone, kind);
    } else {
      phone.watched.add(kind);
      if (phone.isReady && !phone.streams[kind]) watches(phone, kind);
    }
  } else if (what === "whole") {
    if (phone.streams.video?.hasBegun) watches(phone, "video");
  } else if (what === "point") {
    quietly(points(phone, about));
  } else if (what === "press") {
    presses(about);
  } else if (what === "next") {
    phone.wantsNext = true;
    sends();
  } else if (phone.isReady && what === "key") {
    const its = keyed(about);
    if (its) typesSoon(its);
  } else if (phone.isReady && uses[what]) {
    typing = undefined;
    quietly(inTurn(() => phone && uses[what](about)));
  }
});

const takesPicture = async (its) => {
  const answer = fieldsOf(await ask("screenshot", whole(1, 1), double(2, its.quality), double(4, its.scale)));
  const { 1: width, 2: height } = answer[4] ? fieldsOf(answer[4]) : {};
  if (phone.isReady && width) turns(width > height);
  return { jpeg: answer[1], width, height, scale: answer[5] };
};

const glimpses = async () => (await takesPicture({ quality: 0.5, scale: 0.2 })).jpeg;
const looksClosely = async () => (await takesPicture({ quality: 0.5, scale: 1 })).jpeg;
const settles = async (before, startsWithin = STARTS_WITHIN_MS) => {
  const from = Date.now();
  let last = before ?? (await glimpses());
  let since = from;
  let hasBegun = !before;
  while (Date.now() - from < startsWithin + SETTLES_WITHIN_MS) {
    const now = await glimpses();
    if (!last.equals(now)) {
      hasBegun = true;
      last = now;
      since = Date.now();
    } else if (Date.now() - since > (hasBegun ? STILL_FOR_MS : startsWithin)) return;
  }
};

const LEGACY = whole(3, 0);
const FROM_INSIDE = whole(8, 3);
const READ = ["AXLabel", "AXValue", "AXUniqueId", "type", "enabled", "traits", "frame", "placeholder"].map((key) => text(7, key));
const NOT_YET = /no frontmost application/i;
const readsOnceItCan = async (...how) => {
  for (const by = Date.now() + DRAWS_WITHIN_MS; ; await pause(STILL_FOR_MS)) {
    try {
      return await ask("accessibility_info", LEGACY, ...READ, ...how);
    } catch (error) {
      if (!NOT_YET.test(error.message)) throw error;
      if (Date.now() > by) throw new Error("No app is on the phone's screen yet. Call this again, or ask for a picture.");
    }
  }
};
const reads = async (...how) => {
  const { 1: json } = fieldsOf(await readsOnceItCan(...how));
  return [JSON.parse(json?.toString() || "[]")].flat().map((it) => ({ ...it, traits: it.traits ?? [] }));
};
const KINDS = { Toggle: "CheckBox", Header: "Heading", TextEntry: "TextField" };
const isNamed = ({ AXLabel, AXValue }) => AXLabel || AXValue;
const inPages = (all) =>
  all
    .filter((it) => isNamed(it) && it.traits.includes("WebContent"))
    .filter(({ AXLabel, traits, frame }, at, page) => {
      const before = page[at - 1];
      const repeats = before && traits.includes("StaticText") && [before.AXLabel, before.AXValue].includes(AXLabel);
      return !repeats || frame.y > before.frame.y + before.frame.height || frame.x > before.frame.x + before.frame.width;
    })
    .map((it) => {
      const known = it.traits.find((trait) => KINDS[trait]);
      const kind = KINDS[known] ?? (it.type.startsWith("Web") ? "Group" : it.type);
      return { ...it, type: kind, AXValue: known === "Header" ? "" : it.AXValue, enabled: !it.traits.includes("NotEnabled") };
    });

const BARS = new Set(["TabBar", "NavigationBar"]);
const SHOWN_IN_BARS = ["Button", "Header", "SearchField", "Selected", "StaticText", "TextEntry"];
const GENERIC = "GenericElement";
const KINDS_IN_BARS = new Set(["Button", "SearchField", "StaticText", "TextField"]);
const isMiddleIn = (one, other) => {
  const x = one.x + one.width / 2;
  const y = one.y + one.height / 2;
  return x >= other.x && x <= other.x + other.width && y >= other.y && y <= other.y + other.height;
};
const isSamePlace = (one, other) => isMiddleIn(one, other) && isMiddleIn(other, one);
const isSameFrame = (one, other) => ["x", "y", "width", "height"].every((side) => Math.abs(one[side] - other[side]) < 1);
const kindInBar = ({ type, traits }) => {
  if (traits.includes("TabButton")) return "Tab";
  if (traits.includes("Header")) return "Heading";
  return KINDS_IN_BARS.has(type) ? type : GENERIC;
};
const partsOf = (group, views) => {
  const at = views.findIndex(({ type, frame }) => BARS.has(type) && isSameFrame(frame, group.frame));
  if (at < 0) return [];
  const after = views.slice(at + 1);
  const end = after.findIndex(({ frame }) => !isMiddleIn(frame, group.frame));
  return after
    .slice(0, end < 0 ? undefined : end)
    .filter((it) => isNamed(it) && SHOWN_IN_BARS.some((trait) => it.traits.includes(trait)))
    .map((it) => ({ ...it, type: kindInBar(it), isInBar: true, enabled: !it.traits.includes("NotEnabled") }));
};
const withBars = (all, views) =>
  all.flatMap((it) => {
    if (it.type !== "Group") return [it];
    const isListed = (part) => all.some((other) => other !== it && other.AXLabel === part.AXLabel && isSamePlace(part.frame, other.frame));
    const parts = partsOf(it, views);
    return parts.length ? parts.filter((part) => !isListed(part)) : [it];
  });

const SPOKEN = ["Adjustable", "AutoCorrectCandidate", "Button", "Header", "Image", "KeyboardKey", "Link", "SearchField", "StaticText", "TextEntry", "Toggle"];
const SCROLL_BAR = /ScrollIndicator$/;
const KINDS_FROM_INSIDE = [
  ["TabButton", "Tab"],
  ["Toggle", "CheckBox"],
  ["TextEntry", "TextField"],
  ["SearchField", "TextField"],
  ["Link", "Link"],
  ["Button", "Button"],
  ["Adjustable", "Slider"],
  ["Header", "Heading"],
  ["StaticText", "StaticText"],
  ["Image", "Image"],
];
const kindFromInside = ({ type, traits }) => KINDS_FROM_INSIDE.find(([trait]) => traits.includes(trait))?.[1] ?? type;
const isPartOf = (it, whole) => isMiddleIn(it.frame, whole.frame) && (!it.AXLabel || it.traits.includes("Image") || whole.AXLabel?.includes(it.AXLabel));
const listedFromInside = (views) =>
  views
    .filter((it) => isNamed(it) && !it.traits.includes("WebContent") && !SCROLL_BAR.test(it.type) && SPOKEN.some((trait) => it.traits.includes(trait)))
    .reduce((all, it) => (all.some((whole) => isPartOf(it, whole)) ? all : [...all, it]), [])
    .map((it) => ({ ...it, type: kindFromInside(it), enabled: !it.traits.includes("NotEnabled") }));
const isBlank = (all) => all.every(({ type, frame }) => type === "Application" && !frame.width);

const CONTROLS = new Set(["Button", "CheckBox", "Link", "SearchField", "Tab", "TextField"]);
const mayCover = (one, { label, x, y }) =>
  one.isControl && one.label && one.label !== label && x > one.left && x < one.right && y > one.top && y < one.low;
const touched = async (at, how) => (await reads(point(2, at), ...how).catch(() => []))[0];
const coverOf = async (it, all, how) => {
  const others = it.isControl ? all.filter((other) => mayCover(other, it)) : [];
  if (!others.length) return undefined;
  const hit = await touched(it, how);
  return others.find(({ label }) => label === hit?.AXLabel)?.label;
};
const inTheOpen = async (it, titleBars, how) => {
  const bar = titleBars.find(({ x, y, width, height }) => it.x >= x && it.x <= x + width && it.y <= y + height);
  if (!bar || it.isInBar) return it;
  const isIt = (hit) => (hit.AXLabel ?? "") === it.label && isSameFrame(hit.frame, it.frame);
  const isOver = (hit) => hit.traits.includes("StatusBarElement") || isMiddleIn(hit.frame, bar);
  const hit = await touched(it, how);
  if (!hit || isIt(hit) || !isOver(hit)) return it;
  const top = bar.y + bar.height;
  if (it.low <= top) return undefined;
  const shows = { ...it, top, y: Math.round((top + it.low) / 2) };
  const below = await touched(shows, how);
  return below && isIt(below) ? shows : undefined;
};

const frontOf = (all) => all.find(({ type }) => type === "Application")?.AXLabel?.trim();
const isLoadingIn = (all) => frontOf(all) === "Safari" && all.some(({ AXUniqueId }) => AXUniqueId === "StopButton");
const UNANSWERED = /did not respond to an accessibility request.* is ([\w.-]+?)\.?$/s;
const sees = async () => {
  let silent;
  let failed;
  const [told, views] = await Promise.all([
    reads().catch((error) => {
      failed = error;
      return [];
    }),
    reads(FROM_INSIDE).catch(({ message }) => {
      silent = UNANSWERED.exec(message)?.[1];
      return [];
    }),
  ]);
  if (failed && !silent && !views.length) throw failed;
  const how = isBlank(told) ? [FROM_INSIDE] : [];
  const all = how.length ? listedFromInside(views) : withBars(told, views);
  const isKey = ({ traits }) => traits.includes("KeyboardKey") || traits.includes("AutoCorrectCandidate");
  const bottom = Math.min(phone.height, ...all.filter(isKey).map(({ frame }) => frame.y));
  const isTypedIn = ({ traits }) => traits.includes("IsEditing");
  const isInApp = all.some(isTypedIn);
  const isInStatusBar = ({ traits }) => traits.includes("StatusBarElement");
  const isThere = (it) => isNamed(it) && it.type !== "Application" && !isKey(it) && !isInStatusBar(it);
  const its = [...all, ...inPages(views)]
    .filter(isThere)
    .map(({ AXLabel, AXValue, placeholder, type, enabled, traits, frame, isInBar }) => {
      const left = Math.max(0, frame.x);
      const right = Math.min(phone.width, frame.x + frame.width);
      const top = Math.max(0, frame.y);
      const low = Math.min(bottom, frame.y + frame.height);
      const isWideSwitch = traits.includes("Toggle") && !traits.includes("WebContent") && right - left > WIDEST_SWITCH;
      const knob = isWideSwitch && views.find((it) => it.traits.includes("Toggle") && it.frame.width <= WIDEST_SWITCH && isMiddleIn(it.frame, { x: left, y: top, width: right - left, height: low - top }));
      const isEmpty = Boolean(placeholder) && placeholder === AXValue;
      return {
        label: AXLabel ?? "",
        value: isEmpty ? "" : String(AXValue ?? ""),
        placeholder: isEmpty ? placeholder : "",
        kind: type ?? "",
        isOff: enabled === false,
        isChosen: traits.includes("Selected"),
        isTyping: isTypedIn({ traits }) && !(isInApp && traits.includes("WebContent")),
        isInMenu: traits.includes("MenuItem"),
        isControl: CONTROLS.has(type),
        x: Math.round(knob ? knob.frame.x + knob.frame.width / 2 : isWideSwitch ? right - SWITCH_FROM_RIGHT : (left + right) / 2),
        y: Math.round(knob ? knob.frame.y + knob.frame.height / 2 : (top + low) / 2),
        frame,
        isInBar,
        left,
        right,
        top,
        low,
      };
    })
    .filter(({ left, right, top, low }) => left < right && top < low);
  const titleBars = views.filter(({ type }) => type === "NavigationBar").map(({ frame }) => frame);
  const open = (await Promise.all(its.map((it) => inTheOpen(it, titleBars, how)))).filter(Boolean);
  const found = await Promise.all(open.map(async (it) => ({ ...it, under: await coverOf(it, open, how) })));
  return { all: found, isLoading: isLoadingIn(told), silent: found.length ? undefined : silent };
};
const seesOnceStill = async () => {
  const by = Date.now() + READS_WITHIN_MS;
  let picture = await glimpses();
  let its = await sees();
  let readAt = Date.now();
  let sameSince = readAt;
  while (Date.now() - readAt < STILL_ONCE_READ_MS) {
    const now = await glimpses();
    if (now.equals(picture)) continue;
    picture = now;
    const again = await sees();
    readAt = Date.now();
    if (JSON.stringify(again) !== JSON.stringify(its)) sameSince = readAt;
    its = again;
    if (readAt - sameSince > SAYS_THE_SAME_FOR_MS || readAt > by) break;
  }
  return its;
};
const elements = async () => (await sees()).all;

const short = (its) => JSON.stringify(its.length > MOST_LETTERS ? `${its.slice(0, MOST_LETTERS)}…` : its);
const inWords = ({ label, value, placeholder, kind, isOff, isChosen, isTyping, under, x, y }) =>
  `${kind} ${short(label)}${value && value !== label ? ` = ${short(value)}` : ""}${placeholder ? ` with placeholder ${short(placeholder)}` : ""} at ${x},${y}${isOff ? ", off" : ""}${isChosen ? ", chosen" : ""}${isTyping ? ", has the keyboard" : ""}${under ? `, under ${short(under)}` : ""}`;

const spoken = (kind) => kind.replace("StaticText", "Text").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();
const named = ({ kind, label, value }) => {
  const its = (label || value).replace(/\s+/g, " ").trim();
  return `${spoken(kind)} "${its.length > LONGEST_NAME ? `${its.slice(0, LONGEST_NAME - 1)}…` : its}"`;
};
const isAt = async (at) => {
  const isThere = (it) => it && isNamed(it) && it.type !== "Application";
  const its = await touched(at, []);
  const found = isThere(its) ? its : await touched(at, [FROM_INSIDE]);
  if (!isThere(found)) return undefined;
  const { AXLabel, AXValue, type, enabled, traits, frame } = found;
  return {
    kind: type || kindFromInside(found),
    label: AXLabel ?? "",
    value: String(AXValue ?? ""),
    isOff: enabled === false,
    isChosen: traits.includes("Selected"),
    x: Math.round(frame.x + frame.width / 2),
    y: Math.round(frame.y + frame.height / 2),
    frame,
  };
};
const points = async (its, { x, y, ask }) => {
  let found;
  try {
    found = its.isReady && !its.isLocked ? await isAt({ x, y }) : undefined;
  } finally {
    const { frame: box } = found ?? {};
    const pointed = found ? `${named(found)}\nThe person pointed at this on the screen of the ${its.name}. The rest is from the app.\n${inWords(found)}` : "";
    show({ screen: its.id, ask, pointed, box });
  }
};

const LOCKED = "The phone is locked. Press home to wake it, then home again to unlock it.";
const LOADING = "The page is still loading.";
const UNCHANGED = "The screen didn't change.";
const saysNothing = (silent) =>
  silent
    ? `${silent} doesn't answer what's on its screen. If it's still starting, look again. If not, start it again with run, or ask for a picture and tap by place.`
    : "Nothing on the screen says what it is. Ask for a picture and tap by place.";
const describes = async () => {
  if (phone.isLocked) return LOCKED;
  const { all, isLoading, silent } = await seesOnceStill();
  const more = all.length - MOST_LINES;
  const lines = all.length ? all.slice(0, MOST_LINES).map(inWords) : [saysNothing(silent)];
  return [...(isLoading ? [LOADING] : []), ...lines, ...(more > 0 ? [`And ${more} more.`] : [])].join("\n");
};
const acts = async (does) => {
  const [before, small] = [await looksClosely(), await glimpses()];
  await does();
  await settles(small);
  const now = await describes();
  const isSame = !phone.isLocked && before.equals(await looksClosely());
  return isSame ? `${UNCHANGED}\n${now}` : now;
};
const opens = async (does) => {
  const before = await glimpses();
  await does();
  const by = Date.now() + DRAWS_WITHIN_MS;
  await settles(before, OPENS_WITHIN_MS);
  let silentSince;
  while (Date.now() < by) {
    const { all, silent } = await sees();
    silentSince = silent ? (silentSince ?? Date.now()) : undefined;
    if (all.length || Date.now() - silentSince > ANSWERS_ONCE_STARTED_MS) break;
    await settles();
  }
  return describes();
};

const OPENS_NOTHING = /LSApplicationWorkspaceErrorDomain error 115/;
const opensUrl = async (url) => {
  try {
    await simctl("openurl", phone.id, url);
  } catch (error) {
    throw OPENS_NOTHING.test(error.message) ? new Error(`The phone didn't open ${url}. Either no app on it takes that address, or it's at its lock screen, where pressing home unlocks it.`) : error;
  }
};
const opensAddress = async (url) => {
  const before = frontOf(await reads().catch(() => []));
  const isThere = async () => {
    const front = frontOf(await reads());
    const isAnApp = front && front !== before && front !== "Safari";
    if (isAnApp) return true;
    try {
      return inPages(await reads(FROM_INSIDE)).length > 0;
    } catch ({ message }) {
      return UNANSWERED.test(message);
    }
  };
  await opens(() => opensUrl(url));
  if (!/^https?:/i.test(url)) return describes();
  for (const by = Date.now() + DRAWS_WITHIN_MS; Date.now() < by && !(await isThere()); await pause(STILL_FOR_MS));
  await settles();
  return describes();
};

const finds = async (label) => {
  const { all, silent } = await seesOnceStill();
  if (!all.length) throw new Error(saysNothing(silent));
  const wanted = label.toLowerCase();
  const named = all.map((it) => ({ ...it, name: (it.label || it.value || it.placeholder).toLowerCase() }));
  const exact = named.filter(({ name }) => name === wanted);
  const found = exact.length ? exact : named.filter(({ name }) => name.includes(wanted));
  const places = new Set(found.map(({ x, y }) => `${x},${y}`));
  if (places.size === 1) {
    const [{ under, name }] = found;
    if (under) throw new Error(`${short(name)} is under ${short(under)}, which would get the tap. Swipe it into the open first, or tap a place where it shows.`);
    return found[0];
  }
  if (!found.length) throw new Error(`Nothing is called ${JSON.stringify(label)}. There is:\n${all.slice(0, MOST_LINES).map(inWords).join("\n")}`);
  throw new Error(`${found.length} fit ${JSON.stringify(label)}. Tap one by its place:\n${found.map(inWords).join("\n")}`);
};

const fetchesIdb = async () => {
  if (existsSync(companion)) return;
  const url = `https://github.com/facebook/idb/releases/download/v${IDB.version}/idb-companion.macos-arm64.tar.gz`;
  const answer = await fetch(url).catch(() => undefined);
  if (!answer?.ok) throw new Error(`idb, which taps and types on the phone, couldn't be downloaded from ${url}`);
  const its = Buffer.from(await answer.arrayBuffer());
  if (createHash("sha256").update(its).digest("hex") !== IDB.sha256) throw new Error("The idb that was downloaded isn't the one this was made for.");
  const partial = mkdtempSync(join(cache, "partial-"));
  try {
    writeFileSync(join(partial, "idb.tar.gz"), its);
    mkdirSync(join(partial, "idb"));
    await run("tar", ["-xzf", join(partial, "idb.tar.gz"), "-C", join(partial, "idb")]);
    if (!existsSync(companion)) renameSync(join(partial, "idb"), idb);
  } finally {
    rmSync(partial, { recursive: true, force: true });
  }
};

const areOn = async () => {
  const { devices } = await list("devices", "booted");
  return Object.values(devices).flat().filter(({ state }) => state !== "Shutdown");
};
const turnsOffLeftovers = async () => {
  const own = Object.values(phones());
  for (const { udid } of await areOn()) if (own.includes(udid)) await quietly(simctl("shutdown", udid));
};
const hasRoom = async () => {
  await turnsOffLeftovers();
  const on = await areOn();
  const most = Math.max(1, Math.floor(totalmem() / MEMORY_FOR_EACH));
  if (on.length >= most) {
    throw new Error(`${on.length} simulators are on, and this Mac has memory for ${most}. Wait until one is closed. Never close one that isn't yours.`);
  }
  const { bavail, bsize } = await statfs(homedir());
  if (bavail * bsize < DISK_TO_LEAVE) throw new Error("This Mac has less than 10 GB of disk left, and a phone takes 3.");
};

const picks = (all, wanted) => {
  const [{ supportedDeviceTypes: types }] = all;
  if (wanted) {
    const system = all.find((it) => it.supportedDeviceTypes.some(({ name }) => name.toLowerCase() === wanted.toLowerCase()));
    const type = system?.supportedDeviceTypes.find(({ name }) => name.toLowerCase() === wanted.toLowerCase());
    if (type) return { system, type };
    throw new Error(`There's no ${wanted}. There is: ${types.map(({ name }) => name).join(", ")}`);
  }
  const newest = (name) => Number(/^iPhone (\d+) Pro$/.exec(name)?.[1] ?? 0);
  const type = types.reduce((best, it) => (newest(it.name) > newest(best.name) ? it : best));
  return { system: all[0], type };
};

const makes = async ({ system, type }) => {
  const all = phones();
  const kept = all[`${type.name}, ${system.version}`];
  const { devices } = await list("devices");
  if (kept && Object.values(devices).flat().some(({ udid }) => udid === kept)) return kept;
  const leaves = (ids) => writeFileSync(join(data, "clean-up"), ids.map((id) => `${join(devicesFolder, id)}\n`).join(""));
  leaves(Object.values(all));
  const thread = worktree.slice(0, 40);
  const id = (await simctl("create", `${type.name} (meh, ${thread})`, type.identifier, system.identifier)).trim();
  const now = { ...all, [`${type.name}, ${system.version}`]: id };
  writeFileSync(known, JSON.stringify(now));
  leaves(Object.values(now));
  return id;
};

const firstLine = async (its, name) => {
  let told = "";
  its.stderr.on("data", (more) => (told = `${told}${more}`.slice(-2000)));
  const lines = createInterface({ input: its.stdout });
  const over = once(its, "exit").then(() => {
    throw new Error(`${name} didn't start. ${told.trim().split("\n").slice(-3).join("\n")}`);
  });
  quietly(over);
  await Promise.race([once(lines, "line"), over]);
};

const WENT_OFF = "The phone went off meanwhile. Use open if you still need it.";
const isIcon = ({ traits }) => traits.includes("LaunchIcon");
const waitsForIcons = async (its) => {
  for (const by = Date.now() + DRAWS_WITHIN_MS; phone === its && Date.now() < by; await pause(STILL_FOR_MS)) {
    if ((await reads().catch(() => [])).some(isIcon)) return;
  }
};

const starts = async (wanted) => {
  const all = await systems().catch((error) => {
    if (error.lack) showsIfItWorks(error.lack);
    throw error;
  });
  showsIfItWorks({ ready: true });
  if (!MEH_FOR) writeFileSync(join(cache, "tags"), "ready\n");
  const { system, type } = picks(all, wanted);
  if (phone?.name === type.name) return;
  await closes();
  await Promise.all([fetchesIdb(), hasRoom()]);
  const id = await makes({ system, type });
  const its = { id, name: type.name, system: `iOS ${system.version}`, wantsNext: true, watched: new Set(), streams: {} };
  phone = its;
  tell();
  const stdio = ["ignore", "pipe", "pipe"];
  its.boots = spawn(companion, ["--boot", id, "--headless", "1"], { stdio });
  its.isOff = new Promise((done) => its.boots.once("exit", done).once("error", done)).then(() => gone(its));
  try {
    await firstLine(its.boots, "The phone");
    its.folder = socketFolder(id);
    rmSync(its.folder, { recursive: true, force: true });
    mkdirSync(its.folder, { mode: 0o700 });
    const at = join(its.folder, "idb");
    its.serves = spawn(companion, ["--udid", id, "--grpc-domain-sock", at], { stdio });
    its.serves.once("exit", () => gone(its)).once("error", () => gone(its));
    await firstLine(its.serves, "idb");
    its.link = connectHttp("http://localhost", { createConnection: () => connect(at) });
    its.link.on("error", () => gone(its));
    const { width, height, scale } = await takesPicture({ quality: 0.5, scale: 0.2 });
    if (!width || !scale) throw new Error("idb doesn't know how large the screen is");
    its.width = Math.round(width / scale);
    its.height = Math.round(height / scale);
    its.scale = scale;
  } catch (error) {
    gone(its);
    throw error;
  }
  its.isReady = true;
  tell();
  its.watched.forEach((kind) => watches(its, kind));
  await waitsForIcons(its);
  if (phone !== its) throw new Error(WENT_OFF);
};

let closing = Promise.resolve();
const gone = (its) => {
  if (its.isGone) return;
  its.isGone = true;
  closing = its.isOff;
  its.link?.destroy();
  its.serves?.kill();
  its.boots.kill();
  if (its.folder) rmSync(its.folder, { recursive: true, force: true });
  if (phone !== its) return;
  phone = undefined;
  finger = undefined;
  gesture = undefined;
  pulled = undefined;
  tell();
};

const closes = async () => {
  const its = phone;
  if (!its) {
    await closing;
    return false;
  }
  gone(its);
  await its.isOff;
  return true;
};

let starting;
const presses = ({ button: which, choice }) => {
  if (!phone.isReady) return;
  if (choice === "off") quietly(closes());
  else if (choice === "shake") quietly(inTurn(() => does(SHAKE)));
  else if (which === "rotate" || BUTTONS[choice ?? which]) quietly(inTurn(() => press(choice ?? which)));
};
const isReady = async () => {
  if (!starting) {
    if (phone) return;
    throw new Error("No phone is open. Use open first.");
  }
  const isSlow = Symbol("slow");
  const which = await Promise.race([starting, pause(ANSWERS_WITHIN_MS).then(() => isSlow)]);
  if (which === isSlow) throw new Error("It's still starting, which takes about a minute the first time. Call this again.");
};

const place = (at) => {
  if (at.x < 0 || at.y < 0 || at.x >= phone.width || at.y >= phone.height) {
    throw new Error(`The screen is ${phone.width} by ${phone.height}, and ${at.x},${at.y} isn't on it.`);
  }
  return at;
};

const number = { type: "number" };
const within = (value, least, most, name) => {
  if (typeof value === "number" && value >= least && value <= most) return value;
  throw new Error(`${name} goes from ${least} to ${most}.`);
};
const its = (description, properties, required = []) => ({
  description,
  inputSchema: { type: "object", properties, required, additionalProperties: false },
});
const BUNDLE = /^[a-zA-Z0-9][a-zA-Z0-9.-]*$/;
const ARCH = process.arch === "arm64" ? "arm64" : "x86_64";
const takes = (inputs) => ({ _meta: { "tools.meh/takes": inputs } });
const tools = {
  open: {
    ...its(
      "Start a simulated iPhone or iPad of your own, which the person can watch and use too. Call this first. It says how to build for it. Takes up to a minute",
      { model: { type: "string", description: "Such as iPhone 17 Pro or iPad Air 11-inch (M3). Defaults to the newest iPhone Pro" } },
    ),
    does: async ({ model }) => {
      starting ??= starts(model).finally(() => (starting = undefined));
      await isReady();
      const { name, system, id, width, height } = phone;
      return `${name} with ${system} is on. Its screen is ${width} by ${height} points, and places are counted in those.\nBuild for any simulator with xcodebuild -destination 'generic/platform=iOS Simulator' ARCHS=${ARCH}, then give run the .app. It never needs this phone's ID, which is ${id}.`;
    },
  },
  run: {
    ...its("Install an app that was built for the simulator and start it, or open an address or a link into an app", {
      app: { type: "string", description: "Path of the .app folder" },
      url: { type: "string", description: "Such as https://example.com or myapp://item/1" },
    }),
    ...takes({ files: ["app"], addresses: ["url"] }),
    does: async ({ app, url }) => {
      if (!app === !url) throw new Error("Give an app or a url.");
      if (url) return opensAddress(url);
      const folder = resolve(app);
      const asked = run("plutil", ["-extract", "CFBundleIdentifier", "raw", join(folder, "Info.plist")]);
      const { stdout } = await asked.catch((error) => Promise.reject(new Error(said(error))));
      const bundle = stdout.trim();
      if (!BUNDLE.test(bundle)) throw new Error(`${bundle} isn't a bundle ID.`);
      await simctl("install", phone.id, folder);
      return opens(() => simctl("launch", "--terminate-running-process", phone.id, bundle));
    },
  },
  look: {
    ...its("What's on the phone's screen now: each thing's name, value and place", {
      picture: { type: "boolean", description: "A picture instead, for how it looks" },
    }),
    does: async ({ picture }) => {
      await settles();
      if (!picture) return describes();
      const { jpeg } = await takesPicture({ quality: 0.8, scale: 1 / phone.scale });
      return { type: "image", data: jpeg.toString("base64"), mimeType: "image/jpeg" };
    },
  },
  tap: {
    ...its("Tap something by its name or place. Says what's on the screen after", {
      name: { type: "string", description: "As look has it" },
      x: number,
      y: number,
      times: { type: "integer", minimum: 1, maximum: 3, description: "2 for a double tap" },
      seconds: { type: "number", minimum: 0, maximum: 10, description: "To hold it that long" },
    }),
    does: async ({ name, x, y, times = 1, seconds = 0 }) => {
      const at = name === undefined ? place({ x, y }) : place(await finds(name));
      if (typeof at.x !== "number" || typeof at.y !== "number") throw new Error("Give a name, or x and y.");
      const [often, held] = [within(times, 1, 3, "times"), within(seconds, 0, 10, "seconds")];
      phone.touched = at;
      agentIsAt(at, 1);
      const once = held ? holds(at, held) : taps(at);
      const one = [...once, message(3, double(1, 0.05))];
      return acts(() => inTurn(() => does(...Array(often).fill(one).flat())));
    },
  },
  type: {
    ...its("Type into what has the keyboard, or press a key. Tap a field first. Says what's on the screen after", {
      text: { type: "string" },
      key: { enum: Object.keys(CODES).filter((name) => name !== " ") },
    }),
    does: async ({ text: words, key: name }) => {
      if (!words && !name) throw new Error("Give text or a key.");
      return acts(async () => {
        if (words) await inTurn(() => types(words));
        if (name) await inTurn(() => does(...chord(name)));
      });
    },
  },
  swipe: {
    ...its(
      "Move one finger from one place to another. To see further down a page, go up with it. Says what's on the screen after",
      { from_x: number, from_y: number, to_x: number, to_y: number, seconds: { type: "number", minimum: 0.05, maximum: 5 } },
      ["from_x", "from_y", "to_x", "to_y"],
    ),
    does: async ({ from_x, from_y, to_x, to_y, seconds = 0.3 }) => {
      const from = place({ x: from_x, y: from_y });
      const to = place({ x: to_x, y: to_y });
      const lasts = within(seconds, 0.05, 5, "seconds");
      agentIsAt(to);
      return acts(() => inTurn(() => does(message(2, point(1, from), point(2, to), double(5, 5), double(6, lasts)))));
    },
  },
  press: {
    ...its("Press a button of the phone, or turn it on its side and back. Says what's on the screen after", { button: { enum: [...Object.keys(BUTTONS), "rotate"] } }, ["button"]),
    does: async ({ button: which }) => {
      const wasLocked = phone.isLocked;
      const now = await acts(() => inTurn(() => press(which)));
      if (wasLocked && !phone.isLocked) return `That only woke the phone. Press home to unlock it. It goes back to the app that was open.\n${now}`;
      return which === "rotate" ? `Its screen is ${phone.width} by ${phone.height} points now.\n${now}` : now;
    },
  },
  close: {
    ...its("Turn the phone off once you're done, since it takes gigabytes of memory. What's on it stays", {}),
    does: async () => {
      await quietly(starting);
      return (await closes()) ? "It's off." : "No phone was open.";
    },
  },
};

const needsOne = (name) => name !== "open" && name !== "close";
const needsLight = (name) => needsOne(name) && name !== "look" && name !== "press";
const methods = {
  initialize: ({ protocolVersion }) => ({
    protocolVersion,
    capabilities: { tools: {} },
    serverInfo: { name: "ios-simulator", version: "1.0.0" },
  }),
  ping: () => ({}),
  "tools/list": () => ({
    tools: Object.entries(tools).map(([name, { description, inputSchema, _meta }]) => ({ name, description, inputSchema, _meta })),
  }),
  "tools/call": async ({ name, arguments: about = {} }) => {
    calls += 1;
    let used;
    try {
      if (!Object.hasOwn(tools, name)) throw new Error(`There's no tool called ${name}.`);
      if (needsOne(name)) {
        await isReady();
        used = phone;
        if (needsLight(name) && phone.isLocked) throw new Error(LOCKED);
      }
      const answer = await tools[name].does(about);
      return { content: [typeof answer === "string" ? { type: "text", text: answer } : answer] };
    } catch ({ message }) {
      const text = used && phone !== used ? WENT_OFF : message;
      return { content: [{ type: "text", text }], isError: true };
    } finally {
      calls -= 1;
      lastUsed = Date.now();
      if (phone?.isReady) {
        phone.used = (phone.used ?? 0) + 1;
        tell();
      }
    }
  },
};

const end = () => {
  if (phone) gone(phone);
  process.exit();
};
for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) process.once(signal, end);

createInterface({ input: process.stdin })
  .on("line", async (told) => {
    const { id, method, params = {} } = JSON.parse(told);
    if (id === undefined) return;
    const answer = methods[method]
      ? { result: await methods[method](params) }
      : { error: { code: -32601, message: `There's no ${method}` } };
    process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, ...answer })}\n`);
  })
  .on("close", end);

setInterval(() => {
  if (!phone?.watched.size && !calls && !starting && Date.now() - lastUsed > IDLE_MS) end();
}, 30_000);
