import { spawn, execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { SCENARIOS } from './scenarios.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const codex = join(here, '../../../../../agents/node_modules/.bin/codex');
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const TIMES_OUT_AFTER_MS = 60_000;
const AT_ONCE = 4;
const HANDSHAKE = new Set(['initialize', 'account/login/start', 'config/read', 'skills/list', 'hooks/list']);

const events = ({ thinks, says, uses, code, usage }, asked) => {
  const items = [
    ...(thinks ? [{ type: 'reasoning', id: `rs_${asked.number}`, summary: thinks.map((text) => ({ type: 'summary_text', text })), encrypted_content: 'bWFkZSB1cA==' }] : []),
    ...(says ? [{ type: 'message', role: 'assistant', id: `msg_${asked.number}`, content: [{ type: 'output_text', text: [says].flat().join('') }] }] : []),
    ...(code ? [{ type: 'custom_tool_call', id: `ctc_${asked.number}`, call_id: `code_${asked.number}`, name: 'exec', namespace: 'functions', input: code }] : []),
    ...(uses ?? []).map(([name, input], at) => {
      const split = name.lastIndexOf('__');
      const its = split < 0 ? { name } : { namespace: name.slice(0, split), name: name.slice(split + 2) };
      return { type: 'function_call', id: `fc_${asked.number}_${at}`, call_id: `call_${asked.number}_${at}`, ...its, arguments: JSON.stringify(input) };
    }),
  ];
  const deltas = (item, output_index) => {
    if (item.type === 'reasoning') {
      return thinks.flatMap((text, summary_index) => [
        { type: 'response.reasoning_summary_part.added', item_id: item.id, output_index, summary_index, part: { type: 'summary_text', text: '' } },
        ...(text.match(/[^]{1,12}/g) ?? []).map((delta) => ({ type: 'response.reasoning_summary_text.delta', item_id: item.id, output_index, summary_index, delta })),
      ]);
    }
    if (item.type !== 'message') return [];
    return [says].flat().map((delta) => ({ type: 'response.output_text.delta', item_id: item.id, output_index, content_index: 0, delta }));
  };
  const empty = (item) => (item.type === 'reasoning' ? { ...item, summary: [] } : item.type === 'message' ? { ...item, content: [] } : item);
  const [input, cached, output] = usage ?? [100, 40, 7];
  const spent = { input_tokens: input, input_tokens_details: { cached_tokens: cached }, output_tokens: output, output_tokens_details: { reasoning_tokens: 0 }, total_tokens: input + output };
  return [
    { type: 'response.created', response: { id: `resp_${asked.number}` } },
    ...items.flatMap((item, output_index) => [
      { type: 'response.output_item.added', output_index, item: empty(item) },
      ...deltas(item, output_index),
      { type: 'response.output_item.done', output_index, item },
    ]),
    { type: 'response.completed', response: { id: `resp_${asked.number}`, usage: spent } },
  ];
};

async function pretendModel(mind) {
  const heard = [];
  let number = 0;
  const server = createServer(async (incoming, answer) => {
    let body = '';
    for await (const part of incoming) body += part;
    if (!incoming.url.startsWith('/v1/responses')) return answer.writeHead(404).end();
    const request = JSON.parse(body);
    const asked = { number: ++number, request, path: incoming.url, all: JSON.stringify(request.input) };
    heard.push(asked);
    if (process.env.SHOWS_TOOLS && number === 1) console.log(JSON.stringify(request, null, 1));
    const does = await mind(asked, heard);
    if (does.status) return answer.writeHead(does.status, { 'content-type': 'application/json', ...does.headers }).end(JSON.stringify({ error: does.error }));
    answer.writeHead(200, { 'content-type': 'text/event-stream', ...does.headers });
    const all = events(does, asked);
    if (does.fails) all.splice(-1, 1, { type: 'response.failed', response: { id: 'resp_x', error: does.fails } });
    if (does.breaks_off) all.splice(-1, 1);
    for (const event of all) {
      if (does.slowly && event.type.endsWith('.delta')) await pause(does.slowly);
      answer.write(`event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`);
    }
    answer.end();
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  return { url: `http://127.0.0.1:${server.address().port}/v1`, heard, close: () => (server.closeAllConnections(), server.close()) };
}

async function record(name, { mind, plays, folder: prepares, servers = [], settings = [], policy = 'never', model: named = 'fake-model' }) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'meh-records-')));
  const folder = join(home, 'work');
  mkdirSync(join(home, 'account'), { recursive: true });
  mkdirSync(folder);
  execFileSync('git', ['init', '-q'], { cwd: folder });
  prepares?.(folder);
  const model = await pretendModel(mind);
  writeFileSync(join(home, 'account/config.toml'), `model_provider = "fake"
[model_providers.fake]
name = "Fake"
base_url = "${model.url}"
wire_api = "responses"
requires_openai_auth = true
request_max_retries = 1
stream_max_retries = 1
`);
  const env = { TZ: 'UTC', LANG: 'en_US.UTF-8', SHELL: '/bin/zsh', PATH: process.env.PATH, HOME: home, TMPDIR: home, CODEX_HOME: join(home, 'account'), NO_PROXY: '127.0.0.1', HTTPS_PROXY: 'http://127.0.0.1:9', HTTP_PROXY: 'http://127.0.0.1:9' };
  const features = ['features.plugins=false', 'features.goals=false', 'features.omit_skill_descriptions=false', 'allow_login_shell=false', 'features.shell_snapshot=false', 'cli_auth_credentials_store="ephemeral"', ...settings];

  const lines = [];
  const began = Date.now();
  const watching = new Set();
  let waiting = new Map();
  let server;
  let id = 0;
  const keep = (what) => lines.push({ at_ms: Date.now() - began, ...what });
  const write = (message) => server.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  const ask = (method, params) => new Promise((resolve) => {
    id += 1;
    waiting.set(id, { method, resolve });
    if (!HANDSHAKE.has(method)) keep({ meh: { id, method, params } });
    write({ id, method, params });
  });
  const until = (is) => new Promise((resolve) => {
    const watch = (message) => is(message) && (watching.delete(watch), resolve(message));
    watching.add(watch);
  });
  const starts = () => {
    waiting = new Map();
    const its = spawn(codex, ['app-server', ...features.flatMap((feature) => ['-c', feature])], { env, cwd: folder, stdio: ['pipe', 'pipe', 'pipe'], detached: true });
    server = its;
    its.stderr.on('data', (text) => process.env.SHOWS_ERRORS && process.stderr.write(text));
    its.on('exit', () => keep({ codex_ended: true }));
    createInterface({ input: its.stdout }).on('line', (line) => {
      const message = JSON.parse(line);
      if (!message.method) {
        const { method, resolve } = waiting.get(message.id);
        waiting.delete(message.id);
        if (!HANDSHAKE.has(method)) keep({ codex: message });
        return resolve(message);
      }
      if (!message.method.startsWith('remoteControl/')) keep({ codex: message });
      if (message.id !== undefined && message.method.endsWith('/requestApproval')) {
        const result = message.method.includes('permissions') ? { permissions: message.params.permissions, scope: 'session' } : { decision: 'accept' };
        write({ id: message.id, result });
      }
      for (const watch of [...watching]) watch(message);
    });
  };
  const meh = {
    folder, model, pause, until, home,
    async opens(resume) {
      starts();
      await ask('initialize', { clientInfo: { name: 'meh', title: 'meh', version: '0.0.0' }, capabilities: { experimentalApi: true } });
      write({ method: 'initialized', params: {} });
      await ask('account/login/start', { type: 'apiKey', apiKey: 'made-up' });
      const mcp = { command: process.execPath, args: [join(here, 'mcp-server.mjs')], tool_timeout_sec: 60, startup_timeout_sec: 60 };
      const config = { mcp_servers: Object.fromEntries(servers.map((its) => [its, mcp])) };
      const params = { cwd: folder, model: named, approvalPolicy: policy, sandbox: 'danger-full-access', config };
      const reply = await ask(resume ? 'thread/resume' : 'thread/start', resume ? { threadId: resume, ...params } : params);
      if (reply.error) throw new Error(reply.error.message);
      meh.thread = reply.result.thread.id;
      return meh.thread;
    },
    async send(handover, text, more = {}) {
      const input = [{ type: 'text', text, text_elements: [] }];
      const reply = await ask('turn/start', { threadId: meh.thread, input, model: named, effort: null, clientUserMessageId: handover, ...more });
      meh.turn = reply.result?.turn.id;
      return reply;
    },
    steer: (handover, text) => ask('turn/steer', { threadId: meh.thread, expectedTurnId: meh.turn, input: [{ type: 'text', text, text_elements: [] }], clientUserMessageId: handover }),
    interrupt: () => ask('turn/interrupt', { threadId: meh.thread, turnId: meh.turn }),
    terminate: (task, processId) => (keep({ stops: task }), ask('thread/backgroundTerminals/terminate', { threadId: meh.thread, processId })),
    interrupt_helper: (threadId, turnId) => (keep({ stops: threadId }), ask('turn/interrupt', { threadId, turnId })),
    answers(answer, request, result) {
      keep({ answers: answer });
      if (request) write({ id: request.id, result });
    },
    dismisses(request, result) {
      keep({ dismisses: true });
      write({ id: request.id, result });
    },
    replies: (request, result) => write({ id: request.id, result }),
    interrupts_a_form: (request) => write({ id: request.id, result: { action: 'cancel', content: null, _meta: null } }),
    says: (method, is = () => true) => until((message) => message.method === method && is(message.params)),
    ends: () => until(({ method, params }) => method === 'turn/completed' && params.threadId === meh.thread),
    crashes: async () => { process.kill(-server.pid, 'SIGKILL'); await pause(300); },
    closes: async () => { process.kill(-server.pid, 'SIGTERM'); await pause(500); },
    asked: async (count) => { while (model.heard.length < count) await pause(20); },
  };
  const late = new Promise((_, reject) => setTimeout(reject, TIMES_OUT_AFTER_MS, new Error('took too long')).unref());
  late.catch(() => {});
  try {
    await meh.opens();
    await Promise.race([plays(meh), late]);
    await pause(500);
  } catch (error) {
    console.error(`${name}: ${error.message}; the last it said: ${JSON.stringify(lines.slice(-3)).slice(0, 1200)}`);
    process.exitCode = 1;
  }
  const kept = lines.length;
  try { process.kill(-server.pid, 'SIGKILL'); } catch {}
  model.close();
  await pause(300);
  const small = (line) => {
    if (line.codex?.result?.thread) return { ...line, codex: { id: line.codex.id, result: { thread: { id: line.codex.result.thread.id } } } };
    if (line.codex?.method === 'thread/started') return { ...line, codex: { method: 'thread/started', params: { threadId: line.codex.params.thread.id } } };
    return line;
  };
  const clean = (line) => JSON.stringify(small(line)).replaceAll(folder, '/work').replaceAll(home, '/home').replaceAll(model.url, 'http://model/v1').replaceAll(process.execPath, 'node').replaceAll(here, '/tests');
  writeFileSync(join(process.env.RECORDS_TO ?? join(here, 'recordings'), `${name}.jsonl`), lines.slice(0, kept).map((line) => `${clean(line)}\n`).join(''));
  rmSync(home, { recursive: true, force: true, maxRetries: 5 });
  const kinds = lines.filter((line) => line.codex?.method).map(({ codex: { method, params } }) => (params.item ? `${method}:${params.item.type}` : method));
  console.log(name, kept, [...new Set(kinds)].join(' '));
}

const picked = process.argv.slice(2);
const left = Object.entries(SCENARIOS).filter(([name]) => !picked.length || picked.includes(name));
const records = async () => { for (let next = left.shift(); next; next = left.shift()) await record(...next); };
await Promise.all(Array.from({ length: AT_ONCE }, records));
