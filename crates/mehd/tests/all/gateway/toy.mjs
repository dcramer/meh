import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";
import { createInterface } from "node:readline";

const { MEH_CACHE, MEH_CLEAN_UP, MEH_FOR, PLUGIN_DATA } = process.env;
if (MEH_CLEAN_UP) {
  appendFileSync(join(MEH_CACHE, "../../cleaned"), `${PLUGIN_DATA}\n`);
  process.exit();
}

if (MEH_FOR === "check") {
  const answer = join(MEH_CACHE, "../../answer");
  const words = existsSync(answer) ? readFileSync(answer, "utf8") : '{"ready":true}';
  console.log(`Looking\n${words}`);
  process.exit(words === "broken" ? 1 : 0);
}

appendFileSync(join(process.env.PLUGIN_DATA, "started"), `${process.pid}\n`);

const screen = process.env.MEH_SCREEN ? connect(process.env.MEH_SCREEN) : null;
const send = (message) => screen?.write(`${JSON.stringify(message)}\n`);
const heard = [];
const open = new Map();
let waiting = () => {};
let draws;
let wantsWhole = true;
let fits = Infinity;
let filming;
const drawsNext = () => {
  const [began, { bytes, takes }] = [Date.now(), draws];
  setTimeout(() => {
    const picture = Buffer.concat([PNG, Buffer.from(`${began}\n`), Buffer.alloc(bytes)]).toString("base64");
    send({ screen: "a", picture, width: 1280, height: 800 });
  }, takes);
};
if (screen) createInterface({ input: screen }).on("line", (line) => {
  const said = JSON.parse(line);
  heard.push(said);
  if (said.do === "copy") send({ screen: said.screen, copied: said.cut ? "" : "words" });
  if (said.do === "point" && said.over) send({ screen: said.screen, ask: said.ask, pointed: "Nose", box: { x: 1, y: 2, width: 30, height: 40 } });
  else if (said.do === "point") send({ screen: said.screen, pointed: said.x ? "Nose\nA cone" : "" });
  if (said.do === "whole") wantsWhole = true;
  if (said.do === "fits" && said.video) fits = said.bits ?? Infinity;
  if (draws && (said.do === "next" || said.do === "watch")) drawsNext();
  waiting();
});

const has = async (what) => {
  while (!heard.some((it) => it.do === what)) await new Promise((done) => (waiting = done));
  return heard.splice(0);
};

const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47]);
const TAKES = { "tools.meh/takes": { files: ["app"], addresses: ["url"] } };
const tools = {
  show: ({ picture, title, id = "a", ...more }) => {
    open.set(id, { id, title, ...more });
    send({ open: [...open.values()] });
    send({ screen: id, picture: Buffer.concat([PNG, Buffer.from(picture)]).toString("base64"), width: 1280, height: 800 });
    return process.env.PLUGIN_DATA;
  },
  heard: async ({ what }) => JSON.stringify(await has(what)),
  film: ({ frames }) => {
    for (const [video, whole] of frames)
      send({ screen: "a", video: Buffer.from(video).toString("base64"), whole, width: 1280, height: 800 });
    return "";
  },
  draws: (how) => {
    draws = how;
    return "";
  },
  records: ({ bytes, whole, each }) => {
    clearInterval(filming);
    filming = setInterval(() => {
      const video = Buffer.concat([PNG, Buffer.from(`${Date.now()}\n`), Buffer.alloc(wantsWhole ? whole : Math.min(bytes, (fits / 8 / 1000) * each))]).toString("base64");
      send({ screen: "a", video, whole: wantsWhole, width: 1280, height: 800 });
      wantsWhole = false;
    }, each);
    return "";
  },
  works: (answer) => {
    send(answer);
    return "";
  },
  who: () => String(process.pid),
  given: (about) => JSON.stringify({ about, in: process.cwd(), worktree: process.env.MEH_WORKTREE_NAME }),
  hide: ({ id = "a" }) => {
    open.delete(id);
    send({ open: [...open.values()] });
    return "";
  },
  leave: () => {
    screen.end();
    return "";
  },
};

const methods = {
  initialize: () => ({ protocolVersion: "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "toy", version: "1" } }),
  "tools/list": () => ({ tools: Object.keys(tools).map((name) => ({ name, inputSchema: { type: "object" }, ...(name === "given" && { _meta: TAKES }) })) }),
  "tools/call": async ({ name, arguments: about }) => ({ content: [{ type: "text", text: await tools[name](about ?? {}) }] }),
};

createInterface({ input: process.stdin }).on("line", async (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  const answer = methods[method]
    ? { result: await methods[method](params) }
    : { error: { code: -32601, message: `no ${method}` } };
  process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, ...answer })}\n`);
});
