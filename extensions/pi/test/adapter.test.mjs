import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { IS_STUCK_MS, until } from '../../../scripts/until.mjs';
import { eachLine, writeLine } from '../ndjson.mjs';

const program = [join(import.meta.dirname, '../../../agents/commands/pi')].find((path) => existsSync(path));
let folder;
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
  if (command && said.messages.at(-1).role !== 'tool') {
    const call = { name: 'bash', arguments: JSON.stringify({ command }) };
    send({ role: 'assistant', tool_calls: [{ index: 0, id: `call_${asked.length}`, type: 'function', function: call }] });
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
  asked = [];
  goesOn = (go) => go();

  constructor(what = 'session', env = {}) {
    this.#program = spawn(process.execPath, [join(import.meta.dirname, '../adapter.mjs')], { stdio: ['pipe', 'pipe', 'inherit'], env: { PATH: process.env.PATH, HOME: folder, MEH_FOR: what, ...env } });
    open.add(this);
    this.gone = new Promise((done) => this.#program.on('exit', done)).then(() => open.delete(this));
    eachLine(this.#program.stdout, (line) => this.#hears(JSON.parse(line)));
  }

  #hears(message) {
    if (message.id !== undefined && message.method) {
      this.asked.push(message.method);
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

  says(method) {
    return new Promise((done, fail) => {
      const waited = setTimeout(() => fail(new Error(`never said ${method}, but ${JSON.stringify(this.said.slice(-5))}`)), IS_STUCK_MS);
      this.#waiting.push({ is: (message) => message.method === method, done: (message) => void (clearTimeout(waited), done(message.params)) });
    });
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
  assert.deepEqual(adapter.kinds(), ['turn_began', 'heard', 'used', 'step', 'step', 'wrote', 'used', 'turn_ended']);
  const steps = adapter.said.filter(({ method }) => method === 'step').map(({ params }) => params);
  assert.deepEqual(steps.map(({ kind, subject, status }) => [kind, subject, status]), [['run', 'echo hi', 'running'], ['run', 'echo hi', 'done']]);
  assert.match(steps[1].result[0].text, /hi/);
  assert.deepEqual(adapter.said.findLast(({ method }) => method === 'used').params.usage, { input: 60, output: 10, cache_read: 40, cache_write: 0 });
  const { headers, said } = asked.at(-1);
  assert.equal(headers.authorization, 'Bearer a-word');
  assert.equal(said.max_tokens, 64_000);
  assert.match(JSON.stringify(said), /IN THE REPOSITORY/);
  assert.doesNotMatch(JSON.stringify(said), /ABOVE THE REPOSITORY/);
  assert.match(JSON.stringify(said), /of-the-repository/);
  assert.doesNotMatch(JSON.stringify(said), /of-the-person/);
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

test('a message during a turn is heard in it, and one that is stopped is dropped', { skip: !program }, async () => {
  const { adapter } = await begins();
  const ran = adapter.says('step');
  const ended = adapter.says('turn_ended');
  await adapter.asks('say', say('m1', 'run sleep 1'));
  await ran;
  await adapter.asks('steer', say('m2', 'and this'));
  assert.deepEqual(await ended, { how: 'finished' });
  const heard = () => adapter.said.filter(({ method }) => method === 'heard').map(({ params }) => params.message);
  assert.deepEqual(heard(), ['m1', 'm2']);
  const runs = adapter.says('step');
  const stopped = adapter.says('turn_ended');
  await adapter.asks('say', say('m3', 'run sleep 30'));
  await runs;
  await adapter.asks('steer', say('m4', 'never read'));
  await adapter.asks('stop');
  assert.deepEqual(await stopped, { how: 'stopped' });
  assert.deepEqual(adapter.said.filter(({ method }) => method === 'dropped').map(({ params }) => params.message), ['m4']);
  await turn(adapter, 'm5', 'go on');
  assert.deepEqual(heard(), ['m1', 'm2', 'm3', 'm5']);
  assert.doesNotMatch(JSON.stringify(asked.at(-1).said), /never read/);
  await adapter.close();
});

test('it waits between two steps, so a message is in its next question', { skip: !program }, async () => {
  const { adapter } = await begins();
  adapter.goesOn = async (go) => {
    await adapter.asks('steer', say('m2', 'and this'));
    go();
  };
  const before = asked.length;
  assert.deepEqual(await turn(adapter, 'm1', 'run echo hi'), { how: 'finished' });
  assert.deepEqual(adapter.asked, ['between_steps']);
  assert.equal(asked.length, before + 2);
  assert.match(JSON.stringify(asked.at(-1).said), /and this/);

  const held = new Promise((done) => (adapter.goesOn = done));
  const stopped = adapter.says('turn_ended');
  await adapter.asks('say', say('m3', 'run echo again'));
  await held;
  await adapter.asks('stop');
  assert.deepEqual(await stopped, { how: 'stopped' });
  adapter.goesOn = (go) => go();
  assert.deepEqual(await turn(adapter, 'm4', 'go on'), { how: 'finished' });
  await adapter.close();
});

const after_ms = (ms) => new Promise((done) => setTimeout(done, ms));

const meddles = async (first) => {
  const { adapter, session } = await begins();
  const back = new Set();
  const all = [];
  const of = (method) => adapter.said.filter((it) => it.method === method).map(({ params }) => params.message);
  for (let at = 0; at < 6; at += 1) {
    const [one, two] = [`m${first}-${at}-one`, `m${first}-${at}-two`];
    const wait = first * 2 + at * 7;
    all.push(one, two);
    await adapter.asks('say', say(one, `run echo ${one}`));
    await after_ms(wait);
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
  await after_ms(100);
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
