import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { accessSync, constants, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { statfs } from "node:fs/promises";
import { connect as connectHttp } from "node:http2";
import { connect, createServer } from "node:net";
import { homedir, totalmem } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";

const IDLE_MS = 10 * 60 * 1000;
const ANSWERS_WITHIN_MS = 50_000;
const BOOTS_WITHIN_MS = 120_000;
const SETTLES_WITHIN_MS = 2_500;
const STARTS_WITHIN_MS = 700;
const OPENS_WITHIN_MS = 3_000;
const STILL_FOR_MS = 300;
const STILL_ONCE_READ_MS = 150;
const SAYS_THE_SAME_FOR_MS = 700;
const READS_WITHIN_MS = 4_000;
const DRAWS_WITHIN_MS = 15_000;
const COPIES_WITHIN_MS = 250;
const FINGER_RESTS_AFTER_MS = 120;
const FRAME_IS_OVER_AFTER_MS = 20;
const MEMORY_FOR_EACH = 4 * 1024 ** 3;
const DISK_TO_LEAVE = 10 * 1000 ** 3;
const MOST_LINES = 150;
const MOST_LETTERS = 200;
const EDGE = 24;
const TAPS_WITHIN = 12;
const PRESSURE = 1024;
const UI_DUMP_PATH = "/data/local/tmp/meh-ui.xml";

const MODELS = [
  { id: "pixel_9_pro", name: "Pixel 9 Pro", width: 1080, height: 2424, dpi: 420 },
  { id: "pixel_9", name: "Pixel 9", width: 1080, height: 2424, dpi: 420 },
  { id: "pixel_8", name: "Pixel 8", width: 1080, height: 2400, dpi: 420 },
  { id: "pixel_tablet", name: "Pixel Tablet", width: 1600, height: 2560, dpi: 320 },
];

const API_VERSIONS = {
  30: "11",
  31: "12",
  32: "12L",
  33: "13",
  34: "14",
  35: "15",
  36: "16",
  37: "17",
};

const TAG_ORDER = ["google_apis", "google_apis_playstore", "default", "google_atd"];

const { PLUGIN_DATA: data = "", MEH_CACHE: cache = "", MEH_SCREEN, MEH_FOR, MEH_CHECK, MEH_CLEAN_UP, MEH_WORKTREE_NAME: worktree = "" } = process.env;
const known = join(data, "phones.json");
const avdHome = join(data, "avd");
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const quietly = (asked) => asked?.catch(() => {});

const run = promisify(execFile);
const said = ({ stderr, message }) => stderr?.trim() || message;
const lacks = (missing, fix = {}) => {
  const { about, command } = fix;
  const setup = fix.setup ?? (command && `The person has to run \`${command}\`, since it needs a password.`);
  const how = fix.setup ? `${setup} Ask the person first.` : (setup ?? about);
  return Object.assign(new Error([`This device needs ${missing}.`, how].filter(Boolean).join(" ")), { lack: { missing, ...fix, setup } });
};

const inPath = (name) =>
  (process.env.PATH ?? "")
    .split(delimiter)
    .filter(Boolean)
    .map((folder) => join(folder, name))
    .find(existsSync);

const looksLikeSdk = (folder) =>
  Boolean(folder) && ["emulator", "platform-tools", "system-images"].some((part) => existsSync(join(folder, part)));

const findSdk = () => {
  const fromEnv = [process.env.ANDROID_HOME, process.env.ANDROID_SDK_ROOT].filter(Boolean);
  const fromBin = [inPath("emulator"), inPath("adb")].filter(Boolean).map((bin) => dirname(dirname(bin)));
  const defaults =
    process.platform === "darwin"
      ? [join(homedir(), "Library/Android/sdk")]
      : [join(homedir(), "Android/Sdk"), "/opt/android-sdk", "/usr/lib/android-sdk"];
  return [...fromEnv, ...fromBin, ...defaults].find(looksLikeSdk);
};

const readProps = (file) => {
  if (!existsSync(file)) return {};
  return Object.fromEntries(
    readFileSync(file, "utf8")
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line && !line.startsWith("#") && line.includes("="))
      .map((line) => {
        const at = line.indexOf("=");
        return [line.slice(0, at).trim(), line.slice(at + 1).trim()];
      }),
  );
};

const wantedAbis = () => (process.arch === "arm64" ? ["arm64-v8a"] : ["x86_64", "x86"]);

const androidVersionOf = (api) => {
  const major = Math.floor(Number(api));
  return API_VERSIONS[major] ? `Android ${API_VERSIONS[major]}` : `Android API ${api}`;
};

const listImages = (sdk) => {
  const root = join(sdk, "system-images");
  if (!existsSync(root)) return [];
  const abis = wantedAbis();
  const dirs = (at) =>
    readdirSync(at, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => entry.name);
  const found = [];
  for (const apiDir of dirs(root)) {
    const match = /^android-(.+)$/i.exec(apiDir);
    if (!match) continue;
    const rawApi = match[1];
    const isPreview = !/^\d+(\.\d+)?$/.test(rawApi);
    for (const tagDir of dirs(join(root, apiDir))) {
      for (const abiDir of dirs(join(root, apiDir, tagDir))) {
        if (!abis.includes(abiDir)) continue;
        const folder = join(root, apiDir, tagDir, abiDir);
        if (!existsSync(join(folder, "system.img")) && !existsSync(join(folder, "source.properties"))) continue;
        const props = readProps(join(folder, "source.properties"));
        const api = props["AndroidVersion.ApiLevel"] ?? rawApi;
        found.push({
          api,
          rawApi,
          isPreview,
          tag: props["SystemImage.TagId"] ?? tagDir,
          tagDisplay: props["SystemImage.TagDisplay"] ?? tagDir,
          abi: props["SystemImage.Abi"] ?? abiDir,
          sysdir: `system-images/${apiDir}/${tagDir}/${abiDir}/`,
          version: androidVersionOf(api),
        });
      }
    }
  }
  const tagRank = (tag) => {
    const at = TAG_ORDER.indexOf(tag);
    return at < 0 ? TAG_ORDER.length : at;
  };
  const abiRank = (abi) => {
    const at = abis.indexOf(abi);
    return at < 0 ? abis.length : at;
  };
  return found.sort((one, other) => {
    if (one.isPreview !== other.isPreview) return one.isPreview ? 1 : -1;
    const byApi = other.rawApi.localeCompare(one.rawApi, undefined, { numeric: true });
    if (byApi) return byApi;
    const byTag = tagRank(one.tag) - tagRank(other.tag);
    if (byTag) return byTag;
    return abiRank(one.abi) - abiRank(other.abi);
  });
};

const findAapt2 = (sdk) => {
  const root = join(sdk, "build-tools");
  if (!existsSync(root)) return inPath("aapt2");
  const versions = readdirSync(root, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)
    .sort((one, other) => other.localeCompare(one, undefined, { numeric: true }));
  for (const version of versions) {
    const bin = join(root, version, "aapt2");
    if (existsSync(bin)) return bin;
  }
  return inPath("aapt2");
};

const NO_SDK = {
  about: "It needs the Android SDK, the emulator and a system image. That's a few GB.",
  yourself: "Install Android Studio",
  setup: "Install the Android SDK command-line tools, `platform-tools`, `emulator`, and a system image, or install Android Studio.",
};
const NO_ADB = {
  about: "The Android SDK there has no platform-tools, which bring adb.",
  yourself: "Get them in Android Studio, in its SDK Manager",
  setup: "`sdkmanager 'platform-tools'` installs adb.",
};
const NO_KVM = {
  about: "The emulator needs KVM, and this computer has it turned off or can't do it.",
  yourself: "Turn on virtualization in its BIOS or UEFI settings",
};
const NOT_IN_KVM = {
  about: "The emulator needs KVM, and your user can't use it yet. Run this on that computer, then restart it.",
  command: "sudo usermod -aG kvm $USER",
};
const noImage = (abi) => ({
  about: "The Android SDK there has no system image for this computer. One is about 2 GB.",
  yourself: "Get one in Android Studio, in its Device Manager",
  setup: `\`sdkmanager 'system-images;android-36;google_apis;${abi}'\` gets one, about 2 GB.`,
});

const systems = () => {
  if (process.platform === "win32") throw lacks("Linux or macOS");
  const sdk = findSdk();
  const emulator = (sdk && existsSync(join(sdk, "emulator/emulator")) && join(sdk, "emulator/emulator")) || inPath("emulator");
  const adb = (sdk && existsSync(join(sdk, "platform-tools/adb")) && join(sdk, "platform-tools/adb")) || inPath("adb");
  if (!sdk || !emulator) throw lacks("the Android SDK", NO_SDK);
  if (!adb) throw lacks("Android platform-tools", NO_ADB);
  if (process.platform === "linux") {
    const kvm = process.env.MEH_ANDROID_KVM ?? "/dev/kvm";
    if (!existsSync(kvm)) throw lacks("KVM", NO_KVM);
    try {
      accessSync(kvm, constants.R_OK | constants.W_OK);
    } catch {
      throw lacks("KVM access", NOT_IN_KVM);
    }
  }
  const images = listImages(sdk);
  if (!images.length) throw lacks("an Android system image", noImage(wantedAbis()[0]));
  return { sdk, emulator, adb, aapt2: findAapt2(sdk), images };
};

if (MEH_FOR === "check") {
  let works;
  try {
    systems();
    works = { ready: true };
  } catch (error) {
    if (!error.lack) throw error;
    works = error.lack;
  }
  console.log(JSON.stringify(works));
  process.exit();
}

if (MEH_CHECK) {
  let isReady = false;
  try {
    systems();
    isReady = true;
  } catch {}
  writeFileSync(join(cache, "tags"), isReady ? "ready\n" : "");
  process.exit();
}

const phones = () => (existsSync(known) ? JSON.parse(readFileSync(known, "utf8")) : {});

const adbRun = async (adbPath, serial, args, options = {}) => {
  const full = serial ? ["-s", serial, ...args] : args;
  try {
    return (await run(adbPath, full, { maxBuffer: 32 * 1024 * 1024, ...options })).stdout;
  } catch (error) {
    throw new Error(said(error));
  }
};

const runningEmulators = async (adbPath) => {
  const out = await adbRun(adbPath, undefined, ["devices"]).catch(() => "");
  return out
    .split("\n")
    .slice(1)
    .map((line) => line.trim().split(/\s+/))
    .filter(([serial, state]) => /^emulator-\d+$/.test(serial ?? "") && state !== "offline")
    .map(([serial]) => serial);
};

const isOwn = async (adbPath, serial) => {
  const path = await adbRun(adbPath, serial, ["emu", "avd", "path"], { timeout: 5_000 }).catch(() => "");
  return path.split("\n").some((line) => line.trim().startsWith(join(avdHome, "/")));
};
const turnsOffLeftovers = async (adbPath) => {
  const known = new Set(Object.values(phones()).map((it) => it?.serial).filter(Boolean));
  for (const serial of await runningEmulators(adbPath)) {
    if (known.has(serial) && (await isOwn(adbPath, serial))) await quietly(adbRun(adbPath, serial, ["emu", "kill"], { timeout: 5_000 }));
  }
};

if (MEH_CLEAN_UP) {
  const sdk = findSdk();
  const adbPath = (sdk && existsSync(join(sdk, "platform-tools/adb")) && join(sdk, "platform-tools/adb")) || inPath("adb");
  if (adbPath) await turnsOffLeftovers(adbPath);
  if (existsSync(avdHome)) rmSync(avdHome, { recursive: true, force: true });
  process.exit();
}

const varint = (value) => {
  const out = [];
  let rest = BigInt.asUintN(64, BigInt(Math.trunc(value)));
  for (; rest > 127n; rest >>= 7n) out.push(Number(rest & 127n) | 128);
  return Buffer.from([...out, Number(rest)]);
};
const bytes = (field, its) => Buffer.concat([varint((field << 3) | 2), varint(its.length), its]);
const message = (field, ...parts) => bytes(field, Buffer.concat(parts));
const text = (field, its) => bytes(field, Buffer.from(its));
const whole = (field, its) => Buffer.concat([varint(field << 3), varint(its)]);
const packedFloats = (field, values) => {
  const buf = Buffer.alloc(values.length * 4);
  values.forEach((v, at) => buf.writeFloatLE(v, at * 4));
  return bytes(field, buf);
};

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
    else throw new Error("emulator gRPC said something odd");
    all[key >> 3] = value;
  }
  return all;
};

const framed = (its) => {
  const head = Buffer.alloc(5);
  head.writeUInt32BE(its.length, 1);
  return Buffer.concat([head, its]);
};

const asks = (its, method, hears = () => {}) => {
  const headers = {
    ":method": "POST",
    ":path": `/android.emulation.control.EmulatorController/${method}`,
    "content-type": "application/grpc",
    te: "trailers",
  };
  if (its.token) headers.authorization = `Bearer ${its.token}`;
  const stream = its.link.request(headers);
  let waiting = Buffer.alloc(0);
  let last = Buffer.alloc(0);
  let status;
  const reads = (hdrs) => {
    if (hdrs["grpc-status"] === undefined) return;
    status = { code: Number(hdrs["grpc-status"]), why: decodeURIComponent(hdrs["grpc-message"] ?? "") };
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
      else failed(Object.assign(new Error(status?.why || "emulator gRPC stopped answering"), { code: status?.code }));
    });
  });
  quietly(answer);
  return { answer, send: (buf) => stream.write(framed(buf)), end: () => stream.end(), stop: () => stream.close() };
};

const ask = (method, ...parts) => {
  const asked = asks(phone, method);
  asked.send(Buffer.concat(parts));
  asked.end();
  return asked.answer;
};

const b64 = (s) => Buffer.from(s, "base64");
const ZIGZAG = b64("AAEIEAkCAwoRGCAZEgsEBQwTGiEoMCkiGxQNBgcOFRwjKjE4OTIrJB0WDxceJSwzOjs0LSYfJy41PD02Lzc+Pw==");
const Q_Y = b64("EAsKEBgoMz0MDA4TGjo8Nw4NEBgoOUU4DhEWHTNXUD4SFiU4RG1nTRgjN0BRaHFcMUBOV2d5eGVIXF9icGRnYw==");
const Q_C = b64("ERIYL2NjY2MSFRpCY2NjYxgaOGNjY2NjL0JjY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2NjY2NjYw==");
const HUFF_RAW = {
  ydc: b64("AAEFAQEBAQEBAAAAAAAAAAABAgMEBQYHCAkKCw=="),
  cdc: b64("AAMBAQEBAQEBAQEAAAAAAAABAgMEBQYHCAkKCw=="),
  yac: b64("AAIBAwMCBAMFBQQEAAABfQECAwAEEQUSITFBBhNRYQcicRQygZGhCCNCscEVUtHwJDNicoIJChYXGBkaJSYnKCkqNDU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6g4SFhoeIiYqSk5SVlpeYmZqio6Slpqeoqaqys7S1tre4ubrCw8TFxsfIycrS09TV1tfY2drh4uPk5ebn6Onq8fLz9PX29/j5+g=="),
  cac: b64("AAIBAgQEAwQHBQQEAAECdwABAgMRBAUhMQYSQVEHYXETIjKBCBRCkaGxwQkjM1LwFWJy0QoWJDThJfEXGBkaJicoKSo1Njc4OTpDREVGR0hJSlNUVVZXWFlaY2RlZmdoaWpzdHV2d3h5eoKDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uLj5OXm5+jp6vLz9PX29/j5+g=="),
};

const makeHuff = (raw) => {
  const codes = new Uint32Array(256);
  const lens = new Uint8Array(256);
  let code = 0;
  let at = 16;
  for (let len = 1; len <= 16; len += 1) {
    for (let i = 0; i < raw[len - 1]; i += 1) {
      const sym = raw[at++];
      codes[sym] = code;
      lens[sym] = len;
      code += 1;
    }
    code <<= 1;
  }
  return { codes, lens };
};
const HUFF = Object.fromEntries(Object.entries(HUFF_RAW).map(([k, v]) => [k, makeHuff(v)]));

const COS = new Float64Array(64);
for (let u = 0; u < 8; u += 1) {
  const alpha = u === 0 ? Math.SQRT1_2 / 2 : 0.5;
  for (let x = 0; x < 8; x += 1) COS[u * 8 + x] = alpha * Math.cos(((2 * x + 1) * u * Math.PI) / 16);
}
const TMP = new Float64Array(64);

const fdct = (block, invQ, out) => {
  for (let y = 0; y < 8; y += 1) {
    const row = y * 8;
    for (let u = 0; u < 8; u += 1) {
      const c = u * 8;
      let sum = 0;
      for (let x = 0; x < 8; x += 1) sum += block[row + x] * COS[c + x];
      TMP[row + u] = sum;
    }
  }
  for (let u = 0; u < 8; u += 1) {
    for (let v = 0; v < 8; v += 1) {
      const c = v * 8;
      let sum = 0;
      for (let y = 0; y < 8; y += 1) sum += TMP[y * 8 + u] * COS[c + y];
      const idx = v * 8 + u;
      out[idx] = Math.round(sum * invQ[idx]);
    }
  }
};

const encodeJpeg = (rgb, width, height, quality = 75) => {
  const scale = quality < 50 ? 5000 / quality : 200 - quality * 2;
  const quant = (base) => Uint8Array.from(base, (v) => Math.max(1, Math.min(255, Math.floor((v * scale + 50) / 100))));
  const qy = quant(Q_Y);
  const qc = quant(Q_C);
  const invQy = Float64Array.from(qy, (v) => 1 / v);
  const invQc = Float64Array.from(qc, (v) => 1 / v);

  const chunks = [];
  const push = (...bytesList) => chunks.push(Buffer.from(bytesList));
  const seg = (marker, payload) => push(0xff, marker, (payload.length + 2) >> 8, (payload.length + 2) & 0xff, ...payload);
  push(0xff, 0xd8);
  seg(0xe0, [0x4a, 0x46, 0x49, 0x46, 0x00, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  seg(0xdb, [0, ...ZIGZAG.map((i) => qy[i])]);
  seg(0xdb, [1, ...ZIGZAG.map((i) => qc[i])]);
  seg(0xc0, [8, height >> 8, height & 0xff, width >> 8, width & 0xff, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
  seg(0xc4, [0x00, ...HUFF_RAW.ydc]);
  seg(0xc4, [0x10, ...HUFF_RAW.yac]);
  seg(0xc4, [0x01, ...HUFF_RAW.cdc]);
  seg(0xc4, [0x11, ...HUFF_RAW.cac]);
  seg(0xda, [3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

  let out = Buffer.allocUnsafe(Math.max(4096, Math.floor((width * height) / 2)));
  let pos = 0;
  let bitBuf = 0;
  let bitCount = 0;
  const grow = () => {
    const next = Buffer.allocUnsafe(out.length * 2);
    out.copy(next, 0, 0, pos);
    out = next;
  };
  const emitByte = (b) => {
    if (pos + 2 >= out.length) grow();
    out[pos++] = b;
    if (b === 0xff) out[pos++] = 0x00;
  };
  const writeBits = (val, n) => {
    bitBuf = (bitBuf << n) | (val & ((1 << n) - 1));
    bitCount += n;
    while (bitCount >= 8) {
      bitCount -= 8;
      emitByte((bitBuf >> bitCount) & 0xff);
    }
  };
  const catOf = (v) => {
    let a = v < 0 ? -v : v;
    let c = 0;
    while (a > 0) {
      c += 1;
      a >>= 1;
    }
    return c;
  };
  const encodeBlock = (block, invQ, prevDc, dcHuff, acHuff) => {
    fdct(block, invQ, coeffs);
    const dc = coeffs[0];
    const diff = dc - prevDc;
    const cat = catOf(diff);
    writeBits(dcHuff.codes[cat], dcHuff.lens[cat]);
    if (cat) writeBits(diff < 0 ? diff + (1 << cat) - 1 : diff, cat);
    let zeros = 0;
    for (let i = 1; i < 64; i += 1) {
      const val = coeffs[ZIGZAG[i]];
      if (val === 0) {
        zeros += 1;
        continue;
      }
      while (zeros >= 16) {
        writeBits(acHuff.codes[0xf0], acHuff.lens[0xf0]);
        zeros -= 16;
      }
      const c = catOf(val);
      const sym = (zeros << 4) | c;
      writeBits(acHuff.codes[sym], acHuff.lens[sym]);
      writeBits(val < 0 ? val + (1 << c) - 1 : val, c);
      zeros = 0;
    }
    if (zeros > 0) writeBits(acHuff.codes[0x00], acHuff.lens[0x00]);
    return dc;
  };

  const yBlock = new Float64Array(64);
  const cbBlock = new Float64Array(64);
  const crBlock = new Float64Array(64);
  const coeffs = new Int32Array(64);
  let dcY = 0;
  let dcCb = 0;
  let dcCr = 0;

  for (let my = 0; my < height; my += 16) {
    for (let mx = 0; mx < width; mx += 16) {
      for (let by = 0; by < 2; by += 1) {
        for (let bx = 0; bx < 2; bx += 1) {
          for (let j = 0; j < 8; j += 1) {
            const py = Math.min(height - 1, my + by * 8 + j);
            const row = py * width;
            for (let i = 0; i < 8; i += 1) {
              const px = Math.min(width - 1, mx + bx * 8 + i);
              const off = (row + px) * 3;
              const r = rgb[off];
              const g = rgb[off + 1];
              const b = rgb[off + 2];
              yBlock[j * 8 + i] = 0.299 * r + 0.587 * g + 0.114 * b - 128;
            }
          }
          dcY = encodeBlock(yBlock, invQy, dcY, HUFF.ydc, HUFF.yac);
        }
      }
      for (let j = 0; j < 8; j += 1) {
        const py = Math.min(height - 1, my + j * 2);
        const row = py * width;
        for (let i = 0; i < 8; i += 1) {
          const px = Math.min(width - 1, mx + i * 2);
          const off = (row + px) * 3;
          const r = rgb[off];
          const g = rgb[off + 1];
          const b = rgb[off + 2];
          cbBlock[j * 8 + i] = -0.168736 * r - 0.331264 * g + 0.5 * b;
          crBlock[j * 8 + i] = 0.5 * r - 0.418688 * g - 0.081312 * b;
        }
      }
      dcCb = encodeBlock(cbBlock, invQc, dcCb, HUFF.cdc, HUFF.cac);
      dcCr = encodeBlock(crBlock, invQc, dcCr, HUFF.cdc, HUFF.cac);
    }
  }
  if (bitCount > 0) writeBits((1 << (8 - bitCount)) - 1, 8 - bitCount);
  chunks.push(out.subarray(0, pos), Buffer.from([0xff, 0xd9]));
  return Buffer.concat(chunks);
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
  { id: "back", name: "Back", icon: "arrow-left" },
  { id: "home", name: "Home", icon: "house" },
  { id: "rotate", name: "Rotate", icon: "rotate-cw" },
  {
    id: "more",
    name: "More",
    icon: "ellipsis",
    choices: choices({ overview: "Recents", lock: "Lock", volume_up: "Volume up", volume_down: "Volume down", off: "Turn off" }),
  },
];
const tell = () => {
  const open = phone
    ? [{ id: phone.id, title: phone.name, about: phone.system, buttons: phone.isReady ? PRESSES : [], video: true, used: phone.used }]
    : [];
  const now = JSON.stringify(open);
  if (now === shown) return;
  shown = now;
  show({ open });
};

let line = Promise.resolve();
const inTurn = (does) => {
  const done = line.then(does);
  line = quietly(done);
  return done;
};

const toPanel = ({ x, y }) => {
  const px = Math.round(x * phone.scale);
  const py = Math.round(y * phone.scale);
  const { panelWidth: pw, panelHeight: ph, rotation } = phone;
  let nx = px;
  let ny = py;
  if (rotation === 1) [nx, ny] = [pw - py, px];
  else if (rotation === 2) [nx, ny] = [pw - px, ph - py];
  else if (rotation === 3) [nx, ny] = [py, ph - px];
  return {
    x: Math.max(0, Math.min(pw - 1, nx)),
    y: Math.max(0, Math.min(ph - 1, ny)),
  };
};

const touchMsg = (at, identifier, pressure) => {
  const p = toPanel(at);
  return message(1, whole(1, p.x), whole(2, p.y), whole(3, identifier), whole(4, pressure));
};
const sendTouches = (...contacts) => ask("sendTouch", ...contacts);

const keyEvent = ({ eventType = 2, key, text: words, codeType, keyCode }) => {
  const parts = [];
  if (codeType !== undefined) parts.push(whole(1, codeType));
  parts.push(whole(2, eventType));
  if (keyCode !== undefined) parts.push(whole(3, keyCode));
  if (key !== undefined) parts.push(text(4, key));
  if (words !== undefined) parts.push(text(5, words));
  return ask("sendKey", ...parts);
};

const SYSTEM_KEYS = {
  home: "GoHome",
  back: "GoBack",
  overview: "AppSwitch",
  lock: "Power",
  volume_up: "AudioVolumeUp",
  volume_down: "AudioVolumeDown",
};

const SPECIAL_KEYS = new Set([
  "Enter",
  "Escape",
  "Backspace",
  "Tab",
  "Home",
  "PageUp",
  "Delete",
  "End",
  "PageDown",
  "ArrowRight",
  "ArrowLeft",
  "ArrowDown",
  "ArrowUp",
]);

const MOD_KEYS = { ctrl: "Control", shift: "Shift", alt: "Alt", meta: "Control" };

const setRotation = (rotation) => {
  const wasWide = phone.rotation === 1 || phone.rotation === 3;
  const isWide = rotation === 1 || rotation === 3;
  phone.rotation = rotation;
  phone.width = isWide ? phone.baseHeight : phone.baseWidth;
  phone.height = isWide ? phone.baseWidth : phone.baseHeight;
  if (wasWide !== isWide && phone.isReady) {
    if (phone.watched.has("pictures")) watchesPictures(phone);
    if (phone.watched.has("video")) watchesVideo(phone);
  }
};

const adb = (...args) => adbRun(phone.adb, phone.serial, args);
const shell = (...args) => adb("shell", ...args);
const shQuote = (s) => `'${String(s).replaceAll("'", "'\\''")}'`;

let finger;
const lift = async () => {
  if (!finger) return;
  const { at } = finger;
  finger = undefined;
  await sendTouches(touchMsg(at, 0, 0));
};
const put = async (at) => {
  finger = { at };
  await sendTouches(touchMsg(at, 0, PRESSURE));
};
const move = async (at) => {
  if (!finger) return;
  finger.at = at;
  await sendTouches(touchMsg(at, 0, PRESSURE));
};

const tapsAt = async (at, seconds = 0) => {
  await lift();
  await sendTouches(touchMsg(at, 0, PRESSURE));
  await pause(Math.max(40, Math.round(seconds * 1000)));
  await sendTouches(touchMsg(at, 0, 0));
};

const swipes = async (from, to, seconds = 0.3) => {
  await lift();
  const steps = Math.max(4, Math.min(30, Math.round(seconds * 50)));
  const stepMs = Math.max(10, Math.round((seconds * 1000) / steps));
  await sendTouches(touchMsg(from, 0, PRESSURE));
  for (let i = 1; i <= steps; i += 1) {
    await pause(stepMs);
    const t = i / steps;
    await sendTouches(touchMsg({ x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t }, 0, PRESSURE));
  }
  await sendTouches(touchMsg(to, 0, 0));
};

const pinch = async (from, to) => {
  await lift();
  const center = { x: phone.width / 2, y: phone.height / 2 };
  const mirror = ({ x, y }) => ({ x: 2 * center.x - x, y: 2 * center.y - y });
  const steps = 10;
  for (let i = 0; i <= steps; i += 1) {
    const t = i / steps;
    const p1 = { x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t };
    const p2 = mirror(p1);
    await sendTouches(touchMsg(p1, 0, PRESSURE), touchMsg(p2, 1, PRESSURE));
    if (i < steps) await pause(25);
  }
  await sendTouches(touchMsg(to, 0, 0), touchMsg(mirror(to), 1, 0));
};

const press = async (which) => {
  await lift();
  if (which === "rotate") {
    const next = phone.rotation === 0 ? 1 : 0;
    const angle = next === 1 ? 90 : 0;
    await quietly(shell("settings", "put", "system", "accelerometer_rotation", "1"));
    await ask("setPhysicalModel", whole(1, 1), message(3, packedFloats(1, [0, 0, angle])), whole(4, 1));
    await quietly(shell("settings", "put", "system", "accelerometer_rotation", "0"));
    await quietly(shell("settings", "put", "system", "user_rotation", String(next)));
    setRotation(next);
    return;
  }
  await keyEvent({ eventType: 2, key: SYSTEM_KEYS[which] });
  if (which === "lock") {
    phone.isLocked = !phone.isLocked;
    if (!phone.isLocked) await quietly(shell("wm", "dismiss-keyguard"));
  } else if (which === "home" && phone.isLocked) {
    await keyEvent({ eventType: 2, key: "Power" });
    await quietly(shell("wm", "dismiss-keyguard"));
    phone.isLocked = false;
  }
};

const isAsciiPrintable = (s) => /^[\x20-\x7e\n\t]+$/.test(s);
const putsUp = (its) => ask("setClipboard", text(1, its));
const readsClipboard = async () => {
  const { 1: buf } = fieldsOf(await ask("getClipboard"));
  return buf ? buf.toString("utf8") : "";
};

const pastes = async (its) => {
  await putsUp(its);
  await shell("input", "keyevent", "279");
};

const types = async (its) => {
  await lift();
  if (isAsciiPrintable(its) && its.length <= 200 && !/[\n\t]/.test(its)) {
    await keyEvent({ text: its });
  } else {
    await pastes(its);
  }
};

const chord = async (name, held = []) => {
  await lift();
  const mods = [...new Set(held.map((one) => MOD_KEYS[one]).filter(Boolean))];
  for (const mod of mods) await keyEvent({ eventType: 0, key: mod });
  await keyEvent({ eventType: 2, key: name });
  for (const mod of mods.reverse()) await keyEvent({ eventType: 1, key: mod });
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
      return typeof last === "string" && typeof part === "string" ? [...parts.slice(0, -1), last + part] : [...parts, part];
    }, []);
    for (const part of joined) {
      if (typeof part === "string") await types(part);
      else await chord(part.name, part.held);
    }
  });
  quietly(done);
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

const goesHome = async (from, to) => {
  if (from.y - to.y > EDGE) return press("home");
  await tapsAt(from);
};

const uses = {
  mouse: async ({ is, x, y, button: which, held = {} }) => {
    const at = { x, y };
    if (is === "down") {
      if (which !== "left") return;
      await lift();
      pulled = undefined;
      if (held.alt) gesture = { from: at, ends: pinch };
      else if (y > phone.height - EDGE) gesture = { from: at, ends: goesHome };
      else if (!phone.isLocked) await put(at);
    } else if (is === "moved") {
      await move(at);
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
      await put(inside(by));
      finger.isWheel = true;
    }
    clearTimeout(resting);
    const to = { x: finger.at.x - by.dx, y: finger.at.y - by.dy };
    const at = inside(to);
    await move(at);
    if (at.x !== to.x || at.y !== to.y) return lift();
    resting = setTimeout(() => inTurn(lift), FINGER_RESTS_AFTER_MS);
  },
  text: ({ text: its }) => types(its),
  copy: async ({ cut }) => {
    let copied = "";
    try {
      await putsUp("");
      await shell("input", "keyevent", cut ? "277" : "278");
      await pause(COPIES_WITHIN_MS);
      copied = await readsClipboard();
    } finally {
      show({ screen: phone.id, copied });
    }
  },
};

const keyed = ({ key: name, text: its, held = {} }) => {
  const more = ["shift", "alt"].filter((one) => held[one]);
  if (held.ctrl || held.meta) {
    if (held.shift && name.toLowerCase() === "h") return { name: "GoHome", held: [] };
    if (/^[a-z0-9]$/i.test(name) || SPECIAL_KEYS.has(name)) return { name, held: ["ctrl", ...more] };
    return undefined;
  }
  return SPECIAL_KEYS.has(name) ? { name, held: more } : its;
};

const takesFrame = async (width, height) => {
  const req = Buffer.concat([whole(1, 2), whole(3, width), whole(4, height)]);
  const { 1: fmtBuf, 4: image } = fieldsOf(await ask("getScreenshot", req));
  const fmt = fmtBuf ? fieldsOf(fmtBuf) : {};
  const rot = fmt[2] ? fieldsOf(fmt[2])[1] ?? 0 : 0;
  const imgW = fmt[3] ?? width;
  const imgH = fmt[4] ?? height;
  if (phone.isReady && fmt[2] !== undefined) setRotation(rot);
  return { rgb: image ?? Buffer.alloc(0), width: imgW, height: imgH, rotation: rot };
};

const takesPicture = async ({ quality = 75, scale = 1 } = {}) => {
  const w = Math.max(16, Math.round(phone.width * scale));
  const h = Math.max(16, Math.round(phone.height * scale));
  const frame = await takesFrame(w, h);
  const jpeg = frame.rgb.length >= frame.width * frame.height * 3 ? encodeJpeg(frame.rgb, frame.width, frame.height, quality) : Buffer.alloc(0);
  return { jpeg, rgb: frame.rgb, width: frame.width, height: frame.height };
};

const glimpses = async () => (await takesFrame(Math.max(16, Math.round(phone.width * 0.25)), Math.max(16, Math.round(phone.height * 0.25)))).rgb;
const looksClosely = async () => (await takesFrame(phone.width, phone.height)).rgb;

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
    await pause(80);
  }
};

const sends = () => {
  const { frame, sent } = phone;
  if (!phone.wantsNext || !frame?.rgb.length || (sent && frame.rgb.equals(sent))) return;
  const jpeg = encodeJpeg(frame.rgb, frame.width, frame.height, 70);
  phone.sent = frame.rgb;
  phone.wantsNext = false;
  show({ screen: phone.id, picture: jpeg.toString("base64"), width: phone.width, height: phone.height });
};

const watchesPictures = (its) => {
  its.wantsNext = true;
  its.frame = undefined;
  its.sent = undefined;
  const req = Buffer.concat([whole(1, 2), whole(3, its.width), whole(4, its.height)]);
  const stream = asks(its, "streamScreenshot", (told) => {
    if (phone !== its || its.streams.pictures !== stream) return;
    const { 1: fmtBuf, 4: rgb } = fieldsOf(told);
    const fmt = fmtBuf ? fieldsOf(fmtBuf) : {};
    const imgW = fmt[3] ?? 0;
    const imgH = fmt[4] ?? 0;
    if (!rgb?.length || !imgW || !imgH) return;
    if (fmt[2] !== undefined) setRotation(fieldsOf(fmt[2])[1] ?? 0);
    its.frame = { rgb, width: imgW, height: imgH };
    sends();
  });
  const before = its.streams.pictures;
  its.streams.pictures = stream;
  stream.send(req);
  stream.end();
  before?.stop();
  const again = async () => {
    if (its.streams.pictures !== stream) return;
    its.streams.pictures = undefined;
    await pause(1000);
    if (phone === its && its.watched.has("pictures") && !its.streams.pictures) watchesPictures(its);
  };
  stream.answer.then(again, again);
};

const START_CODE = Buffer.from([0, 0, 0, 1]);
const splitNals = () => {
  let waiting = Buffer.alloc(0);
  return {
    goesOnFrom: (more) => waiting.length > 0 || more.indexOf(START_CODE) === 0,
    more: (more) => {
      waiting = Buffer.concat([waiting, more]);
      const out = [];
      for (;;) {
        const next = waiting.indexOf(START_CODE, START_CODE.length);
        if (next < 0) return out;
        out.push(waiting.subarray(0, next));
        waiting = waiting.subarray(next);
      }
    },
    rest: () => {
      const last = waiting;
      waiting = Buffer.alloc(0);
      return last;
    },
  };
};

const even = (n) => Math.max(16, Math.floor(n / 2) * 2);

const watchesVideo = (its) => {
  const before = its.streams.video;
  const w = even(its.width * 1.5);
  const h = even(its.height * 1.5);
  const proc = spawn(its.adb, ["-s", its.serial, "exec-out", "screenrecord", "--output-format=h264", "--size", `${w}x${h}`, "--bit-rate", "2000000", "-"], {
    stdio: ["ignore", "pipe", "ignore"],
  });
  its.streams.video = proc;
  before?.kill();
  const nals = splitNals();
  let sps;
  let pps;
  let over;
  const isCurrent = () => phone === its && its.streams.video === proc;
  const shows = (nal) => {
    const kind = nal[4] & 31;
    if (kind === 7) sps = nal;
    else if (kind === 8) pps = nal;
    else if (kind === 5) {
      const frame = sps && pps ? Buffer.concat([sps, pps, nal]) : nal;
      proc.hasBegun = true;
      show({ screen: its.id, video: frame.toString("base64"), whole: true, width: its.width, height: its.height });
    } else if (kind === 1 && proc.hasBegun) {
      show({ screen: its.id, video: nal.toString("base64"), whole: false, width: its.width, height: its.height });
    }
  };
  proc.stdout.on("data", (more) => {
    clearTimeout(over);
    if (!isCurrent()) return;
    if (!nals.goesOnFrom(more)) return watchesVideo(its);
    nals.more(more).forEach(shows);
    over = setTimeout(() => isCurrent() && shows(nals.rest()), FRAME_IS_OVER_AFTER_MS);
  });
  const again = async () => {
    if (its.streams.video !== proc) return;
    its.streams.video = undefined;
    await pause(500);
    if (phone === its && its.watched.has("video") && !its.streams.video) watchesVideo(its);
  };
  proc.once("exit", again).once("error", again);
};

const looksAway = (its, kind) => {
  const stream = its.streams[kind];
  its.streams[kind] = undefined;
  if (kind === "pictures") stream?.stop();
  else stream?.kill();
};

createInterface({ input: screen }).on("line", (told) => {
  const { do: what, screen: which, ...about } = JSON.parse(told);
  lastUsed = Date.now();
  if (!phone || phone.id !== which) {
    if (what === "copy") show({ screen: which, copied: "" });
    return;
  }
  if (what === "watch" || what === "unwatch") {
    const kind = about.video ? "video" : "pictures";
    if (what === "unwatch") {
      phone.watched.delete(kind);
      looksAway(phone, kind);
    } else {
      phone.watched.add(kind);
      if (phone.isReady && !phone.streams[kind]) {
        if (kind === "video") watchesVideo(phone);
        else watchesPictures(phone);
      }
    }
  } else if (what === "whole") {
    if (phone.watched.has("video")) watchesVideo(phone);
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

const ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
const unescapeXml = (s) =>
  s.replace(/&(amp|lt|gt|quot|apos|#x?[0-9a-fA-F]+);/g, (_, code) => {
    if (ENTITIES[code]) return ENTITIES[code];
    return String.fromCodePoint(code.startsWith("#x") ? parseInt(code.slice(2), 16) : parseInt(code.slice(1), 10));
  });

const KIND_OF = [
  [/EditText|AutoCompleteTextView/, "TextField"],
  [/Switch|ToggleButton/, "Switch"],
  [/CheckBox|CheckedTextView/, "CheckBox"],
  [/RadioButton/, "RadioButton"],
  [/SeekBar|ProgressBar/, "Slider"],
  [/ImageButton|Button/, "Button"],
  [/TabWidget|TabItem/, "Tab"],
  [/TextView/, "Text"],
  [/ImageView/, "Image"],
  [/WebView/, "WebView"],
];
const kindOf = (cls, attrs) => {
  if (attrs.checkable === "true" && !/Switch|CheckBox|RadioButton/.test(cls)) return "CheckBox";
  for (const [pattern, name] of KIND_OF) if (pattern.test(cls)) return name;
  return attrs.clickable === "true" ? "Button" : cls.split(".").pop() || "View";
};

const SYSTEM_BAR_IDS = /:(id\/)?(status_bar|navigation_bar|home|back|recent_apps|clock|battery|wifi_signal|mobile_signal|statusIcons|system_icons|nav_bar_background|navigationBarBackground|statusBarBackground)$/;

const parseHierarchy = (xml) => {
  const rotMatch = /<hierarchy[^>]*rotation="(\d+)"/.exec(xml);
  const rotation = rotMatch ? Number(rotMatch[1]) : undefined;
  const tagRe = /<(\/?)node\b([^>]*?)(\/?)>/g;
  const attrRe = /([\w-]+)="([^"]*)"/g;
  const stack = [];
  const raw = [];
  for (let m; (m = tagRe.exec(xml)); ) {
    const [, isClose, attrStr, isSelf] = m;
    if (isClose) {
      stack.pop();
      continue;
    }
    const attrs = {};
    for (let a; (a = attrRe.exec(attrStr)); ) attrs[a[1]] = unescapeXml(a[2]);
    const b = /^\[(\d+),(\d+)\]\[(\d+),(\d+)\]$/.exec(attrs.bounds ?? "");
    const node = {
      attrs,
      bounds: b ? { x1: Number(b[1]), y1: Number(b[2]), x2: Number(b[3]), y2: Number(b[4]) } : undefined,
      parent: stack.at(-1),
    };
    raw.push(node);
    if (!isSelf) stack.push(node);
  }
  const elements = [];
  for (const node of raw) {
    const { attrs, bounds, parent } = node;
    if (!bounds || bounds.x2 <= bounds.x1 || bounds.y2 <= bounds.y1) continue;
    if (attrs.package === "com.android.systemui" && SYSTEM_BAR_IDS.test(attrs["resource-id"] ?? "")) continue;
    const textVal = (attrs.text ?? "").trim();
    const desc = (attrs["content-desc"] ?? "").trim();
    const hint = (attrs.hint ?? "").trim();
    const isField = /EditText|AutoCompleteTextView/.test(attrs.class ?? "");
    const isCheckable = attrs.checkable === "true";
    const isClickable = attrs.clickable === "true";
    if (!textVal && !desc && !hint && !isField && !isCheckable) continue;
    const label = desc || (isField ? "" : textVal);
    const value = isCheckable ? (attrs.checked === "true" ? "on" : "off") : isField ? (textVal === hint ? "" : textVal) : desc && textVal && textVal !== desc ? textVal : "";
    const parentLabel = parent ? (parent.attrs["content-desc"] || parent.attrs.text || "").trim() : "";
    if (!isClickable && !isField && !isCheckable && parentLabel && (parentLabel === label || parentLabel === textVal)) continue;
    const left = Math.max(0, Math.round(bounds.x1 / phone.scale));
    const top = Math.max(0, Math.round(bounds.y1 / phone.scale));
    const right = Math.min(phone.width, Math.round(bounds.x2 / phone.scale));
    const low = Math.min(phone.height, Math.round(bounds.y2 / phone.scale));
    if (left >= right || top >= low) continue;
    elements.push({
      label,
      value,
      placeholder: isField ? hint : "",
      kind: kindOf(attrs.class ?? "", attrs),
      isOff: attrs.enabled === "false",
      isChosen: attrs.selected === "true",
      isTyping: isField && attrs.focused === "true",
      x: Math.round((left + right) / 2),
      y: Math.round((top + low) / 2),
    });
  }
  return { rotation, all: elements };
};

const reads = async () => {
  for (const by = Date.now() + DRAWS_WITHIN_MS; ; await pause(STILL_FOR_MS)) {
    try {
      const xml = await shell(`uiautomator dump --compressed ${UI_DUMP_PATH} >/dev/null && cat ${UI_DUMP_PATH}`);
      if (xml.includes("<hierarchy")) {
        const parsed = parseHierarchy(xml);
        if (parsed.rotation !== undefined) setRotation(parsed.rotation);
        return parsed.all;
      }
    } catch (error) {
      if (Date.now() > by) throw new Error(`Couldn't read what's on the screen: ${error.message}`);
    }
    if (Date.now() > by) return [];
  }
};

const seesOnceStill = async () => {
  const by = Date.now() + READS_WITHIN_MS;
  let picture = await glimpses();
  let its = await reads();
  let readAt = Date.now();
  let sameSince = readAt;
  while (Date.now() - readAt < STILL_ONCE_READ_MS) {
    const now = await glimpses();
    if (now.equals(picture)) continue;
    picture = now;
    const again = await reads();
    readAt = Date.now();
    if (JSON.stringify(again) !== JSON.stringify(its)) sameSince = readAt;
    its = again;
    if (readAt - sameSince > SAYS_THE_SAME_FOR_MS || readAt > by) break;
  }
  return its;
};

const short = (its) => JSON.stringify(its.length > MOST_LETTERS ? `${its.slice(0, MOST_LETTERS)}…` : its);
const inWords = ({ label, value, placeholder, kind, isOff, isChosen, isTyping, x, y }) =>
  `${kind} ${short(label)}${value && value !== label ? ` = ${short(value)}` : ""}${placeholder ? ` with hint ${short(placeholder)}` : ""} at ${x},${y}${isOff ? ", off" : ""}${isChosen ? ", chosen" : ""}${isTyping ? ", has the keyboard" : ""}`;

const LOCKED = "The phone is locked. Press home or lock to wake and unlock it.";
const UNCHANGED = "The screen didn't change.";
const SAYS_NOTHING = "Nothing on the screen says what it is. Ask for a picture and tap by place.";

const describes = async () => {
  if (phone.isLocked) return LOCKED;
  const all = await seesOnceStill();
  const more = all.length - MOST_LINES;
  const lines = all.length ? all.slice(0, MOST_LINES).map(inWords) : [SAYS_NOTHING];
  return [...lines, ...(more > 0 ? [`And ${more} more.`] : [])].join("\n");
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
  await settles(before, OPENS_WITHIN_MS);
  return describes();
};

const finds = async (label) => {
  const all = await seesOnceStill();
  if (!all.length) throw new Error(SAYS_NOTHING);
  const wanted = label.toLowerCase();
  const named = all.map((it) => ({ ...it, name: (it.label || it.value || it.placeholder).toLowerCase() }));
  const exact = named.filter(({ name }) => name === wanted);
  const found = exact.length ? exact : named.filter(({ name }) => name.includes(wanted));
  const places = new Set(found.map(({ x, y }) => `${x},${y}`));
  if (places.size === 1) return found[0];
  if (!found.length) throw new Error(`Nothing is called ${JSON.stringify(label)}. There is:\n${all.slice(0, MOST_LINES).map(inWords).join("\n")}`);
  throw new Error(`${found.length} fit ${JSON.stringify(label)}. Tap one by its place:\n${found.map(inWords).join("\n")}`);
};

const hasRoom = async (adbPath) => {
  await turnsOffLeftovers(adbPath);
  const on = await runningEmulators(adbPath);
  const most = Math.max(1, Math.floor(totalmem() / MEMORY_FOR_EACH));
  if (on.length >= most) {
    throw new Error(`${on.length} Android emulators are on, and this machine has memory for ${most}. Wait until one is closed. Never close one that isn't yours.`);
  }
  const { bavail, bsize } = await statfs(data || homedir());
  if (bavail * bsize < DISK_TO_LEAVE) throw new Error("This machine has less than 10 GB of disk left, and an Android emulator needs space for its disk image.");
};

const picks = (wanted) => {
  if (!wanted) return MODELS[0];
  const found = MODELS.find(({ id, name }) => name.toLowerCase() === wanted.toLowerCase() || id === wanted.toLowerCase());
  if (found) return found;
  throw new Error(`There's no ${wanted}. There is: ${MODELS.map(({ name }) => name).join(", ")}`);
};

const freePort = () =>
  new Promise((done, failed) => {
    const server = createServer().once("error", failed);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });

const canBind = (port) =>
  new Promise((done) => {
    const server = createServer();
    server.once("error", () => done(false));
    server.listen(port, "127.0.0.1", () => server.close(() => done(true)));
  });

const freeConsolePort = async (adbPath) => {
  const used = new Set((await runningEmulators(adbPath)).map((serial) => Number(serial.split("-")[1])));
  for (let port = 5554; port <= 5680; port += 2) {
    if (!used.has(port) && (await canBind(port)) && (await canBind(port + 1))) return port;
  }
  throw new Error("All Android emulator ports (5554-5680) are in use.");
};

const gpuMode = () => (process.platform === "darwin" ? "auto" : "swiftshader_indirect");

const makesAvd = (model, image) => {
  const key = `${model.id}_${image.api}_${image.abi}`.replace(/[^a-zA-Z0-9_.-]/g, "_");
  const avdDir = join(avdHome, `${key}.avd`);
  mkdirSync(avdDir, { recursive: true });
  const ini = join(avdHome, `${key}.ini`);
  if (!existsSync(ini)) {
    writeFileSync(ini, `avd.ini.encoding=UTF-8\npath=${avdDir}\npath.rel=avd/${key}.avd\ntarget=android-${image.rawApi}\n`);
  }
  const config = join(avdDir, "config.ini");
  if (!existsSync(config)) {
    const thread = worktree.slice(0, 40);
    const lines = [
      `AvdId=${key}`,
      `abi.type=${image.abi}`,
      `avd.ini.displayname=${model.name} (meh, ${thread})`,
      "avd.ini.encoding=UTF-8",
      "disk.dataPartition.size=4G",
      "hw.accelerometer=yes",
      "hw.audioInput=no",
      "hw.battery=yes",
      `hw.cpu.arch=${image.abi}`,
      "hw.cpu.ncore=4",
      "hw.dPad=no",
      `hw.device.name=${model.id}`,
      "hw.gps=yes",
      "hw.gpu.enabled=yes",
      `hw.gpu.mode=${gpuMode()}`,
      "hw.initialOrientation=portrait",
      "hw.keyboard=yes",
      `hw.lcd.density=${model.dpi}`,
      `hw.lcd.height=${model.height}`,
      `hw.lcd.width=${model.width}`,
      "hw.mainKeys=no",
      "hw.ramSize=2048",
      "hw.sensors.orientation=yes",
      "hw.sensors.proximity=yes",
      `image.sysdir.1=${image.sysdir}`,
      "showDeviceFrame=no",
      "skin.dynamic=yes",
      `tag.display=${image.tagDisplay}`,
      `tag.id=${image.tag}`,
      "vm.heapSize=256",
    ];
    writeFileSync(config, `${lines.join("\n")}\n`);
  }
  return key;
};

const WENT_OFF = "The phone went off meanwhile. Use open if you still need it.";

const waitsForBoot = async (its) => {
  const by = Date.now() + BOOTS_WITHIN_MS;
  while (phone === its && Date.now() < by) {
    if (!its.token && its.iniPath && existsSync(its.iniPath)) {
      const token = readProps(its.iniPath)["grpc.token"];
      if (token) its.token = token;
    }
    if (its.token && (!its.link || its.link.closed || its.link.destroyed)) {
      its.link = connectHttp(`http://127.0.0.1:${its.grpcPort}`);
      its.link.on("error", () => {});
    }
    if (its.link && !its.link.closed && !its.link.destroyed) {
      const asked = asks(its, "getStatus");
      asked.send(Buffer.alloc(0));
      asked.end();
      const status = await asked.answer.catch(() => undefined);
      if (status && fieldsOf(status)[3] === 1) {
        const prop = await adbRun(its.adb, its.serial, ["shell", "getprop", "sys.boot_completed"], { timeout: 3_000 }).catch(() => "");
        if (prop.trim() === "1") return;
      }
    }
    await pause(500);
  }
  if (phone !== its) throw new Error(WENT_OFF);
  throw new Error("The Android emulator took too long to boot.");
};

const starts = async (wanted) => {
  let envInfo;
  try {
    envInfo = systems();
  } catch (error) {
    if (error.lack) showsIfItWorks(error.lack);
    throw error;
  }
  showsIfItWorks({ ready: true });
  if (!MEH_FOR) writeFileSync(join(cache, "tags"), "ready\n");
  const model = picks(wanted);
  if (phone?.name === model.name) return;
  await closes();
  await hasRoom(envInfo.adb);
  const [image] = envInfo.images;
  const avdId = makesAvd(model, image);
  const [consolePort, grpcPort] = await Promise.all([freeConsolePort(envInfo.adb), freePort()]);
  const serial = `emulator-${consolePort}`;
  const scale = model.dpi / 160;
  const baseWidth = Math.round(model.width / scale);
  const baseHeight = Math.round(model.height / scale);
  const its = {
    id: serial,
    serial,
    avdId,
    name: model.name,
    system: image.version,
    adb: envInfo.adb,
    aapt2: envInfo.aapt2,
    grpcPort,
    scale,
    panelWidth: model.width,
    panelHeight: model.height,
    baseWidth,
    baseHeight,
    width: baseWidth,
    height: baseHeight,
    rotation: 0,
    wantsNext: true,
    watched: new Set(),
    streams: {},
  };
  phone = its;
  tell();
  const all = phones();
  writeFileSync(join(data, "clean-up"), "");
  writeFileSync(known, JSON.stringify({ ...all, [avdId]: { serial, avdId } }));
  const emuEnv = {
    ...process.env,
    ANDROID_HOME: envInfo.sdk,
    ANDROID_SDK_ROOT: envInfo.sdk,
    ANDROID_AVD_HOME: avdHome,
  };
  const args = [
    "-avd",
    avdId,
    "-port",
    String(consolePort),
    "-grpc",
    String(grpcPort),
    "-grpc-use-token",
    "-no-window",
    "-no-audio",
    "-no-boot-anim",
    "-gpu",
    gpuMode(),
  ];
  let stderrTail = "";
  its.boots = spawn(envInfo.emulator, args, { env: emuEnv, stdio: ["ignore", "pipe", "pipe"] });
  its.isOff = new Promise((done) => its.boots.once("exit", done).once("error", done)).then(() => gone(its));
  its.boots.stderr.on("data", (more) => (stderrTail = `${stderrTail}${more}`.slice(-2000)));
  createInterface({ input: its.boots.stdout }).on("line", (out) => {
    stderrTail = `${stderrTail}${out}\n`.slice(-2000);
    const ad = /Advertising in: (.+)/.exec(out);
    if (ad) its.iniPath = ad[1].trim();
  });
  try {
    await waitsForBoot(its);
    if (phone !== its) throw new Error(WENT_OFF);
    await quietly(adbRun(its.adb, its.serial, ["shell", "wm", "dismiss-keyguard"], { timeout: 5_000 }));
    await quietly(adbRun(its.adb, its.serial, ["shell", "settings", "put", "secure", "stylus_handwriting_enabled", "0"], { timeout: 5_000 }));
  } catch (error) {
    gone(its);
    throw new Error(stderrTail.trim() ? `${error.message}\n${stderrTail.trim().split("\n").slice(-4).join("\n")}` : error.message);
  }
  its.isReady = true;
  tell();
  if (its.watched.has("pictures")) watchesPictures(its);
  if (its.watched.has("video")) watchesVideo(its);
  await reads().catch(() => []);
  if (phone !== its) throw new Error(WENT_OFF);
};

let closing = Promise.resolve();
const gone = (its) => {
  if (its.isGone) return;
  its.isGone = true;
  closing = its.isOff;
  looksAway(its, "pictures");
  looksAway(its, "video");
  its.link?.destroy();
  its.boots.kill("SIGTERM");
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
  if (its.link && !its.isGone) {
    const asked = asks(its, "setVmState");
    asked.send(whole(1, 5));
    asked.end();
    await quietly(asked.answer);
  }
  gone(its);
  await its.isOff;
  return true;
};

let starting;
const presses = ({ button: which, choice }) => {
  if (!phone.isReady) return;
  if (choice === "off") quietly(closes());
  else if (which === "rotate" || SYSTEM_KEYS[choice ?? which]) quietly(inTurn(() => press(choice ?? which)));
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

const apkInfo = async (apkPath) => {
  if (phone.aapt2) {
    const out = await run(phone.aapt2, ["dump", "badging", apkPath]).then((r) => r.stdout).catch(() => "");
    const pkg = /package: name='([^']+)'/.exec(out)?.[1];
    const activity = /launchable-activity: name='([^']+)'/.exec(out)?.[1];
    if (pkg) return { pkg, activity };
  }
  return undefined;
};

const installAndLaunch = async (app) => {
  const filePath = resolve(app);
  if (!existsSync(filePath)) throw new Error(`Can't find ${app}. Give a path to an .apk file.`);
  const info = await apkInfo(filePath);
  let pkg = info?.pkg;
  const before = pkg ? undefined : new Set((await shell("pm", "list", "packages", "-3")).split("\n").map((l) => l.replace(/^package:/, "").trim()).filter(Boolean));
  await adb("install", "-r", "-g", filePath);
  if (!pkg) {
    const after = (await shell("pm", "list", "packages", "-3")).split("\n").map((l) => l.replace(/^package:/, "").trim()).filter(Boolean);
    pkg = after.find((one) => !before.has(one));
  }
  if (!pkg) throw new Error("Installed the APK, but couldn't determine its package name. Install Android build-tools (aapt2) or launch it by package name.");
  return launches(pkg, info?.activity);
};

const launches = async (pkg, activity) => {
  if (!/^[a-zA-Z][\w.]*$/.test(pkg)) throw new Error(`${pkg} isn't a package name.`);
  await quietly(shell("am", "force-stop", pkg));
  if (activity) {
    const component = activity.startsWith(".") ? `${pkg}/${pkg}${activity}` : `${pkg}/${activity}`;
    return opens(() => shell("am", "start", "-W", "-n", component));
  }
  return opens(() => shell("monkey", "-p", pkg, "-c", "android.intent.category.LAUNCHER", "1"));
};

const leadsHere = async (url) => {
  const { protocol, hostname, port } = URL.canParse(url) ? new URL(url) : {};
  if (!/^https?:$/.test(protocol) || !["localhost", "127.0.0.1"].includes(hostname)) return;
  const to = `tcp:${port || (protocol === "https:" ? 443 : 80)}`;
  await adb("reverse", to, to);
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

const takes = (inputs) => ({ _meta: { "tools.meh/takes": inputs } });
const tools = {
  open: {
    ...its(
      "Start an emulated Android phone or tablet of your own, which the person can watch and use too. Call this first. Takes up to a minute the first time",
      { model: { type: "string", description: `Such as ${MODELS.map(({ name }) => name).join(", ")}. Defaults to ${MODELS[0].name}` } },
    ),
    does: async ({ model }) => {
      starting ??= starts(model).finally(() => (starting = undefined));
      await isReady();
      const { name, system, serial, width, height } = phone;
      return `${name} with ${system} is on. Its screen is ${width} by ${height} dp, and places are counted in those.\nBuild an .apk, then give it to run. It never needs this phone's serial, which is ${serial}.`;
    },
  },
  run: {
    ...its("Install an .apk and launch it, launch an installed package, or open a URL or deep link", {
      app: { type: "string", description: "Path to an .apk file" },
      package: { type: "string", description: "One that's installed, such as com.android.settings" },
      url: { type: "string", description: "Such as https://example.com or myapp://item/1" },
    }),
    ...takes({ files: ["app"], addresses: ["url"] }),
    does: async ({ app, package: installed, url }) => {
      if ([app, installed, url].filter(Boolean).length !== 1) throw new Error("Give an app, a package or a url.");
      if (url) await leadsHere(url);
      if (url) return opens(() => shell(`am start -W -a android.intent.action.VIEW -d ${shQuote(url)}`));
      return installed ? launches(installed) : installAndLaunch(app);
    },
  },
  look: {
    ...its("What's on the phone's screen now: each thing's name, value and place", {
      picture: { type: "boolean", description: "A picture instead, for how it looks" },
    }),
    does: async ({ picture }) => {
      await settles();
      if (!picture) return describes();
      const { jpeg } = await takesPicture({ quality: 80, scale: 1 });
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
      return acts(() =>
        inTurn(async () => {
          for (let i = 0; i < often; i += 1) {
            await tapsAt(at, held);
            if (i + 1 < often) await pause(60);
          }
        }),
      );
    },
  },
  type: {
    ...its("Type into what has the keyboard, or press a key. Tap a field first. Says what's on the screen after", {
      text: { type: "string" },
      key: { enum: [...SPECIAL_KEYS] },
    }),
    does: async ({ text: words, key: name }) => {
      if (!words && !name) throw new Error("Give text or a key.");
      return acts(async () => {
        if (words) await inTurn(() => types(words));
        if (name) await inTurn(() => chord(name));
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
      return acts(() => inTurn(() => swipes(from, to, lasts)));
    },
  },
  press: {
    ...its("Press a button of the phone, or turn it on its side and back. Says what's on the screen after", {
      button: { enum: [...Object.keys(SYSTEM_KEYS), "rotate"] },
    }, ["button"]),
    does: async ({ button: which }) => {
      const now = await acts(() => inTurn(() => press(which)));
      return which === "rotate" ? `Its screen is ${phone.width} by ${phone.height} dp now.\n${now}` : now;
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
    serverInfo: { name: "android-emulator", version: "1.0.0" },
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
