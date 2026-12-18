import { appendFileSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";
import { createInterface } from "node:readline";

appendFileSync(join(process.env.PLUGIN_DATA, "started"), `${process.pid}\n`);

const screen = connect(process.env.MEH_SCREEN);
const send = (message) => screen.write(`${JSON.stringify(message)}\n`);
const heard = [];
let waiting = () => {};
createInterface({ input: screen }).on("line", (line) => {
  const said = JSON.parse(line);
  heard.push(said);
  if (said.do === "copy") send({ copied: said.cut ? "" : "words" });
  waiting();
});

const has = async (what) => {
  while (!heard.some((it) => it.do === what)) await new Promise((done) => (waiting = done));
  return heard.splice(0);
};

const tools = {
  show: ({ jpeg, says }) => {
    send({ says });
    send({ picture: Buffer.from(jpeg).toString("base64"), width: 1280, height: 800 });
    return process.env.PLUGIN_DATA;
  },
  heard: async ({ what }) => JSON.stringify(await has(what)),
  who: () => String(process.pid),
  hide: () => {
    send({ says: null });
    return "";
  },
  leave: () => {
    screen.end();
    return "";
  },
};

const methods = {
  initialize: () => ({ protocolVersion: "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "toy", version: "1" } }),
  "tools/list": () => ({ tools: Object.keys(tools).map((name) => ({ name, inputSchema: { type: "object" } })) }),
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
