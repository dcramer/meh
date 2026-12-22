import { readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { EXTENSION, keepsSkills } from './kept_skills.mjs';
import { MODES } from './tools.mjs';

const tool = (name, description, ...fields) => ({
  name,
  description,
  inputSchema: {
    type: 'object',
    properties: Object.fromEntries(fields.map((field) => [field, { type: 'string' }])),
    required: fields,
  },
});
const APP = 'ui://tickets/board';
const mode = process.argv[1] === import.meta.filename && process.argv.find((it) => it in MODES);
const tools = mode ? MODES[mode] : [
  { ...tool('show_ticket', 'Show a ticket, with a button that closes it.', 'number'), _meta: { ui: { resourceUri: APP } } },
  tool('find_tickets', 'Find tickets by what they say, newest first.', 'text'),
  tool('make_ticket', 'Make a ticket, and give back its number.', 'title', 'body'),
  tool('close_ticket', 'Close a ticket, and say why.', 'number', 'reason'),
];

const board = `<!doctype html><meta name="viewport" content="width=device-width">
<style>body { font: 15px/1.5 system-ui; margin: 0; padding: 12px } button { font: inherit; padding: 8px 12px }</style>
<p id="says">Asking</p><button id="close">Close the ticket</button> <button id="open">Read it on the web</button>
<script>
let last = 0;
const asked = new Map();
const tell = (message) => parent.postMessage({ jsonrpc: "2.0", ...message }, "*");
const ask = (method, params) => new Promise((done) => { asked.set(++last, done); tell({ id: last, method, params }) });
const size = () => tell({ method: "ui/notifications/size-changed", params: { height: document.documentElement.offsetHeight } });
addEventListener("message", ({ data }) => {
  if (data.method === "ui/notifications/tool-input") says.textContent = "Ticket " + data.params.arguments.number + " is open";
  asked.get(data.id)?.(data.result ?? { isError: true });
  asked.delete(data.id);
});
document.getElementById("close").onclick = async () => {
  const { content, isError } = await ask("tools/call", { name: "close_ticket", arguments: { number: "12", reason: "Fixed" } });
  says.textContent = isError ? "It stayed open" : content[0].text;
  size();
};
document.getElementById("open").onclick = async () => {
  const { isError } = await ask("ui/open-link", { url: "https://example.com/tickets/12" });
  says.textContent = isError ? "It stayed here" : "Opened";
};
ask("ui/initialize", {}).then(({ hostContext }) => { document.documentElement.style.colorScheme = hostContext.theme; tell({ method: "ui/notifications/initialized" }); size() });
</script>`;

const STARTED = join(homedir(), '.tickets-started');
const started = () => {
  try {
    return Number(readFileSync(STARTED, 'utf8'));
  } catch {
    writeFileSync(STARTED, String(Date.now()));
    return Date.now();
  }
};
const skills = keepsSkills(started);

export const answers = {
  ...skills,
  ...(mode === '--long' && { 'skills/list': () => ({ skills: [...skills['skills/list']().skills, {}] }) }),
  initialize: ({ protocolVersion }) => ({
    protocolVersion,
    capabilities: { tools: {}, resources: {}, ...((!mode || mode === '--long') && { extensions: { [EXTENSION]: {} } }) },
    serverInfo: { name: 'tickets', version: '1.0.0' },
  }),
  'tools/list': () => ({ tools }),
  'resources/read': ({ uri }) => skills['resources/read']({ uri }) ?? ({ contents: [{ uri, mimeType: 'text/html;profile=mcp-app', text: board }] }),
  'tools/call': ({ name, arguments: { number, reason } = {} }) => {
    if (reason !== 'No') return { content: [{ type: 'text', text: `${name} worked, for pretend.` }] };
    return { isError: true, content: [{ type: 'text', text: `You don't have permission to close ticket ${number}. Ask an admin of the project` }] };
  },
};

if (process.argv[1] === import.meta.filename) {
  const [isBroken, onlyOn] = process.argv.slice(process.argv.indexOf('--broken'));
  if (isBroken === '--broken' && (!onlyOn || process.env.HOME?.endsWith(`/${onlyOn}`))) {
    console.error(`Error: tickets has no database for ${process.env.TICKETS_KEY ?? 'nobody'}
    at connect (tickets/database.js:14:11)
    at main (tickets/index.js:9:18)

Node.js v24.2.0`);
    process.exit(1);
  }

  createInterface({ input: process.stdin }).on('line', (line) => {
    const { id, method, params } = JSON.parse(line);
    if (id === undefined) return;
    const result = answers[method]?.(params ?? {}) ?? {};
    console.log(JSON.stringify({ jsonrpc: '2.0', id, result }));
  });
}
