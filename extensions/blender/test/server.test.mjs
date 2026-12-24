import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync, writeSync } from "node:fs";
import { createServer, Socket } from "node:net";
import { tmpdir, userInfo } from "node:os";
import { delimiter, join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";
import { kills, wayIn } from "../card.mjs";
import { until as comes } from "../../../scripts/until.mjs";

const FOLDER = process.env.PRETEND_FOLDER;
const notes = (what) => appendFileSync(join(FOLDER, "log"), `${what}\n`);
const PLACE = { at: [1, 2, 3], turn: [90, 0, 45], sees: 40 };

const pretendBlender = (...args) => {
  if (args[0] === "--version") return console.log("Blender 5.2.6 LTS");
  if (args.includes("--python-expr")) return console.log(`DRAWS WITH ${process.env.PRETEND_CARD ?? "SOFTWARE"}`);
  notes("blender");
  const say = (what) => writeSync(4, `${JSON.stringify(what)}\n`);
  const about = { file: "", unsaved: false, side: "agent", shading: "solid" };
  const tells = (more) => say({ about: Object.assign(about, more) });
  const port = Number(args.at(-1));
  createServer((from) =>
    from.on("data", (code) => {
      if (`${code}` === "crash") process.exit(11);
      tells({ unsaved: true });
      from.end("ran");
    }),
  ).listen(port, "127.0.0.1");
  const does = {
    open: ({ file }) => {
      if (about.unsaved) return { error: "it has changes" };
      tells({ file });
      return { is_new: !existsSync(file) };
    },
    look: ({ side = "around" }) =>
      side === "camera" ? { error: "the scene has no camera" } : { picture: `a picture from ${side}`, ...(side === "person" && { place: PLACE }) },
    fresh: () => ({ note: "it changed on disk" }),
    show: ({ to }) => {
      writeFileSync(join(to, "model.glb"), "a model");
      writeFileSync(join(to, "copy.blend"), existsSync("long") ? "a longer copy" : "a copy");
      return {};
    },
    close: () => (about.unsaved ? { error: "it has changes" } : {}),
  };
  const watches = {
    watch: () => say({ picture: "what it looks like", width: 1280, height: 800 }),
    point: ({ asked }) => say({ pointed: "Nose\nThey pointed at Nose", ask: asked }),
    press: ({ button }) => tells(button === "materials" ? { shading: button } : { side: null, slow: true }),
  };
  createInterface({ input: new Socket({ fd: 3 }) }).on("line", (line) => {
    const { ask, do: what, ...more } = JSON.parse(line);
    if (!ask) return watches[what]?.(more);
    const answer = does[what](more);
    say({ answer: ask, ...answer });
    if (what === "close" && !answer.error) process.exit();
  });
  say({ ready: true });
};

const pretendGit = (...args) => {
  const [, folder, what] = args;
  if (what === "init") mkdirSync(join(folder, ".git"));
  if (what === "fetch") notes(`fetch ${args.at(-1)}`);
  if (what === "checkout") mkdirSync(join(folder, "addon"));
};

const pretendUv = (...args) => {
  if (args[0] !== "venv") return;
  const programs = join(args.find((it) => it.startsWith("/")), "bin");
  mkdirSync(programs, { recursive: true });
  writesProgram(join(programs, "python"), "tools");
};

const pretendTools = () => {
  notes("tools");
  const runs = (code) =>
    new Promise((done) => {
      const link = spawnSync(process.execPath, ["-e", `const s = require("net").connect(${process.env.BLENDER_MCP_PORT}, "127.0.0.1", () => s.write(${JSON.stringify(code)})); s.on("error", () => {}).pipe(process.stdout)`]);
      done(`${link.stdout}` || "Empty response from Blender");
    });
  createInterface({ input: process.stdin }).on("line", async (line) => {
    const { id, method, params } = JSON.parse(line);
    if (!id) return;
    const answers = {
      initialize: () => ({}),
      "tools/call": async ({ name, arguments: { code = name } }) => ({
        content: [{ type: "text", text: name.startsWith("search") ? "found in the manual" : await runs(code) }],
      }),
    };
    process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, result: await answers[method](params) })}\n`);
  });
};

const PRETENDS = { blender: pretendBlender, git: pretendGit, uv: pretendUv, tools: pretendTools };
const writesProgram = (at, name) =>
  writeFileSync(at, `#!/bin/sh\nexec '${process.execPath}' '${import.meta.filename}' ${name} "$@"\n`, { mode: 0o755 });

const tests = () => {
  const folder = realpathSync(mkdtempSync(join(tmpdir(), "meh-blender-")));
  const programs = join(folder, "bin");
  const work = join(folder, "work");
  const said = [];
  const answers = new Map();
  let screen;
  let server;
  let last = 0;
  const environment = {
    ...process.env,
    PATH: [programs, process.env.PATH].join(delimiter),
    PLUGIN_DATA: join(folder, "data"),
    MEH_CACHE: join(folder, "cache"),
    MEH_SCREEN: join(folder, "screen"),
    MEH_FOR: "run",
    MEH_PROGRAMS: JSON.stringify({ blender: join(programs, "blender"), uv: join(programs, "uv") }),
    MEH_BLENDER_CARDS: "",
    NODE_TEST_CONTEXT: "",
    PRETEND_FOLDER: folder,
  };
  const command = [join(import.meta.dirname, "..", "server.mjs"), join(import.meta.dirname, "..", "view.py")];
  const log = () => (existsSync(join(folder, "log")) ? readFileSync(join(folder, "log"), "utf8").trim().split("\n") : []);

  before(async () => {
    for (const made of [programs, work, join(folder, "data")]) mkdirSync(made);
    for (const name of ["blender", "git", "uv"]) writesProgram(join(programs, name), name);
    const listening = createServer();
    await new Promise((done) => listening.listen(join(folder, "screen"), done));
    const connected = new Promise((done) => listening.once("connection", done));
    server = spawn(process.execPath, command, { cwd: work, env: environment, stdio: ["pipe", "pipe", "inherit"] });
    createInterface({ input: server.stdout }).on("line", (line) => {
      const { id, result, error } = JSON.parse(line);
      answers.get(id)(result ?? error);
    });
    screen = await connected;
    listening.close();
    createInterface({ input: screen }).on("line", (line) => said.push(JSON.parse(line)));
  });

  after(async () => {
    const isOver = new Promise((done) => server.once("exit", done));
    server.stdin.end();
    await isOver;
    rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
  });

  const ask = (method, params) => {
    last += 1;
    const answered = new Promise((done) => answers.set(last, done));
    server.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: last, method, params })}\n`);
    return answered;
  };
  const call = async (name, its = {}) => {
    const { content, isError } = await ask("tools/call", { name, arguments: its });
    return { said: content.map(({ text, data }) => text ?? data), isError: isError ?? false };
  };
  const use = (what) => screen.write(`${JSON.stringify({ screen: "blender", ...what })}\n`);
  const until = (what) => comes(what, { last: () => said.at(-1) });
  const onScreen = () => said.findLast((it) => it.open)?.open[0];

  test("nothing starts before it's needed", async () => {
    const { tools } = await ask("tools/list", {});
    assert.ok(tools.length === 10 && tools.every(({ description }) => description.length < 220));
    const { said, isError } = await call("get_objects_summary");
    assert.ok(isError && said[0].includes("blender_open"));
    assert.deepEqual(log(), []);
  });

  test("Blender's manual needs no Blender", async () => {
    assert.deepEqual((await call("search_manual_docs", { query: "bevel" })).said, ["found in the manual"]);
    assert.ok(log().includes("tools") && !log().includes("blender"));
  });

  test("a file is open, on the screen too, and looked at", async () => {
    const { said: made } = await call("blender_open", { file: "rocket.blend" });
    assert.deepEqual(made, [`Made ${join(work, "rocket.blend")}. It's empty.`]);
    const { title, about, looks } = await until(onScreen);
    assert.deepEqual({ title, about, looks }, { title: "rocket.blend", about: "What the agent sees", looks: true });
    assert.deepEqual((await call("blender_look", { side: "top" })).said, ["a picture from top"]);
    assert.deepEqual(await call("blender_look", { side: "camera" }), { said: ["the scene has no camera"], isError: true });
    assert.ok((await call("blender_open", { file: "notes.txt" })).isError);
  });

  test("who watches sees it, and says what they mean", async () => {
    use({ do: "watch" });
    const { screen, picture } = await until(() => said.find((it) => it.picture));
    assert.deepEqual({ screen, picture }, { screen: "blender", picture: "what it looks like" });
    use({ do: "point", x: 1, y: 2, ask: 7 });
    const { pointed, ask } = await until(() => said.find((it) => it.pointed));
    assert.match(pointed, /^Nose\n/);
    assert.equal(ask, 7);
    const { buttons, follow, whole } = onScreen();
    assert.ok([follow, whole].every((id) => buttons.some((it) => it.id === id)));
    const [asks] = onScreen().buttons.find(({ id }) => id === "ask").choices;
    assert.equal(asks.say, "Render rocket.blend from where I'm looking, and show me the picture.");
    const lit = () => onScreen().buttons.map(({ id, on }) => (on ? `${id} is on` : id)).join(", ");
    assert.equal(lit(), "follow is on, all, solid is on, materials, ask");
    use({ do: "press", button: "materials" });
    await until(() => lit() === "follow is on, all, solid, materials is on, ask");
    use({ do: "press", button: "follow" });
    await until(() => onScreen().about === "Your view · Drawing");
    assert.equal(lit(), "follow, all, solid, materials is on, ask");
    const [drawn, where] = (await call("blender_look", { side: "person" })).said;
    assert.equal(drawn, "a picture from person");
    assert.match(where, /at \(1\.000, 2\.000, 3\.000\), rotated \(90\.0, 0\.0, 45\.0\)°/);
    use({ do: "unwatch" });
  });

  test("what isn't saved is kept, unless it's dropped", async () => {
    assert.deepEqual((await call("execute_blender_code", { code: "grow" })).said, ["ran", "it changed on disk"]);
    await until(() => onScreen().about.includes("Unsaved"));
    assert.ok((await call("blender_open", { file: "other.blend" })).isError);
    assert.ok((await call("blender_close")).isError);
    assert.deepEqual(await call("blender_close", { drop: true }), { said: ["It's closed."], isError: false });
    await until(() => !onScreen());
  });

  test("a model is shown with its file, and without one that's too large", async () => {
    await call("blender_open", { file: "rocket.blend" });
    assert.ok((await call("blender_show")).said[0].includes("image_show"), "an older meh");
    const greets = (largestFile) => ask("initialize", { protocolVersion: "2025-06-18", capabilities: { extensions: { "tools.meh/card": { largestFile } } } });
    assert.match((await greets(10)).instructions, /with blender_show\.$/);
    assert.equal((await ask("tools/list", {})).tools.length, 11);
    const shown = async () => {
      const { content, _meta } = await ask("tools/call", { name: "blender_show", arguments: {} });
      assert.equal(content[0].text, "Shown rocket.blend.");
      return _meta["tools.meh/card"];
    };
    const reads = async (uri) => {
      const { contents, message } = await ask("resources/read", { uri });
      return contents ? [contents[0].mimeType, atob(contents[0].blob)] : message;
    };
    const [{ name, file, original }, beside] = await Promise.all([shown(), shown()]);
    assert.equal(name, "rocket.blend");
    assert.deepEqual(await reads(file), ["model/gltf-binary", "a model"]);
    assert.deepEqual(await reads(original), ["application/x-blender", "a copy"]);
    assert.deepEqual(await reads(beside.original), ["application/x-blender", "a copy"]);
    assert.match(await reads(file), /Show it again/);
    assert.deepEqual(readdirSync(join(folder, "data/tmp")), []);
    writeFileSync(join(work, "long"), "");
    const next = await shown();
    assert.equal(next.original, undefined);
    assert.deepEqual(await reads(next.file), ["model/gltf-binary", "a model"]);
    await greets(6);
    const tooLarge = await call("blender_show");
    assert.ok(tooLarge.isError && tooLarge.said[0].includes("at most"));
    assert.ok(!(await call("blender_close")).isError);
  });

  test("after a crash the file is opened again, and the agent hears so", async () => {
    await call("blender_open", { file: "rocket.blend" });
    await call("execute_blender_code", { code: "crash" });
    await until(() => !onScreen());
    const { said } = await call("get_objects_summary");
    assert.match(said[1], /rocket\.blend was opened again as it was last saved/);
    assert.equal(log().filter((it) => it.startsWith("fetch")).length, 1);
  });

  test("a device says if it draws without its graphics card", () => {
    const checked = (more) => {
      const { stdout } = spawnSync(process.execPath, command, { env: { ...environment, MEH_FOR: "check", ...more }, encoding: "utf8" });
      return JSON.parse(stdout);
    };
    assert.deepEqual(checked({}), { ready: true });
    const card = join(folder, "card");
    writeFileSync(card, "");
    const withACard = (more) => checked({ MEH_BLENDER_CARDS: card, ...more });
    assert.deepEqual(withACard({ PRETEND_CARD: "AMD" }), { ready: true });
    const unused = withACard({});
    assert.deepEqual([unused.ready, unused.but, unused.locked], [true, "Slow without its graphics card", undefined]);
    assert.match(unused.setup, /such as a driver/);
    chmodSync(card, 0o000);
    if (process.getuid() !== 0) assert.equal(withACard({}).locked, card);
  });

  test("a card opens to who joined its group since they signed in", { skip: process.platform !== "linux" || process.getuid() === 0 }, async () => {
    const card = join(folder, "render");
    writeFileSync(card, "", { mode: 0o000 });
    const { username, gid } = userInfo();
    const words = ["printf", "%s", "it's $HOME"];
    const groups = join(folder, "groups");
    const startsFor = async (members) => {
      writeFileSync(groups, `own:x:${gid}:${members}\n`);
      return (await wayIn([card], groups))?.(words);
    };
    assert.equal(await wayIn([join(folder, "unplugged")], groups), undefined);
    assert.equal(await startsFor(""), undefined);
    assert.equal(await startsFor(username), undefined, "it stays locked");
    writeFileSync(join(programs, "sg"), `#!/bin/sh\nchmod 600 '${card}'\nexec sh -c "$3"\n`, { mode: 0o755 });
    const before = process.env.PATH;
    process.env.PATH = `${programs}${delimiter}${before}`;
    try {
      const [program, ...args] = await startsFor(username);
      assert.equal(program, "sg");
      assert.equal(execFileSync(program, args, { encoding: "utf8" }), words[2]);
    } finally {
      process.env.PATH = before;
    }
  });

  test("ending a program also ends what it started", { skip: process.platform !== "linux" }, async () => {
    const its = spawn("sh", ["-c", `'${process.execPath}' -e 'console.log(1); setInterval(() => {}, 1000)'; true`]);
    const isOver = new Promise((done) => its.stdout.once("close", done));
    await new Promise((done) => its.stdout.once("data", done));
    kills(its);
    await isOver;
  });
};

const [, , name, ...args] = process.argv;
if (PRETENDS[name]) PRETENDS[name](...args);
else tests();
