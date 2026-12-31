import { spawn, execFileSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { SCENARIOS } from './scenarios.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const agents = join(here, '../../../../../agents');
const claudeCode = join(agents, `node_modules/@anthropic-ai/claude-agent-sdk-${process.platform}-${process.arch}/claude`);
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const TIMES_OUT_AFTER_MS = 45_000;
const AT_ONCE = 5;

const events = ({ thinks, says, uses, model, stop, usage, category }, asked) => {
  const blocks = [
    ...(thinks ? [[{ type: 'thinking', thinking: '', signature: '' }, ...thinks.map((thinking) => ({ type: 'thinking_delta', thinking })), { type: 'signature_delta', signature: 'c2ln' }]] : []),
    ...(says ? [[{ type: 'text', text: '' }, ...[says].flat().map((text) => ({ type: 'text_delta', text }))]] : []),
    ...(uses ?? []).map(([name, input], at) => [
      { type: 'tool_use', id: `toolu_${asked.number}_${at}`, name, input: {} },
      { type: 'input_json_delta', partial_json: JSON.stringify(input) },
    ]),
  ];
  const took = { input_tokens: 10, cache_read_input_tokens: 200, cache_creation_input_tokens: 30, output_tokens: 1 };
  return [
    { type: 'message_start', message: { id: `msg_${asked.number}`, type: 'message', role: 'assistant', model: model ?? asked.request.model, content: [], stop_reason: null, usage: took } },
    ...blocks.flatMap(([content_block, ...deltas], index) => [
      { type: 'content_block_start', index, content_block },
      ...deltas.map((delta) => ({ type: 'content_block_delta', index, delta })),
      { type: 'content_block_stop', index },
    ]),
    { type: 'message_delta', delta: { stop_reason: stop ?? (uses ? 'tool_use' : 'end_turn'), ...(category && { stop_details: { type: 'refusal', category } }) }, usage: usage ?? { output_tokens: 20 + asked.number } },
    { type: 'message_stop' },
  ];
};

async function pretendModel(mind) {
  let number = 0;
  const heard = [];
  const server = createServer(async (incoming, answer) => {
    let body = '';
    for await (const chunk of incoming) body += chunk;
    if (!incoming.url.startsWith('/v1/messages') || incoming.url.includes('count_tokens')) return answer.writeHead(404).end();
    const request = JSON.parse(body);
    if (request.output_config?.format) {
      const asked = { number: 0, request };
      return stream(answer, events({ says: '{"title":"Recorded"}' }, asked));
    }
    const last = request.messages.at(-1);
    const asked = { number: ++number, request, last: JSON.stringify(last.content), all: JSON.stringify(request.messages) };
    heard.push(asked);
    const does = await mind(asked, heard);
    if (does.status) return answer.writeHead(does.status, { 'content-type': 'application/json', ...does.headers }).end(JSON.stringify({ type: 'error', error: { type: does.kind, message: does.message } }));
    await stream(answer, events(does, asked), does.slowly, does.headers);
  });
  const stream = async (answer, all, slowly, headers) => {
    answer.writeHead(200, { 'content-type': 'text/event-stream', ...headers });
    for (const event of all) {
      if (slowly && event.type === 'content_block_delta') await pause(slowly);
      answer.write(`event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`);
    }
    answer.end();
  };
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  return { url: `http://127.0.0.1:${server.address().port}`, heard, close: () => (server.closeAllConnections(), server.close()) };
}

async function record(name, { mind, plays, folder: prepares, tools, servers, skills, env: also, signs_in_with = 'ANTHROPIC_AUTH_TOKEN' }) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'meh-records-')));
  const folder = join(home, 'work');
  mkdirSync(join(home, 'account'), { recursive: true });
  mkdirSync(folder);
  execFileSync('git', ['init', '-q'], { cwd: folder });
  prepares?.(folder);
  const program = join(home, 'program.mjs');
  writeFileSync(program, `#!/usr/bin/env node\n${readFileSync(join(here, 'mcp-server.mjs'), 'utf8')}`);
  chmodSync(program, 0o755);
  const model = await pretendModel(mind);
  const env = { TZ: 'UTC', PATH: process.env.PATH, HOME: home, TMPDIR: home, NO_PROXY: '127.0.0.1', HTTPS_PROXY: 'http://127.0.0.1:9', HTTP_PROXY: 'http://127.0.0.1:9' };
  const sidecar = spawn(process.execPath, [join(agents, 'claude.mjs')], { env, stdio: ['pipe', 'pipe', 'pipe'] });
  sidecar.stderr.on('data', (text) => process.env.SHOWS_ERRORS && process.stderr.write(text));

  const lines = [];
  const began = Date.now();
  const keep = (what) => lines.push({ at_ms: Date.now() - began, ...what });
  const waiting = new Map();
  const watching = new Set();
  let id = 0;
  createInterface({ input: sidecar.stdout }).on('line', (line) => {
    const message = JSON.parse(line);
    if (!message.method) {
      const { call, resolve } = waiting.get(message.id);
      waiting.delete(message.id);
      keep({ answers: call, ...('error' in message ? { error: message.error } : { result: message.result }) });
      return resolve(message);
    }
    keep({ says: message.method, params: message.params });
    if (message.id !== undefined) {
      const result = message.method === 'tool' ? { content: [{ type: 'text', text: 'noted' }] } : null;
      sidecar.stdin.write(`${JSON.stringify({ id: message.id, result })}\n`);
    }
    for (const watch of [...watching]) watch(message);
  });
  const ask = (method, params, call = method) => new Promise((resolve) => {
    id += 1;
    waiting.set(id, { call, resolve });
    keep({ calls: method, ...(method === 'start' || method === 'what_it_heard' ? {} : { params }) });
    sidecar.stdin.write(`${JSON.stringify({ id, method, params })}\n`);
  });
  const until = (is) => new Promise((resolve) => {
    const watch = (message) => is(message) && (watching.delete(watch), resolve(message));
    watching.add(watch);
  });
  const text = (words) => [{ type: 'text', text: words }];
  let run = 0;
  const meh = {
    folder, model, pause, until, home, sidecar,
    start: (more = {}) => ask('start', {
      claude_code: claudeCode, run: ++run, thread: 't', title: 'Recorded', folder, session: more.resume ? undefined : '11111111-2222-4333-8444-555555555555',
      model: 'sonnet', config_dir: join(home, 'account'), settings_from: join(home, 'account'), provider: { ANTHROPIC_BASE_URL: model.url, [signs_in_with]: 'made-up' },
      env: { TMPDIR: home, ...also }, instructions: 'Hi', tools: tools ?? [], program, servers, skills, ...more,
    }),
    send: (handover, words) => ask('send', { run, handover, content: text(words), model: 'sonnet', effort: null }),
    steer: (handover, words) => ask('steer', { run, handover, content: text(words) }),
    ask: (method, params = {}) => ask(method, { run, ...params }),
    ends: () => until(({ params }) => params.message?.type === 'result'),
    says: (type, subtype) => until(({ params }) => params.message?.type === type && (!subtype || params.message.subtype === subtype)),
    uses: (tool) => until(({ params }) => params.message?.message?.content?.some?.((block) => block.name === tool)),
    asked: async (count) => { while (model.heard.length < count) await pause(20); },
  };
  const late = new Promise((_, reject) => setTimeout(reject, TIMES_OUT_AFTER_MS, new Error('took too long')).unref());
  late.catch(() => {});
  try {
    await meh.start();
    await Promise.race([plays(meh), late]);
    await pause(300);
  } catch (error) {
    console.error(`${name}: ${error.message}; the last it said: ${JSON.stringify(lines.slice(-3)).slice(0, 900)}`);
    process.exitCode = 1;
  }
  sidecar.kill('SIGKILL');
  model.close();
  const clean = (line) => JSON.stringify(line).replaceAll(folder, '/work').replaceAll(home, '/home').replaceAll(encodeURIComponent(home), 'home').replaceAll(folder.replace(/[^a-zA-Z0-9]/g, '-'), '-work');
  writeFileSync(join(process.env.RECORDS_TO ?? join(here, 'recordings'), `${name}.jsonl`), lines.map((line) => `${clean(line)}\n`).join(''));
  await pause(200);
  rmSync(home, { recursive: true, force: true, maxRetries: 5 });
  const kinds = lines.filter((line) => line.says === 'message').map(({ params: { message: its } }) => its.subtype ?? its.type);
  console.log(name, lines.length, [...new Set(kinds)].join(' '));
}

const picked = process.argv.slice(2);
const left = Object.entries(SCENARIOS).filter(([name]) => !picked.length || picked.includes(name));
const records = async () => { for (let next = left.shift(); next; next = left.shift()) await record(...next); };
await Promise.all(Array.from({ length: AT_ONCE }, records));
