import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer as createHttp } from "node:http2";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";
import { crc32, deflateSync } from "node:zlib";
import { until as comes } from "../../../scripts/until.mjs";
import { films } from "../video_stream.mjs";

const FOLDER = process.env.PRETEND_FOLDER;
const notes = (what) => appendFileSync(join(FOLDER, "log"), `${JSON.stringify(what)}\n`);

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
    else if (kind === 5) all.push([key >> 3, from.readFloatLE((at += 4) - 4)]);
    else {
      const length = number();
      all.push([key >> 3, from.subarray(at, (at += length))]);
    }
  }
  return all;
};
const fields = (from) => Object.fromEntries(decode(from));

const varint = (value) => (value < 128 ? [value] : [(value & 127) | 128, ...varint(value >> 7)]);
const whole = (field, value) => Buffer.from([field << 3, ...varint(value)]);
const bytes = (field, its) => Buffer.concat([Buffer.from([(field << 3) | 2, ...varint(its.length)]), its]);
const msg = (field, ...parts) => bytes(field, Buffer.concat(parts));
const framed = (its) => {
  const head = Buffer.alloc(5);
  head.writeUInt32BE(its.length, 1);
  return Buffer.concat([head, its]);
};

const solidRgb = (w, h, r, g, b) => {
  const buf = Buffer.alloc(w * h * 3);
  for (let i = 0; i < buf.length; i += 3) {
    buf[i] = r;
    buf[i + 1] = g;
    buf[i + 2] = b;
  }
  return buf;
};

const PNG_START = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const word = (it) => {
  const buf = Buffer.alloc(4);
  buf.writeUInt32BE(it);
  return buf;
};
const solidPng = (w, h, ...color) => {
  const chunk = (name, its) => {
    const named = Buffer.concat([Buffer.from(name), its]);
    return Buffer.concat([word(its.length), named, word(crc32(named))]);
  };
  const row = Buffer.concat([Buffer.alloc(1), solidRgb(w, 1, ...color)]);
  const rows = deflateSync(Buffer.concat(Array(h).fill(row)));
  const about = Buffer.concat([word(w), word(h), Buffer.from([8, 2, 0, 0, 0])]);
  return Buffer.concat([PNG_START, chunk("IHDR", about), chunk("IDAT", rows), chunk("IEND", Buffer.alloc(0))]);
};

const isPng = (picture) => Buffer.from(picture, "base64").subarray(0, 8).equals(PNG_START);

const H264_SPS = Buffer.from("000000016742c0298d68088099eee4", "hex");
const H264_PPS = Buffer.from("0000000168ce01a835c8", "hex");
const H264_IDR = Buffer.from("0000000165b80004059fff", "hex");
const H264_SLICE = Buffer.from("0000000141e000112233", "hex");

const XML_MAIN = `<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="9:41" resource-id="com.android.systemui:id/clock" class="android.widget.TextView" package="com.android.systemui" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focused="false" selected="false" bounds="[0,0][120,60]" hint="" />
  <node index="1" text="" resource-id="com.example:id/email" class="android.widget.EditText" package="com.example" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focused="false" selected="false" bounds="[0,262][1080,367]" hint="Email" />
  <node index="2" text="" resource-id="com.example:id/wifi" class="android.widget.Switch" package="com.example" content-desc="Wifi" checkable="true" checked="false" clickable="true" enabled="true" focused="false" selected="false" bounds="[42,394][1012,499]" hint="" />
  <node index="3" text="" resource-id="com.example:id/login_wrap" class="android.widget.LinearLayout" package="com.example" content-desc="Log in" checkable="false" checked="false" clickable="true" enabled="true" focused="false" selected="false" bounds="[262,525][525,630]" hint="">
    <node index="0" text="Log in" resource-id="" class="android.widget.TextView" package="com.example" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focused="false" selected="false" bounds="[262,525][525,630]" hint="" />
  </node>
  <node index="4" text="Ada" resource-id="com.example:id/name" class="android.widget.EditText" package="com.example" content-desc="Name" checkable="false" checked="false" clickable="true" enabled="true" focused="true" selected="false" bounds="[262,787][787,892]" hint="" />
  <node index="5" text="Remove" resource-id="" class="android.widget.Button" package="com.example" content-desc="" checkable="false" checked="false" clickable="true" enabled="false" focused="false" selected="false" bounds="[0,1050][262,1155]" hint="" />
  <node index="6" text="Remove" resource-id="" class="android.widget.Button" package="com.example" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focused="false" selected="false" bounds="[0,1312][262,1417]" hint="" />
  <node index="7" text="Home" resource-id="" class="android.widget.TabWidget" package="com.example" content-desc="" checkable="false" checked="false" clickable="true" enabled="true" focused="false" selected="true" bounds="[0,2100][300,2200]" hint="" />
</hierarchy>`;

const XML_LANDSCAPE = XML_MAIN.replace('rotation="0"', 'rotation="1"');

const pretendEmulator = (...args) => {
  const flag = (name) => {
    const at = args.indexOf(name);
    return at >= 0 ? args[at + 1] : undefined;
  };
  const port = Number(flag("-port") ?? 5554);
  const grpcPort = Number(flag("-grpc") ?? 8554);
  const token = "test-secret-token";
  const iniPath = join(FOLDER, `pid_${process.pid}.ini`);
  writeFileSync(iniPath, `grpc.port=${grpcPort}\ngrpc.token=${token}\nport.serial=${port}\n`);
  writeFileSync(join(FOLDER, "running"), `emulator-${port}`);
  writeFileSync(join(FOLDER, "avd-path"), join(process.env.ANDROID_AVD_HOME, `${flag("-avd")}.avd`));

  let color = [20, 40, 60];
  let rotation = 0;
  let clipboard = "";
  const streamListeners = new Set();
  const bumpColor = () => {
    color = [(color[0] + 37) % 250, (color[1] + 53) % 250, (color[2] + 71) % 250];
  };

  const imageReply = (reqBuf) => {
    const req = fields(reqBuf);
    const w = Math.min(32, req[3] || 16);
    const h = Math.min(32, req[4] || 16);
    const draws = req[1] === 2 ? solidRgb : solidPng;
    const fmt = msg(1, whole(1, req[1] ?? 0), msg(2, whole(1, rotation)), whole(3, w), whole(4, h));
    return Buffer.concat([fmt, bytes(4, draws(w, h, ...color))]);
  };

  const server = createHttp();
  server.on("stream", (stream, headers) => {
    const method = headers[":path"].split("/").pop();
    const auth = headers.authorization;
    let waiting = Buffer.alloc(0);
    let payload = Buffer.alloc(0);
    const ok = auth === `Bearer ${token}`;
    stream.respond({ ":status": 200, "content-type": "application/grpc" }, { waitForTrailers: true });
    let closed = false;
    stream.on("wantTrailers", () => stream.sendTrailers({ "grpc-status": ok ? "0" : "16" }));
    stream.on("close", () => {
      closed = true;
      streamListeners.delete(stream);
    });
    stream.on("data", (more) => {
      waiting = Buffer.concat([waiting, more]);
      while (waiting.length >= 5 && waiting.length >= 5 + waiting.readUInt32BE(1)) {
        const len = waiting.readUInt32BE(1);
        payload = waiting.subarray(5, 5 + len);
        waiting = waiting.subarray(5 + len);
      }
    });
    stream.on("end", () => {
      if (!ok) return stream.end();
      if (method === "getStatus") {
        stream.write(framed(whole(3, 1)));
        stream.end();
      } else if (method === "getScreenshot") {
        stream.write(framed(imageReply(payload)));
        stream.end();
      } else if (method === "streamScreenshot") {
        notes({ stream: "on" });
        stream.write(framed(imageReply(payload)));
        stream.write(framed(imageReply(payload)));
        const reqCopy = Buffer.from(payload);
        setTimeout(() => {
          if (closed) return;
          bumpColor();
          stream.write(framed(imageReply(reqCopy)));
        }, 40);
        streamListeners.add(stream);
      } else if (method === "sendTouch") {
        const touches = decode(payload)
          .filter(([f]) => f === 1)
          .map(([, buf]) => {
            const t = fields(buf);
            return `${t[3] ?? 0}:${t[1] ?? 0},${t[2] ?? 0}:${t[4] ?? 0}`;
          });
        notes({ touch: touches });
        if (!existsSync(join(FOLDER, "still"))) bumpColor();
        stream.end();
      } else if (method === "sendKey") {
        const k = fields(payload);
        notes({
          key: {
            type: k[2] ?? 0,
            key: k[4]?.toString("utf8"),
            text: k[5]?.toString("utf8"),
          },
        });
        if (!existsSync(join(FOLDER, "still"))) bumpColor();
        stream.end();
      } else if (method === "setClipboard") {
        clipboard = fields(payload)[1]?.toString("utf8") ?? "";
        notes({ setClipboard: clipboard });
        stream.end();
      } else if (method === "getClipboard") {
        stream.write(framed(bytes(1, Buffer.from(clipboard))));
        stream.end();
      } else if (method === "setPhysicalModel") {
        const m = fields(payload);
        const vals = m[3] ? fields(m[3])[1] : undefined;
        const z = vals && vals.length >= 12 ? Math.round(vals.readFloatLE(8)) : 0;
        rotation = z === 90 ? 1 : 0;
        notes({ rotate: z });
        bumpColor();
        stream.end();
      } else if (method === "setVmState") {
        notes({ vmState: fields(payload)[1] });
        stream.end();
      } else {
        stream.end();
      }
    });
  });

  const stop = () => {
    rmSync(join(FOLDER, "running"), { force: true });
    for (const s of streamListeners) s.close();
    server.close();
    process.exit(0);
  };
  process.on("SIGTERM", stop);
  server.listen(grpcPort, "127.0.0.1", () => {
    console.log(`Advertising in: ${iniPath}`);
  });
};

const pretendAdb = (...args) => {
  notes({ adb: args });
  const rest = args[0] === "-s" ? args.slice(2) : args;
  const [cmd, ...more] = rest;
  if (cmd === "devices") {
    const running = existsSync(join(FOLDER, "running")) ? readFileSync(join(FOLDER, "running"), "utf8").trim() : "";
    process.stdout.write(`List of devices attached\n${running ? `${running}\tdevice\n` : ""}`);
    return;
  }
  if (cmd === "emu" && more.join(" ") === "avd path") {
    process.stdout.write(`${readFileSync(join(FOLDER, "avd-path"), "utf8")}\r\nOK\r\n`);
    return;
  }
  if (cmd === "emu" && more[0] === "kill") {
    rmSync(join(FOLDER, "running"), { force: true });
    return;
  }
  if (cmd === "install") {
    process.stdout.write("Success\n");
    return;
  }
  if (cmd === "exec-out" && more[0] === "screenrecord") {
    if (existsSync(join(FOLDER, "no-film"))) return void setInterval(() => {}, 1000);
    process.stdout.write(Buffer.concat([H264_SPS, H264_PPS, H264_IDR, H264_SLICE]));
    setInterval(() => existsSync(join(FOLDER, "film-ends")) && process.exit(), 20);
    return;
  }
  if (cmd === "shell") {
    const joined = more.join(" ");
    if (joined.includes("getprop sys.boot_completed")) {
      process.stdout.write("1\n");
      return;
    }
    if (joined.includes("uiautomator dump")) {
      const xml = existsSync(join(FOLDER, "landscape")) ? XML_LANDSCAPE : XML_MAIN;
      process.stdout.write(xml);
      return;
    }
    if (joined.includes("pm list packages")) {
      process.stdout.write("package:com.example.toy\n");
      return;
    }
    if (joined.includes("user_rotation 1")) {
      writeFileSync(join(FOLDER, "landscape"), "");
      return;
    }
    if (joined.includes("user_rotation 0")) {
      rmSync(join(FOLDER, "landscape"), { force: true });
      return;
    }
  }
};

const pretendAapt2 = () => {
  process.stdout.write("package: name='com.example.toy' versionCode='1'\nlaunchable-activity: name='.MainActivity'\n");
};

const programs = { emulator: pretendEmulator, adb: pretendAdb, aapt2: pretendAapt2 };

const tests = () => {
  const folder = realpathSync(mkdtempSync(join(tmpdir(), "meh-android-test-")));
  const sdk = join(folder, "sdk");
  const cache = join(folder, "cache");
  const kvm = join(folder, "kvm");
  const said = [];
  const answers = new Map();
  const abi = process.arch === "arm64" ? "arm64-v8a" : "x86_64";
  const imageDir = join(sdk, "system-images/android-36/google_apis", abi);
  const env = {
    ...process.env,
    NODE_TEST_CONTEXT: "",
    PRETEND_FOLDER: folder,
    HOME: folder,
    ANDROID_HOME: sdk,
    ANDROID_SDK_ROOT: sdk,
    MEH_ANDROID_KVM: kvm,
    PATH: `${join(sdk, "platform-tools")}:${join(sdk, "emulator")}:${process.env.PATH}`,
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
    for (const its of ["data", "cache", "sdk/emulator", "sdk/platform-tools", "sdk/build-tools/36.1.0"]) {
      mkdirSync(join(folder, its), { recursive: true });
    }
    mkdirSync(imageDir, { recursive: true });
    writeFileSync(join(imageDir, "source.properties"), `AndroidVersion.ApiLevel=36\nSystemImage.TagId=google_apis\nSystemImage.TagDisplay=Google APIs\nSystemImage.Abi=${abi}\n`);
    writeFileSync(join(imageDir, "system.img"), "");
    writeFileSync(kvm, "");
    chmodSync(kvm, 0o666);

    const bins = {
      emulator: join(sdk, "emulator/emulator"),
      adb: join(sdk, "platform-tools/adb"),
      aapt2: join(sdk, "build-tools/36.1.0/aapt2"),
    };
    for (const [name, at] of Object.entries(bins)) {
      writeFileSync(at, `#!/bin/sh\nexec "${process.execPath}" "${import.meta.filename}" ${name} "$@"\n`);
      chmodSync(at, 0o755);
    }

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
  const log = () => (existsSync(join(folder, "log")) ? readFileSync(join(folder, "log"), "utf8").trim().split("\n").map((line) => JSON.parse(line)) : []);
  const until = (is) => comes(is, { last: () => log().slice(-10) });
  const alone = (more = {}) => spawnSync(process.execPath, [server], { env: { ...env, ...more }, cwd: folder, encoding: "utf8" });

  test("a check says when the device is ready and what it lacks", () => {
    const check = (more = {}) => {
      const { status, stdout } = alone({ MEH_FOR: "check", PLUGIN_DATA: cache, ...more });
      assert.equal(status, 0);
      return JSON.parse(stdout);
    };
    assert.deepEqual(check(), { ready: true });
    assert.equal(check({ ANDROID_HOME: join(folder, "none"), ANDROID_SDK_ROOT: "", PATH: "/nonexistent" }).missing, "the Android SDK");
    if (process.platform === "linux") {
      const off = check({ MEH_ANDROID_KVM: join(folder, "no-kvm") });
      assert.deepEqual([off.missing, off.command], ["KVM", undefined]);
      assert.match(off.setup, /BIOS/);
      chmodSync(kvm, 0o000);
      const found = check();
      chmodSync(kvm, 0o666);
      if (process.getuid() !== 0) {
        const { missing, locked, command, setup } = found;
        assert.deepEqual([missing, locked, command], ["KVM access", kvm, undefined]);
        assert.match(setup, /what would let it/, "for a device that can't find out by itself");
      }
    }
    const emptySdk = join(folder, "empty-sdk");
    mkdirSync(join(emptySdk, "emulator"), { recursive: true });
    mkdirSync(join(emptySdk, "platform-tools"), { recursive: true });
    writeFileSync(join(emptySdk, "emulator/emulator"), "");
    writeFileSync(join(emptySdk, "platform-tools/adb"), "");
    assert.equal(check({ ANDROID_HOME: emptySdk, ANDROID_SDK_ROOT: emptySdk }).missing, "an Android system image");
    rmSync(join(emptySdk, "platform-tools/adb"));
    assert.equal(check({ ANDROID_HOME: emptySdk, ANDROID_SDK_ROOT: emptySdk, PATH: "/nonexistent" }).missing, "Android platform-tools");

    assert.equal(alone({ MEH_CHECK: "1", PLUGIN_DATA: cache }).status, 0);
    assert.equal(readFileSync(join(cache, "tags"), "utf8").trim(), "ready");
  });

  test("listing tools starts nothing and requires open first", async () => {
    const before = log().length;
    const { tools } = await ask("tools/list", {});
    assert.deepEqual(tools.map(({ name }) => name), ["open", "run", "look", "tap", "type", "swipe", "press", "close"]);
    assert.equal(log().length, before);
    assert.match((await call("look")).text, /Use open first/);
  });

  test("open creates a thread-owned AVD and boots it", async () => {
    const text = await works("open");
    assert.match(text, /^Pixel 9 Pro with Android 16 is on\. Its screen is 411 by 923 dp/);
    assert.match(text, /then give it to run.*serial, which is emulator-\d+/);
    assert.ok(existsSync(join(folder, "data/avd", `pixel_9_pro_36_${abi}.avd/config.ini`)));
    const opened = said.filter((it) => it.open).map(({ open: [one] }) => ({ title: one.title, about: one.about, video: one.video, buttons: one.buttons.map((b) => b.id).join() }));
    assert.equal(opened[0].buttons, "");
    assert.equal(opened.at(-1).buttons, "back,home,rotate,more");
    assert.equal(opened.at(-1).video, true);
    assert.match((await call("open", { model: "Nokia 3310" })).text, /There's no Nokia 3310/);
  });

  test("look reads Android accessibility XML and returns a PNG", async () => {
    const text = await works("look");
    assert.equal(
      text,
      [
        'TextField "" with hint "Email" at 206,120',
        'Switch "Wifi" = "off" at 201,170',
        'Button "Log in" at 150,220',
        'TextField "Name" = "Ada" at 200,320, has the keyboard',
        'Button "Remove" at 50,420, off',
        'Button "Remove" at 50,520',
        'Tab "Home" at 57,819, chosen',
      ].join("\n"),
    );
    const { content } = await call("look", { picture: true });
    assert.deepEqual([content.type, content.mimeType], ["image", "image/png"]);
    assert.ok(isPng(content.data));
  });

  test("tap, swipe and unchanged detection work by name and place", async () => {
    const already = log().length;
    await works("tap", { name: "log in" });
    const touches = log().slice(already).flatMap((it) => it.touch ?? []);
    assert.deepEqual(touches, ["0:394,578:1024", "0:394,578:0"]);

    assert.match((await call("tap", { name: "Remove" })).text, /2 fit "Remove"/);
    assert.match((await call("tap", { name: "Sign up" })).text, /Nothing is called "Sign up"/);
    assert.match((await call("tap", { x: 500, y: 1 })).text, /411 by 923/);

    writeFileSync(join(folder, "still"), "");
    assert.match(await works("tap", { x: 100, y: 200 }), /^The screen didn't change\.\nTextField/);
    rmSync(join(folder, "still"));

    const beforeSwipe = log().length;
    await works("swipe", { from_x: 200, from_y: 600, to_x: 200, to_y: 200, seconds: 0.1 });
    const swipeTouches = log().slice(beforeSwipe).flatMap((it) => it.touch ?? []);
    assert.ok(swipeTouches.length >= 4);
    assert.ok(swipeTouches[0].endsWith(":1024"));
    assert.ok(swipeTouches.at(-1).endsWith(":0"));
  });

  test("type sends ASCII via sendKey and non-ASCII via clipboard paste", async () => {
    const already = log().length;
    await works("type", { text: "hello", key: "Enter" });
    const keys = log().slice(already).map((it) => it.key).filter(Boolean);
    assert.deepEqual(keys, [
      { type: 2, text: "hello" },
      { type: 2, key: "Enter" },
    ]);

    const beforePaste = log().length;
    await works("type", { text: "🎉 café" });
    const pasteLogs = log().slice(beforePaste);
    assert.ok(pasteLogs.some((it) => it.setClipboard === "🎉 café"));
    assert.ok(pasteLogs.some((it) => it.adb?.join(" ").includes("input keyevent 279")));
  });

  test("you can point at things, and see where the agent taps", async () => {
    const { id } = said.findLast((it) => it.open).open[0];
    const points = async (x, y, ask) => {
      screen.write(`${JSON.stringify({ screen: id, do: "point", x, y, over: true, ask })}\n`);
      return until(() => said.find((it) => it.ask === ask));
    };
    writeFileSync(join(folder, "still"), "");
    const { pointed, box } = await points(150, 220, 71);
    assert.match(pointed, /^button "Log in"\nThe person pointed at this on the screen of the Pixel 9 Pro\..*\nButton "Log in" at 150,220$/s);
    assert.ok(box.x < 150 && box.y < 220 && box.width > 0 && box.height > 0);
    assert.equal((await points(-5, -5, 72)).pointed, "");
    const dumps = () => log().filter((it) => JSON.stringify(it).includes("uiautomator dump")).length;
    const before = dumps();
    assert.match((await points(50, 520, 73)).pointed, /^button "Remove"/);
    assert.equal(dumps(), before, "nothing changed, so it isn't read again");
    rmSync(join(folder, "still"));
    const agent = () => said.findLast((it) => it.open).open[0].agent;
    const { clicks } = agent();
    await works("tap", { x: 200, y: 600 });
    assert.deepEqual(agent(), { x: 200, y: 600, clicks: clicks + 1 });
  });

  test("press handles lock, unlock, navigation buttons, and rotation", async () => {
    assert.match(await works("press", { button: "lock" }), /^The phone is locked/);
    assert.match((await call("tap", { x: 100, y: 100 })).text, /^The phone is locked/);
    await works("press", { button: "home" });
    assert.doesNotMatch(await works("look"), /locked/);

    const beforeNav = log().length;
    await works("press", { button: "back" });
    await works("press", { button: "overview" });
    const navKeys = log().slice(beforeNav).map((it) => it.key?.key).filter(Boolean);
    assert.deepEqual(navKeys, ["GoBack", "AppSwitch"]);

    const rotated = await works("press", { button: "rotate" });
    assert.match(rotated, /^Its screen is 923 by 411 dp now\./);
    const beforeRotTap = log().length;
    await works("tap", { x: 100, y: 50 });
    const rotTouch = log().slice(beforeRotTap).flatMap((it) => it.touch ?? [])[0];
    assert.equal(rotTouch, "0:949,263:1024");
    await works("press", { button: "rotate" });
  });

  test("run installs APKs, launches packages, and opens URLs", async () => {
    const apk = join(folder, "app.apk");
    writeFileSync(apk, "fake-apk");
    const already = log().length;
    await works("run", { app: apk });
    const adbCalls = log().slice(already).map((it) => it.adb?.join(" ")).filter(Boolean);
    assert.ok(adbCalls.some((c) => c.includes(`install -r -g ${apk}`)));
    assert.ok(adbCalls.some((c) => c.includes("am start -W -n com.example.toy/com.example.toy.MainActivity")));

    const beforePkg = log().length;
    await works("run", { package: "com.android.settings" });
    assert.ok(log().slice(beforePkg).some((it) => it.adb?.join(" ").includes("monkey -p com.android.settings")));

    const beforeUrl = log().length;
    await works("run", { url: "https://example.com" });
    assert.ok(log().slice(beforeUrl).some((it) => it.adb?.join(" ").includes("android.intent.action.VIEW -d 'https://example.com'")));
    assert.ok(!log().some((it) => it.adb?.includes("reverse")));
    await works("run", { url: "http://localhost:3000/a" });
    assert.ok(log().some((it) => it.adb?.join(" ").endsWith("reverse tcp:3000 tcp:3000")));
    for (const wrong of [{}, { app: apk, package: "com.example.toy" }]) {
      assert.match((await call("run", wrong)).text, /Give an app, a package or a url/);
    }
    assert.match((await call("run", { package: "a; reboot" })).text, /isn't a package name/);
  });

  test("a tool says which input is a file or an address, and how far a number goes", async () => {
    const { tools } = await ask("tools/list", {});
    const marked = tools.filter(({ _meta }) => _meta).map(({ name, _meta }) => [name, _meta]);
    assert.deepEqual(marked, [["run", { "tools.meh/takes": { files: ["app"], addresses: ["url"] } }]]);
    assert.match((await call("tap", { x: 9, y: 9, times: 1e9 })).text, /times goes from 1 to 3/);
    assert.match((await call("tap", { x: 9, y: 9, seconds: 1e9 })).text, /seconds goes from 0 to 10/);
    assert.match((await call("swipe", { from_x: 9, from_y: 9, to_x: 9, to_y: 99, seconds: 1e9 })).text, /seconds goes from 0.05 to 5/);
  });

  test("live screen streams pictures, video, mouse, wheel, keys and copy", async () => {
    const id = said.findLast((it) => it.open)?.open[0].id;
    const tell = (what) => screen.write(`${JSON.stringify({ screen: id, ...what })}\n`);
    const pics = () => said.filter((it) => it.picture);
    const vids = () => said.filter((it) => it.video);

    tell({ do: "watch" });
    await until(() => pics().length === 1);
    tell({ do: "next" });
    await until(() => pics().length === 2);
    assert.ok(pics().every((it) => isPng(it.picture)));
    tell({ do: "unwatch" });

    tell({ do: "watch", video: true });
    await until(() => vids().length >= 2);
    assert.equal(vids()[0].whole, true);
    assert.equal(vids()[1].whole, false);
    assert.equal(vids()[1].video, H264_SLICE.toString("base64"), "the last thing that changed is there, though nothing comes after it");
    const beforeWhole = vids().length;
    tell({ do: "whole" });
    await until(() => vids().length === beforeWhole + 2);
    assert.equal(vids()[beforeWhole].whole, true);

    const asked = () => log().flatMap(({ adb = [] }) => (adb.includes("screenrecord") ? [adb.at(-2)] : []));
    const [starts, shown] = [asked().length, vids().length];
    writeFileSync(join(folder, "no-film"), "");
    tell({ do: "fits", video: true, bits: 1_200_000 });
    tell({ do: "whole" });
    await until(() => asked().length > starts);
    rmSync(join(folder, "no-film"));
    tell({ do: "fits", video: true, bits: 300_000 });
    await until(() => vids().length === shown + 2);
    assert.deepEqual(asked().slice(starts), ["1000000", "500000"], "the first had no whole picture yet");
    assert.equal(vids()[shown].whole, true);

    const again = asked().length;
    writeFileSync(join(folder, "no-film"), "");
    tell({ do: "whole" });
    await until(() => asked().length > again);
    writeFileSync(join(folder, "film-ends"), "");
    await until(() => asked().length > again + 1);
    rmSync(join(folder, "film-ends"));
    rmSync(join(folder, "no-film"));
    tell({ do: "fits", video: true });
    await until(() => vids().length === shown + 4);
    assert.equal(vids()[shown + 2].whole, true, "a new one that shows nothing doesn't keep the video off");
    tell({ do: "unwatch", video: true });

    const beforeInput = log().length;
    tell({ do: "mouse", is: "down", x: 50, y: 100, button: "left", clicks: 1, held: {} });
    tell({ do: "mouse", is: "moved", x: 80, y: 120, button: "left", clicks: 1, held: {} });
    tell({ do: "mouse", is: "up", x: 80, y: 120, button: "left", clicks: 1, held: {} });
    await until(() => log().slice(beforeInput).flatMap((it) => it.touch ?? []).length >= 3);

    const beforePinch = log().length;
    tell({ do: "mouse", is: "down", x: 200, y: 500, button: "left", clicks: 1, held: { alt: true } });
    tell({ do: "mouse", is: "up", x: 200, y: 600, button: "left", clicks: 1, held: { alt: true } });
    await until(() => log().slice(beforePinch).some((it) => it.touch?.length === 2));

    const beforeCopy = said.length;
    tell({ do: "copy" });
    await until(() => said.slice(beforeCopy).some((it) => it.copied !== undefined));
  });

  test("a video that never shows anything is started again, later each time", async ({ mock }) => {
    const adb = join(folder, "silent");
    const starts = `${adb}.log`;
    writeFileSync(adb, `#!/bin/sh\necho >> '${starts}'\nexec sleep 60\n`);
    chmodSync(adb, 0o755);
    const count = () => (existsSync(starts) ? readFileSync(starts, "utf8").length : 0);
    const later = setTimeout;
    const comesTo = async (many) => {
      for (let looks = 0; looks < 500 && count() < many; looks += 1) await new Promise((done) => later(done, 10));
      assert.equal(count(), many);
    };
    mock.timers.enable({ apis: ["setTimeout"] });
    const its = films({ adb, serial: "a", width: 400, height: 800 }, { shows: assert.fail });
    await comesTo(1);
    mock.timers.tick(5_000);
    await comesTo(2);
    mock.timers.tick(5_000);
    await comesTo(2);
    mock.timers.tick(5_000);
    await comesTo(3);
    its.stop();
    mock.timers.tick(60_000);
    await comesTo(3);
  });

  test("a clean-up leaves an emulator alone that took over the port of an old one", () => {
    const data = join(folder, "ended");
    mkdirSync(data);
    const running = readFileSync(join(folder, "running"), "utf8");
    writeFileSync(join(data, "phones.json"), JSON.stringify({ old: { serial: running, avdId: "old" } }));
    assert.equal(alone({ MEH_CLEAN_UP: "1", PLUGIN_DATA: data }).status, 0);
    assert.equal(readFileSync(join(folder, "running"), "utf8"), running);
    assert.ok(existsSync(join(folder, "data/clean-up")));
  });

  test("close shuts down the emulator and MEH_CLEAN_UP removes AVDs", async () => {
    assert.equal(await works("close"), "It's off.");
    assert.equal(await works("close"), "No phone was open.");
    assert.deepEqual(said.findLast((it) => it.open).open, []);
    assert.ok(existsSync(join(folder, "data/avd")));
    assert.equal(alone({ MEH_CLEAN_UP: "1" }).status, 0);
    assert.ok(!existsSync(join(folder, "data/avd")));
  });
};

const [pretend, ...args] = process.argv.slice(2);
if (programs[pretend]) await programs[pretend](...args);
else tests();
