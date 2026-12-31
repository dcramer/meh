import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { SCENARIOS } from './scenarios.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const agy = process.env.AGY;
if (process.platform !== 'darwin' || !agy || !existsSync(agy)) {
  console.error('Set AGY to the path of an installed agy. It runs in a macOS sandbox, so that it reaches neither the internet nor your sign-in.');
  process.exit(1);
}
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const TIMES_OUT_AFTER_MS = 90_000;
const AT_ONCE = 3;
const HANDSHAKE = new Set(['initialize', 'authenticate']);

const fence = (home) => `(version 1)
(allow default)
(deny network*)
(allow network* (local ip "localhost:*"))
(allow network* (remote ip "localhost:*"))
(allow network* (remote unix-socket))
(deny mach-lookup (global-name "com.apple.SecurityServer") (global-name "com.apple.securityd.xpc") (global-name "com.apple.secd"))
(deny file-read* (subpath "${homedir()}/.gemini") (subpath "${homedir()}/.meh/accounts") (subpath "${homedir()}/Library/Keychains"))
(deny file-write* (subpath "${homedir()}"))
(allow file-write* (subpath "${home}"))
`;

const chunks = ({ thinks, says, uses, usage, finish }) => {
  const [input, cached, output, thought] = usage ?? [100, 40, 7, 3];
  const spent = { promptTokenCount: input, cachedContentTokenCount: cached, candidatesTokenCount: output, thoughtsTokenCount: thought, totalTokenCount: input + output + thought };
  const part = (its) => ({ candidates: [{ content: { role: 'model', parts: [its] } }] });
  return [
    ...[thinks ?? []].flat().map((text) => part({ text, thought: true })),
    ...[says ?? []].flat().map((text) => part({ text })),
    ...(uses ?? []).map(([name, args]) => part({ functionCall: { name, args }, thoughtSignature: 'bWFkZSB1cA==' })),
    { candidates: [{ content: { role: 'model', parts: [] }, finishReason: finish ?? 'STOP' }], usageMetadata: spent },
  ];
};

async function pretendModel(mind, has_reached) {
  const heard = [];
  const server = createServer(async (incoming, answer) => {
    let body = '';
    for await (const part of incoming) body += part;
    if (!incoming.url.includes(':streamGenerateContent')) return answer.writeHead(404).end('{}');
    const request = JSON.parse(body);
    const write = (all) => all.map((chunk) => `data: ${JSON.stringify(chunk)}\n\n`).join('');
    if (!request.tools) {
      answer.writeHead(200, { 'content-type': 'text/event-stream' });
      return answer.end(write(chunks({ says: 'Fix the login' })));
    }
    const asked = { number: heard.length + 1, request, all: JSON.stringify(request.contents) };
    heard.push(asked);
    has_reached(asked.all);
    if (process.env.SHOWS_ASKED) console.log(asked.number, JSON.stringify(request.contents.at(-1)).slice(0, 1500));
    const does = await mind(asked, heard);
    if (does.status) return answer.writeHead(does.status, { 'content-type': 'application/json' }).end(JSON.stringify({ error: does.error }));
    answer.writeHead(200, { 'content-type': 'text/event-stream' });
    for (const chunk of chunks(does)) {
      answer.write(write([chunk]));
      if (does.slowly) await pause(does.slowly);
      if (does.waits_for) await does.waits_for;
    }
    answer.end();
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  return { url: `http://127.0.0.1:${server.address().port}`, heard, close: () => (server.closeAllConnections(), server.close()) };
}

async function record(name, { mind, plays, folder: prepares, servers = [], key = 'made-up', opens = true }) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'meh-records-')));
  const folder = join(home, 'work');
  mkdirSync(folder);
  execFileSync('git', ['init', '-q'], { cwd: folder });
  prepares?.(folder);
  const rules = join(home, 'fence.sb');
  writeFileSync(rules, fence(home));
  const lines = [];
  const began = Date.now();
  const keep = (what) => lines.push({ at_ms: Date.now() - began, ...what });
  const unread = new Map();
  const model = await pretendModel((asked, heard) => mind(asked, heard, folder), (all) => {
    for (const [handover, text] of unread) if (all.includes(text)) (unread.delete(handover), keep({ model_has: handover }));
  });
  const env = { TZ: 'UTC', LANG: 'en_US.UTF-8', SHELL: '/bin/zsh', PATH: process.env.PATH, HOME: home, TMPDIR: home, AGY_CLI_DISABLE_AUTO_UPDATE: 'true', GOOGLE_GEMINI_BASE_URL: model.url, ...(key && { GEMINI_API_KEY: key }) };
  const watching = new Set();
  let waiting = new Map();
  let server;
  let id = 0;
  const write = (message) => server.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  const ask = (method, params, more = {}) => new Promise((resolve) => {
    id += 1;
    waiting.set(id, { method, resolve });
    if (!HANDSHAKE.has(method)) keep({ meh: { id, method, params }, ...more });
    write({ id, method, params });
  });
  const until = (is) => new Promise((resolve) => {
    const watch = (message) => is(message) && (watching.delete(watch), resolve(message));
    watching.add(watch);
  });
  const starts = () => {
    waiting = new Map();
    const its = spawn('sandbox-exec', ['-f', rules, agy, 'acp', '--dangerously-skip-permissions', '--gemini-dir', join(home, '.gemini'), '--cloud_code_endpoint', model.url, '--disable-telemetry'], { env, cwd: folder, stdio: ['pipe', 'pipe', 'pipe'], detached: true });
    server = its;
    its.stderr.on('data', (text) => process.env.SHOWS_ERRORS && process.stderr.write(text));
    its.on('exit', () => keep({ agy_ended: true }));
    createInterface({ input: its.stdout }).on('line', (line) => {
      const message = JSON.parse(line);
      delete message.jsonrpc;
      if (!message.method) {
        const { method, resolve } = waiting.get(message.id);
        waiting.delete(message.id);
        if (!HANDSHAKE.has(method)) keep({ agy: message });
        return resolve(message);
      }
      if (message.params?.update?.sessionUpdate !== 'available_commands_update') keep({ agy: message });
      for (const watch of [...watching]) watch(message);
    });
  };
  const session_params = () => ({ cwd: folder, mcpServers: servers.map((its) => ({ name: its, command: process.execPath, args: [join(here, 'mcp-server.mjs')], env: [] })) });
  const update = (kind, is = () => true) => ({ method, params }) => method === 'session/update' && params.update.sessionUpdate === kind && is(params.update);
  const meh = {
    folder, model, pause, until, home,
    async opens(resume) {
      starts();
      await ask('initialize', { protocolVersion: 1, clientInfo: { name: 'meh', title: 'meh', version: '0.0.0' }, clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false, elicitation: { form: {} } } });
      if (key) await ask('authenticate', { methodId: 'gemini-api-key' });
      const reply = await ask(resume ? 'session/resume' : 'session/new', resume ? { sessionId: resume, ...session_params() } : session_params());
      meh.session = resume ?? reply.result?.sessionId;
      return reply;
    },
    prompt: (handover, text, more) => unread.set(handover, text) && ask('session/prompt', { sessionId: meh.session, prompt: [{ type: 'text', text }] }, { handover, ...more }),
    send: (handover, text) => meh.prompt(handover, text),
    steer: (handover, text) => meh.prompt(handover, text, { steers: true }),
    interrupt() {
      keep({ meh: { method: 'session/cancel', params: { sessionId: meh.session } } });
      write({ method: 'session/cancel', params: { sessionId: meh.session } });
    },
    answers(text, request, result) {
      keep({ answers: text });
      if (request) write({ id: request.id, result });
    },
    dismisses(request, result) {
      keep({ dismisses: true });
      write({ id: request.id, result });
    },
    replies: (request, result) => write({ id: request.id, result }),
    says: (kind, is) => until(update(kind, is)),
    questions: () => until(({ method }) => method === 'elicitation/create'),
    crashes: async () => { process.kill(-server.pid, 'SIGKILL'); await pause(300); },
    closes: async () => { process.kill(-server.pid, 'SIGTERM'); await pause(800); },
    asked: async (count) => { while (model.heard.length < count) await pause(20); },
  };
  const late = new Promise((_, reject) => setTimeout(reject, TIMES_OUT_AFTER_MS, new Error('took too long')).unref());
  late.catch(() => {});
  try {
    if (opens) await meh.opens();
    await Promise.race([plays(meh), late]);
    await pause(500);
  } catch (error) {
    console.error(`${name}: ${error.message}; the last it said: ${JSON.stringify(lines.slice(-3)).slice(0, 1500)}`);
    process.exitCode = 1;
  }
  const kept = lines.length;
  try { process.kill(-server.pid, 'SIGKILL'); } catch {}
  model.close();
  await pause(300);
  const small = (line) => {
    const result = line.agy?.result;
    if (!result?.models && !result?.configOptions) return line;
    const { models, ...rest } = result;
    return { ...line, agy: { ...line.agy, result: { ...rest, configOptions: [] } } };
  };
  const clean = (line) => JSON.stringify(small(line)).replaceAll(folder, '/work').replaceAll(home, '/home').replaceAll(model.url, 'http://model').replaceAll(process.execPath, 'node').replaceAll(here, '/tests');
  writeFileSync(join(process.env.RECORDS_TO ?? join(here, 'recordings'), `${name}.jsonl`), lines.slice(0, kept).map((line) => `${clean(line)}\n`).join(''));
  if (process.env.SHOWS_LOG) console.log(readFileSync(join(home, '.gemini/antigravity-cli/log'), 'utf8').slice(-3000));
  rmSync(home, { recursive: true, force: true, maxRetries: 5 });
  const kinds = lines.filter((line) => line.agy?.method).map(({ agy: { method, params } }) => params.update?.sessionUpdate ?? method);
  console.log(name, kept, [...new Set(kinds)].join(' '));
}

const picked = process.argv.slice(2);
const left = Object.entries(SCENARIOS).filter(([name]) => !picked.length || picked.includes(name));
const records = async () => { for (let next = left.shift(); next; next = left.shift()) await record(...next); };
await Promise.all(Array.from({ length: AT_ONCE }, records));
process.exit();
