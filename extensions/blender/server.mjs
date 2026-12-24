import { execFile, spawn } from "node:child_process";
import { accessSync, constants, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { connect, createServer } from "node:net";
import { freemem } from "node:os";
import { basename, delimiter, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";

const IDLE_MS = 10 * 60 * 1000;
const STARTS_WITHIN_MS = 60_000;
const ANSWERS_WITHIN_MS = 10_000;
const DRAWS_WITHIN_MS = 60_000;
const LOOKS_FOR_A_CARD_MS = 30_000;
const KEPT_FOR_MS = 2 * 60_000;
const MOST_KEPT = 8;
const LEAST_FREE = 2 * 1024 ** 3;
const TOOLS = {
  url: "https://projects.blender.org/lab/blender_mcp",
  commit: "dbbf836ad4b1025f14a2b3b504c43903f39e0b04",
  packagesUntil: "2026-12-15T00:00:00Z",
};
const ID = "blender";
const CARD = "tools.meh/card";
const { PLUGIN_DATA: data = "", MEH_CACHE: cache = "", MEH_SCREEN, MEH_FOR } = process.env;
const VIEW = process.argv[2];

const run = promisify(execFile);
const quietly = (asked) => asked?.catch(() => {});
const within = (ms, asked, why) => {
  let timer;
  const isLate = new Promise((_, failed) => (timer = setTimeout(() => failed(new Error(why)), ms)));
  return Promise.race([asked, isLate]).finally(() => clearTimeout(timer));
};

const { blender: BLENDER, uv: UV } = JSON.parse(process.env.MEH_PROGRAMS);

const CARDS = "/dev/dri";
const MAKERS_OF_CARDS = ["0x1002", "0x10de", "0x8086"];

const isACard = (name) => {
  const maker = `/sys/class/drm/${name}/device/vendor`;
  return name.startsWith("renderD") && existsSync(maker) && MAKERS_OF_CARDS.includes(readFileSync(maker, "utf8").trim());
};
const cardsHere = () => (process.platform === "linux" && existsSync(CARDS) ? readdirSync(CARDS).filter(isACard).map((name) => join(CARDS, name)) : []);
const cards = process.env.MEH_BLENDER_CARDS?.split(delimiter).filter(Boolean) ?? cardsHere();

const isLocked = (card) => {
  try {
    accessSync(card, constants.R_OK | constants.W_OK);
    return false;
  } catch {
    return true;
  }
};

const DRAWS_WITH = "import gpu; gpu.init(); print('DRAWS WITH', gpu.platform.device_type_get())";
const drawsWithout = async () => {
  const { stdout } = await run(BLENDER, ["--background", "--factory-startup", "--offline-mode", "--python-expr", DRAWS_WITH], {
    env: { ...process.env, BLENDER_USER_RESOURCES: join(data, "blender") },
    timeout: LOOKS_FOR_A_CARD_MS,
  });
  return stdout.includes("DRAWS WITH SOFTWARE");
};
const couldBeFaster = async () => {
  const isWithout = cards.length ? await quietly(drawsWithout()) : false;
  if (isWithout === false) return {};
  const but = "Slow without its graphics card";
  if (cards.every(isLocked)) return { but, locked: cards[0], setup: `The user can't open ${cards[0]}. Find out what would let it.` };
  if (!isWithout) return {};
  return {
    but,
    setup: `The user may open ${cards.find((card) => !isLocked(card))}, and still Blender draws without the graphics card. Find out why, such as a driver that's missing.`,
  };
};

if (MEH_FOR === "check") {
  console.log(JSON.stringify({ ready: true, ...(await couldBeFaster()) }));
  process.exit();
}

const freePort = () =>
  new Promise((done, failed) => {
    const server = createServer().once("error", failed);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });

const port = await freePort();

const fetched = async () => {
  const folder = join(cache, `tools-${TOOLS.commit.slice(0, 12)}`);
  if (existsSync(folder)) return folder;
  mkdirSync(cache, { recursive: true });
  const partly = mkdtempSync(join(cache, "partly-"));
  const git = (...args) => run("git", ["-C", partly, ...args], { env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } });
  const [python, server, packages] = ["python", "mcp", "packages"].map((name) => join(partly, name));
  const uses = (...args) => run(UV, [...args, "--quiet"], { env: { ...process.env, UV_CACHE_DIR: packages } });
  try {
    await git("init", "-q");
    await git("fetch", "-q", "--depth", "1", TOOLS.url, TOOLS.commit);
    await git("checkout", "-q", TOOLS.commit);
    await uses("venv", "--relocatable", python);
    await uses("pip", "install", "--python", python, "--exclude-newer", TOOLS.packagesUntil, server);
    for (const used of [join(partly, ".git"), server, packages]) rmSync(used, { recursive: true, force: true });
    if (!existsSync(folder)) renameSync(partly, folder);
    return folder;
  } catch (error) {
    if (existsSync(folder)) return folder;
    throw new Error(`Blender's tools couldn't be downloaded. ${error.stderr?.trim() || error.message}`);
  } finally {
    rmSync(partly, { recursive: true, force: true });
  }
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

const asks = (send, why) => {
  const waiting = new Map();
  let last = 0;
  return {
    ask: (what) =>
      new Promise((done, failed) => {
        last += 1;
        waiting.set(last, { done, failed });
        send(last, what);
      }),
    answered: (id, answer, error) => {
      const { done, failed } = waiting.get(id) ?? {};
      waiting.delete(id);
      if (error) failed?.(new Error(error));
      else done?.(answer);
    },
    isOver: () => {
      for (const { failed } of waiting.values()) failed(new Error(why()));
      waiting.clear();
    },
  };
};

const program = (command, args, how, why) => {
  const its = spawn(command, args, how);
  let said = "";
  for (const from of [its.stderr, how.isQuiet && its.stdout]) from && from.on("data", (more) => (said = `${said}${more}`.slice(-2000)));
  its.once("error", ({ message }) => (said = message));
  for (const to of its.stdio) to?.on("error", () => {});
  return { its, why: () => `${why} ${said.trim()}`.trim(), isGone: new Promise((done) => its.once("close", done)) };
};

const screen = connect(MEH_SCREEN);
const show = (message) => screen.write(`${JSON.stringify(message)}\n`);
screen.on("error", () => {});

const NAMES = {
  around: "Around",
  camera: "Camera",
  front: "Front",
  back: "Back",
  right: "Right",
  left: "Left",
  top: "Top",
  bottom: "Bottom",
};
const seenAs = (side) => (side === "agent" ? "What the agent sees" : (NAMES[side] ?? "Your view"));
const SHADINGS = { solid: "Solid", materials: "Materials" };
const SHADING_ICONS = { solid: "circle", materials: "contrast" };
const shadings = (about) => Object.entries(SHADINGS).map(([id, name]) => ({ id, name, icon: SHADING_ICONS[id], on: about.shading === id }));
const follows = (about) => ({ id: "follow", name: "Follow the agent", icon: "eye", on: about.side === "agent" });
const ALL = { id: "all", name: "See it all", icon: "scan" };
const requests = (about) => ({
  id: "ask",
  name: "Ask for",
  icon: "message-square",
  choices: [
    { id: "render", name: "Render it from here", say: `Render ${basename(about.file)} from where I'm looking, and show me the picture.` },
    { id: "model", name: "Show the model here", say: `Show me ${basename(about.file)} here, so I can turn it myself.` },
  ],
});

let blender;
let running;
let tools;
let file = "";
let used = 0;
let isWatched = false;
let fits;
let shown = "[]";
let calls = 0;
let largestFile = 0;
let lastUsed = Date.now();

const tell = () => {
  const about = blender?.about;
  const words = about && [seenAs(about.side), about.unsaved && "Unsaved", about.slow && "Drawing"];
  const open = about?.file
    ? [
        {
          id: ID,
          title: basename(about.file),
          icon: "box",
          about: words.filter(Boolean).join(" · "),
          buttons: [follows(about), ALL, ...shadings(about), requests(about)],
          looks: true,
          hovers: true,
          follow: "follow",
          whole: ALL.id,
          used,
        },
      ]
    : [];
  const now = JSON.stringify(open);
  if (now === shown) return;
  shown = now;
  show({ open });
};

const NO_CARD =
  "Blender draws without this computer's graphics card, which is slow in a big scene. Tell the person once: how to change it is in Settings, under Extensions, Blender.";

const remembers = join(data, "open");
const nowOpen = (its) => {
  file = its;
  if (file) writeFileSync(remembers, file);
  else rmSync(remembers, { force: true });
};
if (existsSync(remembers)) file = readFileSync(remembers, "utf8");

const startBlender = async () => {
  if (!BLENDER || !UV) throw new Error("This device has no Blender or no uv any more.");
  if (process.platform === "linux" && freemem() < LEAST_FREE) {
    throw new Error("This device has under 2 GB of memory free, which is too little for Blender. Try again later.");
  }
  const folder = await fetched();
  const temporary = join(data, "tmp");
  mkdirSync(temporary, { recursive: true });
  const how = ["--background", "--factory-startup", "--disable-autoexec", "--offline-mode", "--python-exit-code", "1"];
  const { its, why, isGone } = program(
    BLENDER,
    [...how, "--python", VIEW, "--", join(folder, "addon"), `${port}`],
    {
      stdio: ["ignore", "pipe", "pipe", "pipe", "pipe"],
      env: { ...process.env, BLENDER_USER_RESOURCES: join(data, "blender"), TMPDIR: temporary },
      isQuiet: true,
    },
    "Blender stopped.",
  );
  running = its;
  const send = (what) => its.stdio[3].write(`${JSON.stringify(what)}\n`);
  const { ask, answered, isOver } = asks((id, what) => send({ ask: id, ...what }), why);
  const now = { its, send, ask, isGone };
  isGone.then(() => {
    isOver();
    if (running === its) running = undefined;
    if (blender !== now) return;
    blender = undefined;
    tell();
  });
  let begun;
  const isReady = new Promise((done) => (begun = done));
  eachLine(its.stdio[4], (line) => {
    const { ready, card, answer, error, about, ...more } = JSON.parse(line);
    if (ready) {
      now.lacksCard = card === false && cards.length > 0;
      begun(true);
    } else if (answer) answered(answer, more, error);
    else if (about) {
      now.about = about;
      if (about.file) nowOpen(about.file);
      tell();
    } else show({ screen: ID, ...more });
  });
  const works = await within(STARTS_WITHIN_MS, Promise.race([isReady, isGone]), "Blender didn't start within a minute.").catch((error) => {
    its.kill("SIGKILL");
    throw error;
  });
  if (works !== true) throw new Error(`${why()}${process.platform === "darwin" ? " On a Mac, it can't run in a sandbox yet." : ""}`);
  blender = now;
  if (isWatched) send({ do: "watch" });
  if (isWatched && fits) send(fits);
};

const startTools = async () => {
  const folder = await fetched();
  const { its, why, isGone } = program(
    join(folder, "python/bin/python"),
    ["-m", "blmcp"],
    {
      stdio: ["pipe", "pipe", "pipe"],
      env: { ...process.env, BLENDER_MCP_HOST: "127.0.0.1", BLENDER_MCP_PORT: `${port}` },
    },
    "Blender's tools stopped.",
  );
  const send = (what) => its.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...what })}\n`);
  const { ask, answered, isOver } = asks((id, what) => send({ id, ...what }), why);
  isGone.then(() => {
    isOver();
    if (tools?.its === its) tools = undefined;
  });
  eachLine(its.stdout, (line) => {
    const { id, result, error } = JSON.parse(line);
    if (id !== undefined) answered(id, result, error?.message);
  });
  const hello = { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "meh", version: "1.0.0" } };
  await ask({ method: "initialize", params: hello });
  send({ method: "notifications/initialized" });
  tools = { its, ask };
};

const BUSY = "Blender is still busy with what it was asked before. Its changes come once it's done, so don't run that again. Try this again in a while.";
const asksBlender = (what, ms = ANSWERS_WITHIN_MS) => within(ms, blender.ask(what), BUSY);

const isOpen = async () => {
  if (blender?.hasOpened) return;
  if (!file) throw new Error("No file is open. Open one with blender_open first.");
  await opens(file);
  return `Blender had closed, so ${basename(file)} was opened again as it was last saved.`;
};
const opens = async (path) => {
  if (!blender) await startBlender();
  const its = blender;
  const { is_new: isNew } = await asksBlender({ do: "open", file: path }, DRAWS_WITHIN_MS);
  its.hasOpened = true;
  nowOpen(path);
  return isNew;
};

const text = { type: "string" };
const whole = { type: "integer" };
const its = (description, properties = {}, required = []) => ({
  description,
  inputSchema: { type: "object", properties, required, additionalProperties: false },
});
const SEARCH = [{ query: text, max_results: whole, context: { ...whole, description: "Paragraphs around each result" }, index: { ...whole, description: "Only this result, with its whole section" } }, ["query"]];
const says = (words) => ({ content: [{ type: "text", text: words }] });

const seenFrom = ({ at, turn, sees }) => {
  const [place, rotation] = [at.map((it) => it.toFixed(3)), turn.map((it) => it.toFixed(1))].map((all) => all.join(", "));
  return `The camera is at (${place}), rotated (${rotation})° in XYZ order, with a ${sees}° horizontal field of view.`;
};
const kept = new Map();
const keeps = (files) => {
  for (const [uri, file] of files) {
    kept.set(uri, file);
    setTimeout(() => kept.delete(uri), KEPT_FOR_MS).unref();
  }
  for (const uri of [...kept.keys()].slice(0, -MOST_KEPT)) kept.delete(uri);
};
const inMB = (bytes) => Math.ceil(bytes / 1024 ** 2);
let shows = 0;
const cardOf = (folder, name) => {
  const model = readFileSync(join(folder, "model.glb"));
  if (model.length > largestFile) {
    throw new Error(`As a .glb it's ${inMB(model.length)} MB, and at most ${inMB(largestFile)} MB can be shown. Make its textures smaller, or decimate a copy.`);
  }
  shows += 1;
  const at = `blender://shown/${shows}`;
  const files = [[`${at}/model.glb`, { mimeType: "model/gltf-binary", blob: model.toString("base64") }]];
  const copy = join(folder, "copy.blend");
  if (statSync(copy).size <= largestFile) files.push([`${at}/copy.blend`, { mimeType: "application/x-blender", blob: readFileSync(copy).toString("base64") }]);
  keeps(files);
  const [[file], [original] = []] = files;
  return { name, file, original };
};

const ours = {
  blender_open: {
    ...its("Open a .blend file, or make one if it's not there yet. Do this before anything else", { file: text }, ["file"]),
    does: async ({ file: wanted = "" }) => {
      const path = resolve(wanted);
      if (!path.endsWith(".blend")) throw new Error("Give the path of a .blend file.");
      const isNew = await opens(path);
      return withNotes(says(isNew ? `Made ${path}. It's empty.` : `Opened ${path}.`), [blender.lacksCard && NO_CARD]);
    },
  },
  blender_look: {
    ...its("See the scene. Quick, so look after each change. The person sees what you look at", {
      side: {
        enum: [...Object.keys(NAMES), "sides", "person"],
        description: "sides is four at once: around, front, right and top. person is what the person sees now, with where that is. Default around",
      },
      around: { ...text, description: "An object to look at closely, with its children. Default everything" },
      shading: { enum: Object.keys(SHADINGS), description: "materials takes longer. Default solid" },
      frames: { type: "array", items: whole, maxItems: 4, description: "Up to 4 frames of an animation, in one picture" },
    }),
    does: async ({ side, around, shading, frames }) => {
      const { picture, place } = await asksBlender({ do: "look", side, around, shading, frames }, DRAWS_WITHIN_MS);
      return withNotes({ content: [{ type: "image", data: picture, mimeType: "image/jpeg" }] }, [place && seenFrom(place)]);
    },
  },
  blender_show: {
    ...its("Show the person the model in the conversation, to turn themselves and save. It shows what's visible, also if it isn't saved yet"),
    does: async () => {
      if (!largestFile) throw new Error("This meh can't show it. Export a .glb and use image_show.");
      const folder = mkdtempSync(join(data, "tmp", "show-"));
      try {
        await asksBlender({ do: "show", to: folder }, DRAWS_WITHIN_MS);
        const name = basename(file);
        return { ...says(`Shown ${name}.`), _meta: { [CARD]: cardOf(folder, name) } };
      } finally {
        rmSync(folder, { recursive: true, force: true });
      }
    },
  },
  blender_close: {
    ...its("Close Blender once you're done, since it takes a lot of memory", {
      drop: { type: "boolean", description: "Also if changes aren't saved. They're lost" },
    }),
    does: async ({ drop }) => {
      if (blender) {
        const { its, isGone } = blender;
        if (drop) its.kill("SIGKILL");
        else await asksBlender({ do: "close" });
        await isGone;
      }
      nowOpen("");
      return says("It's closed.");
    },
  },
};
const inBlender = {
  execute_blender_code: its(
    "Run Python in Blender, with bpy. Assign a dict to `result` to get data back. Only bpy.ops.wm.save_mainfile() saves",
    { code: text },
    ["code"],
  ),
  get_objects_summary: its("The scene's collections and the objects in them"),
  get_object_detail_summary: its("An object's transforms, modifiers, constraints and materials", { name: text }, ["name"]),
  get_blendfile_summary_missing_files: its("Files that the .blend uses, but that aren't there"),
};
const inBooks = {
  search_api_docs: its("Search the reference of Blender's Python API. All words have to match", ...SEARCH),
  get_python_api_docs: its("The reference of one thing, such as bpy.types.Object", { identifier: text }, ["identifier"]),
  search_manual_docs: its("Search Blender's manual. All words have to match", ...SEARCH),
};
const all = { ...ours, ...inBlender, ...inBooks };
const NEEDS_A_FILE = ["blender_look", "blender_show"];
const canBeUsed = ([name]) => name !== "blender_show" || largestFile > 0;

const instructions = () => `Use this instead of running blender yourself: the person watches it live, and can turn their view and point at things. It's your own, without a window.
Open a file with blender_open, change it with execute_blender_code, and check each step with blender_look.
Work in small scripts, so the person sees it grow. Save when something is worth keeping: nothing saves by itself.
Set the mode, the selection and the active object yourself before an operator needs them.
For a real render, use bpy.ops.render.render(write_still=True) with few samples first, since Blender does nothing else meanwhile.
To let the person turn the model themselves, ${largestFile ? "show it with blender_show" : "export a .glb and show it with image_show"}.`;

const uses = async (name, about) => {
  if (Object.hasOwn(ours, name)) {
    const again = NEEDS_A_FILE.includes(name) ? await isOpen() : undefined;
    return withNotes(await ours[name].does(about), [again]);
  }
  const called = { method: "tools/call", params: { name, arguments: about } };
  if (Object.hasOwn(inBooks, name)) return asksTools(called);
  if (!Object.hasOwn(inBlender, name)) throw new Error(`There's no tool called ${name}.`);
  const again = await isOpen();
  const { note } = await asksBlender({ do: "fresh", changes: name === "execute_blender_code" });
  const answer = await asksTools(called);
  return withNotes(answer, [again, note]);
};
const asksTools = async (called) => {
  if (!tools) await startTools();
  return tools.ask(called);
};
const withNotes = (answer, notes) => {
  const more = notes.filter(Boolean).map((note) => ({ type: "text", text: note }));
  return { ...answer, content: [...answer.content, ...more] };
};

let turn = Promise.resolve();
const inTurn = (does) => {
  const its = turn.then(does);
  turn = quietly(its);
  return its;
};

const methods = {
  initialize: ({ protocolVersion, capabilities }) => {
    largestFile = capabilities?.extensions?.[CARD]?.largestFile ?? 0;
    return {
      protocolVersion,
      capabilities: { tools: {}, resources: {} },
      serverInfo: { name: "blender", version: "1.0.0" },
      instructions: instructions(),
    };
  },
  ping: () => ({}),
  "tools/list": () => ({
    tools: Object.entries(all).filter(canBeUsed).map(([name, { description, inputSchema }]) => ({ name, description, inputSchema })),
  }),
  "resources/read": ({ uri }) => {
    const file = kept.get(uri);
    if (!file) throw new Error("That was only kept until it was read. Show it again.");
    kept.delete(uri);
    return { contents: [{ uri, ...file }] };
  },
  "tools/call": async ({ name, arguments: about = {} }) => {
    calls += 1;
    try {
      return await inTurn(() => uses(name, about));
    } catch ({ message }) {
      return { ...says(message), isError: true };
    } finally {
      calls -= 1;
      lastUsed = Date.now();
      if (blender?.hasOpened && !Object.hasOwn(inBooks, name)) {
        used += 1;
        tell();
      }
    }
  },
};

const answers = async (method, params) => {
  if (!methods[method]) return { error: { code: -32601, message: `There's no ${method}` } };
  try {
    return { result: await methods[method](params) };
  } catch ({ message }) {
    return { error: { code: -32002, message } };
  }
};

const end = () => {
  running?.kill("SIGKILL");
  tools?.its.kill();
  process.exit();
};
for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) process.once(signal, end);

createInterface({ input: screen }).on("line", (line) => {
  const { screen: _, ask: asked, ...what } = JSON.parse(line);
  lastUsed = Date.now();
  if (what.do === "watch" || what.do === "unwatch") isWatched = what.do === "watch";
  if (what.do === "fits") fits = what;
  blender?.send({ ...what, asked });
});

createInterface({ input: process.stdin })
  .on("line", async (told) => {
    const { id, method, params = {} } = JSON.parse(told);
    if (id === undefined) return;
    const answer = await answers(method, params);
    process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, ...answer })}\n`);
  })
  .on("close", end);

setInterval(() => {
  if (!isWatched && !calls && !blender?.about?.unsaved && Date.now() - lastUsed > IDLE_MS) end();
}, 30_000);
