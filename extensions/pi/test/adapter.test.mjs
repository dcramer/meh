import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { IS_STUCK_MS, until } from '../../../scripts/until.mjs';
import { eachLine, writeLine } from '../ndjson.mjs';
import { normalizeUsage } from '../session.mjs';
import { withBuiltinCompat } from '../pi_plugin.mjs';

const program = [join(import.meta.dirname, '../../../agents/commands/pi')].find((path) => existsSync(path));
let folder;
let fakePi;
let service;
let address;
let asked = [];
let down = null;
let billed = null;
const open = new Set();

const wordsOf = ({ content }) => (typeof content === 'string' ? content : (content ?? []).map((part) => part.text ?? `[${part.type}]`).join(''));

const asPiSays = (response, text) => {
  const total = billed?.piTotal ?? 0;
  const usage = { input: 60, output: 10, cacheRead: 40, cacheWrite: 0, totalTokens: 110, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total } };
  const its = { contentIndex: 0 };
  const events = [{ type: 'start' }, { type: 'text_start', ...its }, { type: 'text_delta', ...its, delta: text }, { type: 'text_end', ...its, content: text }, { type: 'done', reason: 'stop', usage }];
  response.end(events.map((event) => `data: ${JSON.stringify(event)}\n\n`).join(''));
};

const asMessagesSays = (response, model, text) => {
  const send = (event, data) => response.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
  send('message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model, content: [], usage: { input_tokens: 60, output_tokens: 0, cache_read_input_tokens: 40, cache_creation_input_tokens: 5 } } });
  send('content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } });
  send('content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } });
  send('content_block_stop', { type: 'content_block_stop', index: 0 });
  send('message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { input_tokens: 60, output_tokens: 10, cache_read_input_tokens: 40, cache_creation_input_tokens: 5, ...billed?.openrouter } });
  send('message_stop', { type: 'message_stop' });
  response.end();
};

const mcpCall = ({ messages, tools = [] }, person) => {
  const wanted = /^use (.*)/.exec(wordsOf(person))?.[1];
  if (!wanted) return null;
  const called = messages.slice(messages.lastIndexOf(person)).flatMap(({ tool_calls = [] }) => tool_calls.map((call) => call.function.name));
  const name = tools.map((tool) => tool.function.name).find((name) => name.startsWith(wanted));
  if (name) return called.includes(name) ? null : { name, arguments: {} };
  return called.length ? null : { name: 'tool_search', arguments: { query: wanted, limit: 20 } };
};

const answers = async (request, response) => {
  let body = '';
  for await (const part of request) body += part;
  const said = JSON.parse(body);
  asked.push({ headers: request.headers, said, path: request.url });
  if (down) {
    response.statusCode = down.status;
    return response.end(JSON.stringify({ error: { message: down.message } }));
  }
  response.setHeader('content-type', 'text/event-stream');
  if (said.context) return asPiSays(response, `heard ${said.context.messages.filter(({ role }) => role === 'user').length}`);
  if (request.url.startsWith('/messages/')) return asMessagesSays(response, said.model, `heard ${said.messages.filter(({ role }) => role === 'user').length}`);
  const send = (delta, finish_reason = null, more = {}) =>
    response.write(`data: ${JSON.stringify({ id: 'c', object: 'chat.completion.chunk', model: said.model, choices: [{ index: 0, delta, finish_reason }], ...more })}\n\n`);
  const usage = { prompt_tokens: 100, completion_tokens: 10, total_tokens: 110, prompt_tokens_details: { cached_tokens: 40 }, ...billed?.openrouter };
  const people = said.messages.filter((message) => message.role === 'user');
  const command = /^run (.*)/.exec(wordsOf(people.at(-1)))?.[1];
  const call = command && said.messages.at(-1).role !== 'tool' ? { name: 'bash', arguments: { command } } : mcpCall(said, people.at(-1));
  if (call) {
    const its = { ...call, arguments: JSON.stringify(call.arguments) };
    send({ role: 'assistant', tool_calls: [{ index: 0, id: `call_${asked.length}`, type: 'function', function: its }] });
    send({}, 'tool_calls', { usage });
  } else {
    send({ role: 'assistant', content: `heard ${people.length}` });
    send({}, 'stop', { usage });
  }
  response.end('data: [DONE]\n\n');
};

class Adapter {
  #program;
  #asked = 0;
  #answers = new Map();
  #waiting = [];
  said = [];
  goesOn = (go) => go();

  constructor(what = 'session', env = {}) {
    this.#program = spawn(process.execPath, [join(import.meta.dirname, '../adapter.mjs')], { stdio: ['pipe', 'pipe', 'inherit'], env: { PATH: process.env.PATH, HOME: folder, MEH_FOR: what, ...env } });
    open.add(this);
    this.gone = new Promise((done) => this.#program.on('exit', done)).then(() => open.delete(this));
    eachLine(this.#program.stdout, (line) => this.#hears(JSON.parse(line)));
  }

  #hears(message) {
    if (message.id !== undefined && message.method) {
      return this.goesOn(() => writeLine(this.#program.stdin, { jsonrpc: '2.0', id: message.id, result: null }));
    }
    if (message.id !== undefined) return this.#answers.get(message.id)(message);
    this.said.push(message);
    this.#waiting = this.#waiting.filter(({ is, done }) => !is(message) || done(message));
  }

  async asks(method, params) {
    const id = ++this.#asked;
    const answer = new Promise((done) => this.#answers.set(id, done));
    writeLine(this.#program.stdin, { jsonrpc: '2.0', id, method, params });
    const { result, error } = await answer;
    if (error) throw Object.assign(new Error(error.message), { code: error.code });
    return result;
  }

  async says(method) {
    let found;
    this.#waiting.push({ is: (message) => message.method === method, done: (message) => void (found = message) });
    await until(() => found, { last: () => this.said.slice(-5) });
    return found.params;
  }

  kinds() {
    return this.said.map(({ method }) => method).filter((method) => !['writes', 'rests'].includes(method));
  }

  inTurn() {
    return this.said.findLast(({ method }) => ['turn_began', 'turn_ended'].includes(method))?.method === 'turn_began';
  }

  close() {
    this.#program.stdin.end();
    return this.gone;
  }

  kill() {
    this.#program.kill('SIGKILL');
    return this.gone;
  }
}

const MCP_SERVER = `import { createInterface } from 'node:readline';
const inputSchema = { type: 'object' };
const methods = {
  initialize: () => ({ protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'pretend', version: '1' } }),
  'tools/list': () => ({ tools: process.argv.slice(2).map((name) => ({ name, inputSchema })) }),
  'tools/call': ({ name }) => (name.startsWith('breaks') ? null : { content: [{ type: 'text', text: 'called ' + name }] }),
};
createInterface({ input: process.stdin }).on('line', (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  const result = methods[method]?.(params);
  console.log(JSON.stringify({ jsonrpc: '2.0', id, ...(result ? { result } : { error: { code: -32603, message: 'it broke' } }) }));
});
`;
const mcpServer = (name, tools) => ({ name, command: process.execPath, args: [join(folder, 'mcp-server.mjs'), ...tools], environment: {} });

const choice = { model: 'acme/one' };
const say = (message, text) => ({ message, content: [{ type: 'text', text }], choice });
const start = (more = {}) => ({
  protocol: 1,
  program,
  folder: join(folder, 'work/project'),
  keeps_in: join(folder, 'kept'),
  choice,
  provider: { id: 'acme', name: 'Acme', word: 'a-word', apis: { chat_completions: address }, models: [{ id: 'acme/one', name: 'One', apis: ['chat_completions'], efforts: [], context: 200_000, longest_answer: 64_000, sees_images: true }] },
  servers: [],
  skills: [],
  ...more,
});

const begins = async (more, env) => {
  const adapter = new Adapter('session', env);
  try {
    return { adapter, ...(await adapter.asks('start', start(more))) };
  } catch (error) {
    await adapter.close();
    throw error;
  }
};

const turn = async (adapter, message, text) => {
  const ended = adapter.says('turn_ended');
  await adapter.asks('say', say(message, text));
  return ended;
};

before(async () => {
  folder = mkdtempSync(join(tmpdir(), 'meh-pi-test-'));
  mkdirSync(join(folder, 'work/project'), { recursive: true });
  writeFileSync(join(folder, 'work/AGENTS.md'), 'ABOVE THE REPOSITORY');
  writeFileSync(join(folder, 'work/project/AGENTS.md'), 'IN THE REPOSITORY');
  const skill = (at, name) => {
    mkdirSync(join(folder, at, name), { recursive: true });
    writeFileSync(join(folder, at, name, 'SKILL.md'), `---\nname: ${name}\ndescription: Does it\n---\nIt.`);
  };
  skill('work/project/.agents/skills', 'of-the-repository');
  skill('.agents/skills', 'of-the-person');
  skill('.pi/agent/skills', 'of-the-person-in-pi');
  writeFileSync(join(folder, 'mcp-server.mjs'), MCP_SERVER);
  fakePi = join(folder, 'fake-pi.mjs');
  writeFileSync(
    fakePi,
    `#!/usr/bin/env node
import { createInterface } from 'node:readline';

const out = (it) => process.stdout.write(JSON.stringify(it) + '\\n');
const reply = (id, data = {}) => out({ type: 'response', id, success: true, data });
const tell = (what) => out({ type: 'extension_ui_request', message: 'meh:' + JSON.stringify(what) });
const assistant = (extra = {}) => ({
  type: 'message_end',
  message: Object.assign({
    role: 'assistant',
    content: [{ type: 'text', text: 'ok' }],
    model: 'acme/one',
    api: 'chat_completions',
    stopReason: 'stop',
    usage: {
      input: 10, output: 5, cacheRead: 2, cacheWrite: 1, totalTokens: 18,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0.000123, totalFromProvider: true },
    },
  }, extra),
});
const noUsage = (extra = {}) => assistant(Object.assign({ usage: undefined }, extra));
const resultUsage = (input, output, cacheRead, cacheWrite, totalTokens, total, extra = {}) => ({
  input, output, cacheRead, cacheWrite, totalTokens,
  cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total, totalFromProvider: true },
  ...extra,
});
const toolResult = (id, extra = {}) => ({
  type: 'message_end',
  message: Object.assign({
    role: 'toolResult', toolCallId: id, toolName: 'bash', content: [], isError: false,
  }, extra),
});
const events = (text) => {
  switch (text) {
    case 'compact-usage':
      return [
        { type: 'compaction_start' },
        { type: 'compaction_end', result: { summary: 's', usage: resultUsage(60, 10, 4, 0, 74, 0.02) } },
      ];
    case 'compact-split-aggregate':
      return [
        { type: 'compaction_start' },
        { type: 'compaction_end', result: { summary: 's', usage: resultUsage(70, 12, 4, 0, 86, 0.03) } },
      ];
    case 'compact-no-usage':
      return [
        { type: 'compaction_start' },
        { type: 'compaction_end', result: { summary: 's' } },
      ];
    case 'compact-failed':
      return [
        { type: 'compaction_start' },
        { type: 'compaction_end', aborted: false, errorMessage: 'Compaction failed' },
      ];
    case 'compact-reset':
      return [
        { type: 'compaction_start' },
        { type: 'compaction_end', aborted: false },
        { type: 'compaction_start' },
        { type: 'compaction_end', result: { summary: 's', usage: resultUsage(2, 1, 0, 0, 3, 0.000001) } },
      ];
    case 'tool-result-usage': {
      const now = Date.now();
      return [
        { type: 'tool_execution_start', toolCallId: 't1', toolName: 'bash', args: { command: 'x' } },
        assistant({ stopReason: 'error', usage: resultUsage(10, 2, 1, 0, 13, 0.001) }),
        toolResult('t1', { timestamp: now, durationMs: 50, usage: resultUsage(5, 3, 1, 1, 10, 0.002) }),
        { type: 'tool_execution_end', toolCallId: 't1', toolName: 'bash', result: { usage: resultUsage(999, 999, 0, 0, 1998, 9) }, isError: false },
      ];
    }
    case 'tool-result-plain': {
      const now = Date.now();
      return [
        { type: 'tool_execution_start', toolCallId: 't2', toolName: 'bash', args: { command: 'x' } },
        toolResult('t2', { timestamp: now, durationMs: 5 }),
        { type: 'tool_execution_end', toolCallId: 't2', toolName: 'bash', result: { usage: resultUsage(999, 1, 0, 0, 1000, 1) }, isError: false },
      ];
    }
    case 'malformed':
      return [
        noUsage(),
        assistant({ usage: null }),
        assistant({ usage: { input: 10, output: 5, totalTokens: 15 } }),
        assistant({ usage: { totalTokens: 42 } }),
        assistant({ usage: { input: -1, output: 5, cacheRead: 0, cacheWrite: 0, totalTokens: 5 } }),
        assistant({ usage: { input: '5', output: 5, cacheRead: 0, cacheWrite: 0, totalTokens: 5 } }),
        assistant({ usage: { input: 1.5, output: 5, cacheRead: 0, cacheWrite: 0, totalTokens: 5 } }),
        assistant({ usage: { input: 9007199254740992, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 1 } }),
        assistant({ usage: { input: null, output: 5, cacheRead: 0, cacheWrite: 0, totalTokens: 5 } }),
        assistant({ usage: resultUsage(1, 2, 3, 4, 10, 0.000003) }),
      ];
    case 'zero-token-cost':
      return [assistant({ usage: resultUsage(0, 0, 0, 0, 0, 0.005) })];
    case 'unmarked-pi':
      return [assistant({ api: 'pi-messages', usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0.01 } } })];
    case 'unmarked-other':
      return [assistant({ api: 'chat_completions', usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0.01 } } })];
    case 'unmarked-false':
      return [assistant({ api: 'pi-messages', usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0.01, totalFromProvider: false } } })];
    case 'unmarked-zero':
      return [assistant({ api: 'pi-messages', usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } })];
    case 'model-fallback':
      return [assistant({ model: undefined })];
    case 'learn':
      return [assistant({ usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2 } })];
    default:
      if (text.startsWith('stop:')) {
        const reason = text.slice(5);
        return [assistant({ model: 'acme/two', stopReason: reason, usage: resultUsage(10, 5, 2, 1, 30, 0.000123) })];
      }
      return [];
  }
};

const lines = createInterface({ input: process.stdin });
lines.on('line', (line) => {
  const it = JSON.parse(line);
  if (it.type === 'get_state') return reply(it.id, { isStreaming: false });
  if (it.type === 'prompt') {
    const text = String(it.message ?? '');
    if (!text.startsWith('/meh-say ')) return reply(it.id);
    const said = JSON.parse(text.slice('/meh-say '.length));
    reply(it.id);
    tell({ took: said.message });
    setTimeout(() => {
      for (const event of events(said.text)) out(event);
      tell({ saved: said.message });
      out({ type: 'agent_settled', aborted: false });
    }, 5);
    return;
  }
  if (it.id !== undefined) reply(it.id);
});
`
  );
  chmodSync(fakePi, 0o755);
  service = createServer(answers);
  await new Promise((done) => service.listen(0, '127.0.0.1', done));
  address = `http://127.0.0.1:${service.address().port}/v1`;
});
after(async () => {
  await Promise.all([...open].map((adapter) => adapter.kill()));
  service.close();
  rmSync(folder, { recursive: true, force: true });
});

test('a turn is said whole, and only what is in the repository is read', { skip: !program }, async () => {
  const { adapter, can } = await begins();
  assert.equal(can.steer, true);
  assert.deepEqual(await turn(adapter, 'm1', 'run echo hi'), { how: 'finished' });
  const responds = ['used', 'context_used'];
  assert.deepEqual(adapter.kinds(), ['turn_began', 'heard', ...responds, 'step', 'step', 'wrote', ...responds, 'turn_ended']);
  const steps = adapter.said.filter(({ method }) => method === 'step').map(({ params }) => params);
  assert.deepEqual(steps.map(({ kind, subject, status }) => [kind, subject, status]), [['run', 'echo hi', 'running'], ['run', 'echo hi', 'done']]);
  assert.match(steps[1].result[0].text, /hi/);
  assert.deepEqual(adapter.said.findLast(({ method }) => method === 'used').params.usage, { input: 60, output: 10, cache_read: 40, cache_write: 0 });
  assert.deepEqual(adapter.said.findLast(({ method }) => method === 'context_used').params, { tokens: 110, window: 200_000, model: 'acme/one' });
  const { headers, said } = asked.at(-1);
  assert.equal(headers.authorization, 'Bearer a-word');
  assert.equal(said.max_tokens, 64_000);
  assert.match(JSON.stringify(said), /IN THE REPOSITORY/);
  assert.doesNotMatch(JSON.stringify(said), /ABOVE THE REPOSITORY/);
  assert.match(JSON.stringify(said), /of-the-repository/);
  assert.doesNotMatch(JSON.stringify(said), /of-the-person/);
  await adapter.close();
});

const stepsOf = async (adapter, tool) => {
  const at = adapter.said.length;
  assert.deepEqual(await turn(adapter, `m${at}`, `use ${tool}`), { how: 'finished' });
  const steps = adapter.said.slice(at).filter(({ method, params }) => method === 'step' && params.kind !== 'search');
  for (const { params } of steps) assert.equal(params.subject, params.tool);
  return steps.map(({ params }) => [params.status, params.tool]);
};

test('a step names an MCP server and its tool as meh does, not as Pi spells them', { skip: !program }, async () => {
  const long = `finds-${'everything-'.repeat(6)}there-is`;
  const { adapter } = await begins({ servers: [mcpServer('ios-simulator', ['take-screenshot', 'files.list', 'a-b', 'a_b', 'breaks-down', long]), mcpServer('my--linear', ['list-issues'])] });
  const running = (tool) => ['running', tool];
  assert.deepEqual(await stepsOf(adapter, 'mcp__ios_simulator__take_screenshot'), [running('ios-simulator.take_screenshot'), ['done', 'ios-simulator.take-screenshot']]);
  assert.deepEqual(await stepsOf(adapter, 'mcp__ios_simulator__files_list'), [running('ios-simulator.files_list'), ['done', 'ios-simulator.files.list']]);
  assert.deepEqual(await stepsOf(adapter, 'mcp__my__linear__list_issues'), [running('my--linear.list_issues'), ['done', 'my--linear.list-issues']]);
  assert.deepEqual(await stepsOf(adapter, 'mcp__ios_simulator__breaks_down'), [running('ios-simulator.breaks_down'), ['failed', 'ios-simulator.breaks_down']]);
  for (const [spelled, tools] of [['a_b_', ['a-b', 'a_b']], ['finds_everything_', [long]]]) {
    const [[, began], [status, ended]] = await stepsOf(adapter, `mcp__ios_simulator__${spelled}`);
    assert.match(began, new RegExp(`^ios-simulator\\.${spelled}\\w*[0-9a-f]{8}$`));
    assert.equal(status, 'done');
    assert.ok(tools.some((tool) => ended === `ios-simulator.${tool}`), ended);
  }
  await adapter.close();
});

test('a running step claims no MCP server while two could be meant', { skip: !program }, async () => {
  const servers = [mcpServer('my', ['linear__find']), mcpServer('my--linear', ['list-issues']), mcpServer('team-docs', ['read-page']), mcpServer('team_docs', ['read-page'])];
  const { adapter } = await begins({ servers });
  for (const [spelled, tool] of [
    ['mcp__my__linear__find', 'my.linear__find'],
    ['mcp__my__linear__list_issues', 'my--linear.list-issues'],
    ['mcp__team_docs__read_page', 'team-docs.read-page'],
  ]) {
    assert.deepEqual(await stepsOf(adapter, spelled), [['running', spelled], ['done', tool]]);
  }
  await adapter.close();
});

test('a service that speaks as Pi does is asked that way', { skip: !program }, async () => {
  const model = { id: 'acme/one', name: 'One', apis: ['pi_messages'], efforts: ['low', 'high'], context: 200_000, longest_answer: 64_000, sees_images: true };
  const { adapter } = await begins({ choice: { ...choice, effort: 'high' }, provider: { id: 'acme', name: 'Acme', word: 'a-word', apis: { pi_messages: address }, models: [model] } });
  const ended = adapter.says('turn_ended');
  await adapter.asks('say', { ...say('m1', 'hello'), choice: { ...choice, effort: 'high' } });
  assert.deepEqual(await ended, { how: 'finished' });
  const { headers, said, path } = asked.at(-1);
  assert.equal(path, '/v1/messages');
  assert.equal(headers.authorization, 'Bearer a-word');
  assert.equal(said.model, 'acme/one');
  assert.equal(said.options.reasoning, 'high');
  assert.match(JSON.stringify(adapter.said), /heard 1/);
  assert.deepEqual(adapter.said.findLast(({ method }) => method === 'used').params.usage, { input: 60, output: 10, cache_read: 40, cache_write: 0 });
  await adapter.close();
});

test('a model that always thinks still does after one that never does', { skip: !program }, async () => {
  const its = { name: 'One', apis: ['pi_messages'], context: 200_000, sees_images: false };
  const models = [{ ...its, id: 'acme/plain', efforts: [] }, { ...its, id: 'acme/thinks', efforts: ['low', 'high'], always_thinks: true }];
  const first = { model: 'acme/plain' };
  const { adapter } = await begins({ choice: first, provider: { id: 'acme', name: 'Acme', word: 'a-word', apis: { pi_messages: address }, models } });
  for (const [message, choice] of [['m1', first], ['m2', { model: 'acme/thinks' }]]) {
    const ended = adapter.says('turn_ended');
    await adapter.asks('say', { ...say(message, 'hello'), choice });
    assert.deepEqual(await ended, { how: 'finished' });
  }
  assert.deepEqual(asked.slice(-2).map(({ said }) => [said.model, said.options.reasoning]), [['acme/plain', undefined], ['acme/thinks', 'high']]);
  await adapter.close();
});

test('without an effort Pi thinks as much as it does by itself, whatever was chosen before', { skip: !program }, async () => {
  const its = { name: 'One', apis: ['pi_messages'], efforts: ['low', 'medium', 'high'], context: 200_000, sees_images: false };
  const provider = { id: 'acme', name: 'Acme', word: 'a-word', apis: { pi_messages: address }, models: [{ ...its, id: 'acme/one' }, { ...its, id: 'acme/two' }] };
  const thinks = async (adapter, choice) => {
    const ended = adapter.says('turn_ended');
    await adapter.asks('say', { ...say(`m${asked.length}`, 'hello'), choice });
    assert.deepEqual(await ended, { how: 'finished' });
    return asked.at(-1).said.options.reasoning;
  };
  const [one, two] = [{ model: 'acme/one', effort: null }, { model: 'acme/two', effort: null }];
  const { adapter, session } = await begins({ choice: one, provider });
  const levels = [];
  for (const choice of [one, { ...one, effort: 'high' }, one, { ...one, effort: 'high' }, two, { ...two, effort: 'high' }]) levels.push(await thinks(adapter, choice));
  await adapter.close();
  const { adapter: again } = await begins({ choice: two, provider, session });
  levels.push(await thinks(again, two));
  await again.close();
  assert.deepEqual(levels, ['medium', 'high', 'medium', 'high', 'medium', 'high', 'medium']);
});

test('what is in the repository is read behind a link too', { skip: !program }, async () => {
  const link = join(folder, 'link');
  symlinkSync(join(folder, 'work'), link);
  const { adapter } = await begins({ folder: join(link, 'project') });
  await turn(adapter, 'm1', 'hello');
  const said = JSON.stringify(asked.at(-1).said);
  assert.match(said, /IN THE REPOSITORY/);
  assert.doesNotMatch(said, /ABOVE THE REPOSITORY/);
  await adapter.close();
});

const meddles = async (first) => {
  const { adapter, session } = await begins();
  const back = new Set();
  const all = [];
  const of = (method) => adapter.said.filter((it) => it.method === method).map(({ params }) => params.message);
  for (let at = 0; at < 6; at += 1) {
    const [one, two] = [`m${first}-${at}-one`, `m${first}-${at}-two`];
    const before = adapter.said.length;
    all.push(one, two);
    await adapter.asks('say', say(one, `run echo ${one}`));
    if ((first + at) % 3 === 1) await until(() => adapter.said.slice(before).some(({ method }) => method === 'turn_began'));
    else if ((first + at) % 3 === 2) await until(() => adapter.said.slice(before).some(({ method }) => method === 'step' || method === 'turn_ended'));
    const steered = await adapter.asks('steer', say(two, `also ${two}`)).then(() => true, () => false);
    if (!steered) back.add(two);
    if (at % 3 === 0) await adapter.asks('stop').catch(() => {});
    if (at % 3 === 1 && steered && (await adapter.asks('give_back', { message: two })).given_back) back.add(two);
    const is_settled = () => [...of('heard'), ...of('dropped'), ...back].includes(two);
    await until(() => !adapter.inTurn() && is_settled(), { last: () => [two, ...adapter.said.slice(-5)] });
  }
  await turn(adapter, `m${first}-last`, 'go on');
  const read = JSON.stringify(asked.findLast(({ said }) => JSON.stringify(said).includes(`echo m${first}-`)).said);
  const known = [...of('dropped'), ...back];
  for (const message of all) {
    const [is_read, is_heard, is_back] = [read.includes(` ${message}"`), of('heard').includes(message), known.includes(message)];
    assert.deepEqual([is_heard, is_back], [is_read, !is_read], `${message}: read ${is_read}, heard ${is_heard}, back ${is_back}`);
  }
  await adapter.close();
  const probe = new Adapter('probe');
  await probe.asks('open', { protocol: 1, program, keeps_in: start().keeps_in, provider: null });
  const { messages, knows_all } = await probe.asks('what_it_heard', { session, messages: all });
  assert.deepEqual([messages, knows_all], [all.filter((message) => of('heard').includes(message)), true]);
  await probe.close();
};

test('whenever a message is taken back or stopped, it is read once or not at all', { skip: !program }, async () => {
  await Promise.all([0, 1, 2, 3, 4, 5].map(meddles));
});

test('a wait that is over does not end the next one', { skip: !program }, async () => {
  const { adapter } = await begins();
  const held = [];
  adapter.goesOn = (go) => held.push(go);
  const stopped = adapter.says('turn_ended');
  await adapter.asks('say', say('m1', 'run echo one'));
  await until(() => held.length >= 1);
  await adapter.asks('stop');
  assert.deepEqual(await stopped, { how: 'stopped' });
  const ended = adapter.says('turn_ended');
  await adapter.asks('say', say('m2', 'run echo two'));
  await until(() => held.length >= 2);
  const before = asked.length;
  held[0]();
  await adapter.asks('steer', say('m2-probe', 'probe'));
  const { given_back } = await adapter.asks('give_back', { message: 'm2-probe' });
  assert.equal(given_back, true, 'the first wait is not the second');
  assert.equal(asked.length, before, 'the first wait is not the second');
  held[1]();
  assert.deepEqual(await ended, { how: 'finished' });
  await adapter.close();
});

test('a session goes on after its adapter was killed, and one that is gone says so', { skip: !program }, async () => {
  const { adapter, session } = await begins();
  await turn(adapter, 'm1', 'hello');
  await adapter.kill();
  const again = await begins({ session });
  await turn(again.adapter, 'm2', 'hello again');
  const people = asked.at(-1).said.messages.filter(({ role }) => role === 'user').map(wordsOf);
  assert.deepEqual(people, ['hello', 'hello again']);
  assert.deepEqual(readdirSync(join(folder, 'kept/running')), [session]);
  await again.adapter.close();
  assert.deepEqual(readdirSync(join(folder, 'kept/running')), []);
  const gone = begins({ session: '00000000-0000-4000-8000-000000000000' });
  await assert.rejects(gone, { code: 2 });
});

test('a refused key ends the turn with what the service said', { skip: !program }, async () => {
  const { adapter } = await begins();
  down = { status: 401, message: 'No such key' };
  const ended = await turn(adapter, 'm1', 'hello');
  down = null;
  assert.equal(ended.how, 'failed');
  assert.match(ended.error, /No such key/);
  assert.deepEqual(await turn(adapter, 'm2', 'and now'), { how: 'finished' });
  await adapter.close();
});

test('it answers without a session, and knows what one has heard', { skip: !program }, async () => {
  const { adapter, session } = await begins();
  await turn(adapter, 'm1', 'remember this');
  await adapter.close();
  const { program: its, keeps_in, provider } = start();
  const probe = new Adapter('probe');
  await probe.asks('open', { protocol: 1, program: its, keeps_in, provider: { ...provider, models: [{ ...provider.models[0], efforts: ['high', 'low', 'odd'] }] } });

  const { models } = await probe.asks('models', {});
  assert.deepEqual(models.map(({ id, efforts }) => [id, efforts]), [['acme/one', ['low', 'high']]]);

  asked = [];
  const { text } = await probe.asks('ask', { text: 'name this', choice });
  assert.equal(text, 'heard 1');
  assert.equal(asked.length, 1);
  assert.equal(asked[0].said.tools?.length ?? 0, 0);
  assert.ok(!JSON.stringify(asked[0].said).includes('REPOSITORY'));

  const heard = await probe.asks('what_it_heard', { session, messages: ['m1', 'm2'] });
  assert.deepEqual(heard, { messages: ['m1'], knows_all: true });
  const { records } = await probe.asks('files', { session });
  assert.equal(records.length, 1);
  appendFileSync(records[0], `${JSON.stringify({ type: 'custom', customType: 'meh-message', id: 'cut', parentId: 'x', data: { message: 'm2' } })}\n`);
  assert.deepEqual(await probe.asks('what_it_heard', { session, messages: ['m1', 'm2'] }), heard);
  appendFileSync(records[0], '{"type":"mess');
  assert.deepEqual(await probe.asks('what_it_heard', { session, messages: ['m1', 'm2'] }), { ...heard, knows_all: false });
  const none = '00000000-0000-4000-8000-000000000000';
  await assert.rejects(probe.asks('what_it_heard', { session: none, messages: [] }), { code: 2 });
  assert.deepEqual(await probe.asks('files', { session: none }), { records: [], leftovers: [] });
  const left = join(keeps_in, 'running', none);
  mkdirSync(left);
  assert.deepEqual(await probe.asks('files', { session: none }), { records: [], leftovers: [left] });
  rmSync(left, { recursive: true });

  down = { status: 401, message: 'that key is no good' };
  await assert.rejects(probe.asks('ask', { text: 'name this', choice }), /that key is no good/);
  down = null;
  await probe.close();
  assert.deepEqual(readdirSync(join(keeps_in, 'running')), []);
});

test('OpenRouter reports exact billed cost on messages and chat completions without using host keys', { skip: !program }, async () => {
  const messagesAddress = address.replace(/\/v1$/, '/messages');
  const openrouter = (apis, modelApi) => ({
    id: 'openrouter',
    name: 'OpenRouter',
    word: 'a-word',
    apis,
    models: [{ id: 'anthropic/claude-opus-4.6', name: 'Claude Opus 4.6', apis: [modelApi], efforts: [], context: 200_000, longest_answer: 64_000, sees_images: true }],
  });
  const modelChoice = { model: 'anthropic/claude-opus-4.6' };
  const askWith = async (adapter, message) => {
    const ended = adapter.says('turn_ended');
    await adapter.asks('say', { message, content: [{ type: 'text', text: 'hello' }], choice: modelChoice });
    assert.deepEqual(await ended, { how: 'finished' });
    return adapter.said.findLast(({ method }) => method === 'used').params.usage;
  };
  try {
    const { adapter: messages, session } = await begins(
      { choice: modelChoice, provider: openrouter({ messages: messagesAddress }, 'messages') },
      { OPENROUTER_API_KEY: 'sk-or-host-secret' },
    );
    billed = { openrouter: { cost: 0.0425, is_byok: false } };
    assert.deepEqual(await askWith(messages, 'm1'), { input: 60, output: 10, cache_read: 40, cache_write: 5, cost_micros: 42_500 });
    assert.equal(asked.at(-1).headers.authorization, 'Bearer a-word');

    billed = { openrouter: { cost: 0.001, is_byok: true, cost_details: { upstream_inference_cost: 0.0115 } } };
    assert.deepEqual(await askWith(messages, 'm2'), { input: 60, output: 10, cache_read: 40, cache_write: 5, cost_micros: 12_500 });

    billed = { openrouter: { cost: 0, is_byok: false } };
    assert.deepEqual(await askWith(messages, 'm3'), { input: 60, output: 10, cache_read: 40, cache_write: 5, cost_micros: 0 });
    await messages.close();

    const probe = new Adapter('probe');
    await probe.asks('open', { protocol: 1, program, keeps_in: start().keeps_in, provider: null });
    const { records } = await probe.asks('files', { session });
    await probe.close();
    writeFileSync(records[0], readFileSync(records[0], 'utf8').replaceAll('"provider":"openrouter"', '"provider":"meh"'));
    const { adapter: resumed } = await begins({ session, choice: modelChoice, provider: openrouter({ messages: messagesAddress }, 'messages') });
    billed = { openrouter: { cost: 0.02, is_byok: false } };
    assert.deepEqual(await askWith(resumed, 'm4'), { input: 60, output: 10, cache_read: 40, cache_write: 5, cost_micros: 20_000 });
    await resumed.close();

    const { adapter: chat } = await begins({ choice: modelChoice, provider: openrouter({ chat_completions: address }, 'chat_completions') });
    billed = { openrouter: { cost: 0.0125, is_byok: false } };
    assert.deepEqual(await askWith(chat, 'm5'), { input: 60, output: 10, cache_read: 40, cache_write: 0, cost_micros: 12_500 });
    await chat.close();
  } finally {
    billed = null;
  }
});

test('Pi messages forwards provider-reported cost', { skip: !program }, async () => {
  const model = { id: 'acme/one', name: 'One', apis: ['pi_messages'], efforts: [], context: 200_000, longest_answer: 64_000, sees_images: true };
  try {
    billed = { piTotal: 0.015 };
    const { adapter } = await begins({ provider: { id: 'pi', name: 'Radius', word: 'a-word', apis: { pi_messages: address }, models: [model] } });
    assert.deepEqual(await turn(adapter, 'm1', 'hello'), { how: 'finished' });
    assert.deepEqual(adapter.said.findLast(({ method }) => method === 'used').params.usage, { input: 60, output: 10, cache_read: 40, cache_write: 0, cost_micros: 15_000 });
    await adapter.close();
  } finally {
    billed = null;
  }
});

test('non-positive limits fall back to defaults and MEH_PROVIDER is hidden from tools', { skip: !program }, async () => {
  const model = { id: 'acme/one', name: 'One', apis: ['chat_completions'], efforts: [], context: 0, longest_answer: 0, sees_images: false };
  const { adapter } = await begins({ provider: { id: 'acme', name: 'Acme', word: 'a-word', apis: { chat_completions: address }, models: [model] } });
  assert.deepEqual(await turn(adapter, 'm1', 'run printf "%s" "${MEH_PROVIDER:-unset}"'), { how: 'finished' });
  const step = adapter.said.findLast(({ method, params }) => method === 'step' && params.status === 'done').params;
  assert.equal(step.result[0].text.trim(), 'unset');
  assert.equal(asked.at(-1).said.max_tokens, 16_384);
  await adapter.close();
});

const fakeStarts = (more = {}) => begins({ program: fakePi, ...more });

const since = (adapter, at) => adapter.said.slice(at);

const hasNull = (value) => {
  if (value === null) return true;
  if (typeof value !== 'object') return false;
  return Object.values(value).some(hasNull);
};

test('compaction reports summary usage once and never context', async () => {
  const { adapter } = await fakeStarts();
  try {
    for (const [scenario, expected] of [
      ['compact-usage', { input: 60, output: 10, cache_read: 4, cache_write: 0, cost_micros: 20_000 }],
      ['compact-split-aggregate', { input: 70, output: 12, cache_read: 4, cache_write: 0, cost_micros: 30_000 }],
    ]) {
      const at = adapter.said.length;
      assert.deepEqual(await turn(adapter, `m-${scenario}`, scenario), { how: 'finished' });
      const messages = since(adapter, at);
      const used = messages.filter(({ method }) => method === 'used');
      const compacted = messages.filter(({ method }) => method === 'compacted');
      assert.equal(used.length, 1, scenario);
      assert.equal(compacted.length, 1, scenario);
      assert.equal(messages.filter(({ method }) => method === 'context_used').length, 0, scenario);
      assert.ok(messages.indexOf(used[0]) < messages.indexOf(compacted[0]), scenario);
      assert.equal('model' in used[0].params, false, scenario);
      assert.equal('cut_off' in used[0].params, false, scenario);
      assert.deepEqual(used[0].params.usage, expected, scenario);
      assert.ok(used[0].params.began_ms <= used[0].params.ended_ms, scenario);
    }

    let at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-no-usage', 'compact-no-usage'), { how: 'finished' });
    let messages = since(adapter, at);
    assert.equal(messages.filter(({ method }) => method === 'used').length, 0);
    assert.equal(messages.filter(({ method }) => method === 'compacted').length, 1);

    at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-failed', 'compact-failed'), { how: 'finished' });
    messages = since(adapter, at);
    assert.equal(messages.filter(({ method }) => method === 'compacted' || method === 'used').length, 0);

    at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-reset', 'compact-reset'), { how: 'finished' });
    messages = since(adapter, at);
    assert.equal(messages.filter(({ method }) => method === 'used').length, 1);
    assert.equal(messages.filter(({ method }) => method === 'compacted').length, 1);
  } finally {
    await adapter.close();
  }
});

test('nested tool usage is reported once with tool timing and preserves the last assistant message', async () => {
  const { adapter } = await fakeStarts();
  try {
    let at = adapter.said.length;
    const ended = await turn(adapter, 'm-tool', 'tool-result-usage');
    assert.equal(ended.how, 'failed');
    const messages = since(adapter, at);
    const used = messages.filter(({ method }) => method === 'used');
    assert.equal(used.length, 2, 'tool_execution_end.result.usage is not counted too');
    assert.equal(used[0].params.model, 'acme/one');
    assert.equal(used[0].params.cut_off, true);
    assert.deepEqual(used[1].params.usage, { input: 5, output: 3, cache_read: 1, cache_write: 1, cost_micros: 2000 });
    assert.equal('model' in used[1].params, false);
    assert.equal(used[1].params.ended_ms - used[1].params.began_ms, 50);
    assert.equal(messages.filter(({ method }) => method === 'context_used').length, 0);

    at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-plain', 'tool-result-plain'), { how: 'finished' });
    const plain = since(adapter, at);
    assert.equal(plain.filter(({ method }) => method === 'used').length, 0);
    assert.equal(plain.filter(({ method }) => method === 'context_used').length, 0);
  } finally {
    await adapter.close();
  }
});

test('malformed usage never crashes or emits null counters and leaves the session usable', async () => {
  const { adapter } = await fakeStarts();
  try {
    let at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-malformed', 'malformed'), { how: 'finished' });
    let messages = since(adapter, at);
    const used = messages.filter(({ method }) => method === 'used');
    const context = messages.filter(({ method }) => method === 'context_used');
    assert.equal(used.length, 2);
    assert.deepEqual(
      used.map(({ params }) => params.usage),
      [
        { input: 10, output: 5, cache_read: 0, cache_write: 0 },
        { input: 1, output: 2, cache_read: 3, cache_write: 4, cost_micros: 3 },
      ],
    );
    assert.deepEqual(context.map(({ params }) => params.tokens), [15, 42, 10]);
    assert.equal(messages.some(({ params }) => hasNull(params)), false);

    at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-learn', 'learn'), { how: 'finished' });
    messages = since(adapter, at);
    assert.deepEqual(messages.find(({ method }) => method === 'used').params.usage, { input: 1, output: 1, cache_read: 0, cache_write: 0 });
    assert.equal(messages.find(({ method }) => method === 'context_used').params.tokens, 2);
  } finally {
    await adapter.close();
  }
});

test('assistant context, cut_off, and model precedence follow the stop reason', async () => {
  const base = { name: 'One', apis: ['chat_completions'], efforts: [], longest_answer: 64_000, sees_images: false };
  const provider = {
    id: 'acme',
    name: 'Acme',
    word: 'a-word',
    apis: { chat_completions: address },
    models: [
      { ...base, id: 'acme/one', context: 200_000 },
      { ...base, id: 'acme/two', context: 100_000 },
    ],
  };
  const { adapter } = await fakeStarts({ choice, provider });
  try {
    for (const [reason, cutOff, hasContext] of [
      ['stop', false, true],
      ['toolUse', false, true],
      ['length', true, true],
      ['aborted', true, false],
      ['error', true, false],
    ]) {
      const at = adapter.said.length;
      const ended = await turn(adapter, `m-${reason}`, `stop:${reason}`);
      assert.equal(ended.how, reason === 'error' ? 'failed' : 'finished');
      const messages = since(adapter, at);
      const used = messages.filter(({ method }) => method === 'used');
      assert.equal(used.length, 1, reason);
      assert.equal(used[0].params.model, 'acme/two', reason);
      assert.equal(used[0].params.cut_off === true, cutOff, reason);
      if (!cutOff) assert.equal('cut_off' in used[0].params, false, reason);
      const context = messages.filter(({ method }) => method === 'context_used');
      assert.equal(context.length, hasContext ? 1 : 0, reason);
      if (hasContext) {
        assert.deepEqual(context[0].params, { tokens: 30, window: 100_000, model: 'acme/two' }, reason);
      }
    }

    const at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-fallback', 'model-fallback'), { how: 'finished' });
    const messages = since(adapter, at);
    assert.equal(messages.find(({ method }) => method === 'used').params.model, 'acme/one');
    assert.deepEqual(messages.find(({ method }) => method === 'context_used').params, { tokens: 18, window: 200_000, model: 'acme/one' });
  } finally {
    await adapter.close();
  }
});

test('cost provenance and zero-token billed responses are handled without guesses', async () => {
  const base = { input: 10, output: 5, cacheRead: 2, cacheWrite: 1, totalTokens: 18 };
  assert.equal(normalizeUsage(null), null);
  assert.equal(normalizeUsage(base, {})?.usage.cost_micros, undefined);
  assert.equal(normalizeUsage({ ...base, cost: { total: 0.5, totalFromProvider: true } }, {})?.usage.cost_micros, 500_000);
  assert.equal(normalizeUsage({ ...base, cost: { total: 0.5, totalFromProvider: false } }, { trustUnmarkedPositiveCost: true })?.usage.cost_micros, undefined);
  assert.equal(normalizeUsage({ ...base, cost: { total: 0.5 } }, { trustUnmarkedPositiveCost: false })?.usage.cost_micros, undefined);
  assert.equal(normalizeUsage({ ...base, cost: { total: 0.5 } }, { trustUnmarkedPositiveCost: true })?.usage.cost_micros, 500_000);
  assert.equal(normalizeUsage({ ...base, cost: { total: 0, totalFromProvider: true } }, {})?.usage.cost_micros, 0);
  assert.equal(normalizeUsage({ ...base, cost: { total: 0 } }, { trustUnmarkedPositiveCost: true })?.usage.cost_micros, undefined);
  assert.equal(normalizeUsage({ ...base, cost: { total: -1, totalFromProvider: true } }, {})?.usage.cost_micros, undefined);
  assert.equal(normalizeUsage({ ...base, cost: { total: Number.NaN, totalFromProvider: true } }, {})?.usage.cost_micros, undefined);
  assert.equal(normalizeUsage({ ...base, cost: { total: 1e9, totalFromProvider: true } }, {})?.usage.cost_micros, undefined);
  assert.deepEqual(
    normalizeUsage({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { total: 0.005, totalFromProvider: true } }, {}),
    { usage: { input: 0, output: 0, cache_read: 0, cache_write: 0, cost_micros: 5000 }, tokens: 0 },
  );
  assert.equal(normalizeUsage({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, cost: { total: 0, totalFromProvider: true } }, {}).usage, null);

  const { adapter } = await fakeStarts();
  try {
    let at = adapter.said.length;
    assert.deepEqual(await turn(adapter, 'm-zero', 'zero-token-cost'), { how: 'finished' });
    let messages = since(adapter, at);
    assert.deepEqual(messages.find(({ method }) => method === 'used').params.usage, { input: 0, output: 0, cache_read: 0, cache_write: 0, cost_micros: 5000 });
    assert.equal(messages.filter(({ method }) => method === 'context_used').length, 0);

    for (const [scenario, expected] of [
      ['unmarked-pi', 10_000],
      ['unmarked-other', undefined],
      ['unmarked-false', undefined],
      ['unmarked-zero', undefined],
    ]) {
      at = adapter.said.length;
      assert.deepEqual(await turn(adapter, `m-${scenario}`, scenario), { how: 'finished' });
      messages = since(adapter, at);
      const usage = messages.find(({ method }) => method === 'used').params.usage;
      assert.equal(usage.cost_micros, expected, scenario);
    }
  } finally {
    await adapter.close();
  }
});

test('OpenCode Go keeps built-in compatibility while catalog fields stay ours', async () => {
  const builtin = {
    provider: 'opencode-go',
    id: 'deepseek-v4.1-flash',
    api: 'openai-completions',
    compat: {
      supportsStore: false,
      supportsStrictMode: true,
      maxTokensField: 'max_tokens',
      requiresReasoningContentOnAssistantMessages: true,
      thinkingFormat: 'deepseek',
    },
  };
  const ours = { supportsStore: false, maxTokensField: 'max_tokens' };
  const model = {
    id: 'deepseek-v4.1-flash',
    name: 'DeepSeek V4.1 Flash',
    api: 'openai-completions',
    baseUrl: 'https://meh.example/v1',
    reasoning: true,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow: 100_000,
    maxTokens: 64_000,
    compat: ours,
  };
  const config = { name: 'OpenCode Go', apiKey: '$MEH_WORD', authHeader: true, models: [model] };
  const merged = withBuiltinCompat('opencode-go', config, (provider, id) => (provider === 'opencode-go' && id === 'deepseek-v4.1-flash' ? builtin : undefined));
  assert.deepEqual(merged.models[0].compat, { ...builtin.compat, ...ours });
  assert.equal(merged.models[0].baseUrl, model.baseUrl);
  assert.deepEqual(merged.models[0].cost, model.cost);
  assert.equal(merged.models[0].contextWindow, 100_000);
  assert.equal(merged.name, config.name);
  assert.equal(merged.apiKey, config.apiKey);
  assert.equal(merged.authHeader, true);
  assert.deepEqual(withBuiltinCompat('opencode-go', config, () => undefined), config);
  const otherApi = { ...config, models: [{ ...model, api: 'openai-responses' }] };
  assert.deepEqual(withBuiltinCompat('opencode-go', otherApi, () => builtin), otherApi);
});

test('OpenCode Go built-in compatibility reaches Pi requests', { skip: !program }, async () => {
  const model = {
    id: 'deepseek-v4.1-flash',
    name: 'DeepSeek V4.1 Flash',
    apis: ['chat_completions'],
    efforts: ['high'],
    context: 200_000,
    longest_answer: 64_000,
    sees_images: false,
  };
  const provider = {
    id: 'opencode-go',
    name: 'OpenCode Go',
    word: 'a-word',
    apis: { chat_completions: address },
    models: [model],
  };
  const { adapter } = await begins({ choice: { model: model.id, effort: 'high' }, provider });
  try {
    const ended = adapter.says('turn_ended');
    await adapter.asks('say', { ...say('m1', 'hello'), choice: { model: model.id, effort: 'high' } });
    assert.deepEqual(await ended, { how: 'finished' });
    const sent = asked.at(-1).said;
    assert.deepEqual(sent.thinking, { type: 'enabled' });
    assert.equal(sent.reasoning_effort, 'high');
  } finally {
    await adapter.close();
  }
});
