import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { appendFileSync, existsSync, mkdirSync, readFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { createInterface } from 'node:readline';

const NOT_SIGNED_IN = 1;
const GONE = 2;
const write = (to, message) => to.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
const say = (method, params) => write(process.stdout, { method, ...(params ? { params } : {}) });
const waits = new Map();
const askMeh = (method) =>
  new Promise((done) => {
    const id = `a${waits.size}`;
    waits.set(id, done);
    write(process.stdout, { id, method });
  });
const refuse = (code, message) => {
  throw Object.assign(new Error(message), { code });
};

let at;
let file;
let session;
let saved = [];
let waiting = null;
let turn = null;
const servers = new Map();
const [, , SET_UP_WITH, ITS_FOLDER] = process.argv;

const keepsIn = () => ITS_FOLDER ?? at.keeps_in;
const fileOf = (id) => join(keepsIn(), `${id}.jsonl`);
const linesOf = (path) => readFileSync(path, 'utf8').split('\n').filter(Boolean).map((line) => JSON.parse(line));
const save = (message, from) => {
  appendFileSync(file, `${JSON.stringify({ message, from })}\n`);
  saved.push({ message, from });
};

const connect = async ({ name, command, args, environment }) => {
  const its = spawn(command, args, { env: { ...process.env, ...environment }, stdio: ['pipe', 'pipe', 'inherit'] });
  const answers = new Map();
  createInterface({ input: its.stdout }).on('line', (line) => {
    const { id, result, error } = JSON.parse(line);
    answers.get(id)?.({ result, error });
  });
  const ask = (method, params) =>
    new Promise((done) => {
      const id = answers.size + 1;
      answers.set(id, done);
      write(its.stdin, { id, method, params });
    });
  await ask('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'small', version: '1' } });
  write(its.stdin, { method: 'notifications/initialized' });
  const { tools } = (await ask('tools/list', {})).result;
  servers.set(name, { its, ask, tools });
};

const whoIs = () => {
  const { signed_in, local } = at.pays ?? {};
  if (local) return SET_UP_WITH ? { local: SET_UP_WITH } : null;
  if (!signed_in) return null;
  const kept = join(signed_in.folder ?? at.keeps_in, 'auth.json');
  return existsSync(kept) ? { signed_in: JSON.parse(readFileSync(kept, 'utf8')) } : null;
};
const PLANS = { id: 'acme-1', name: 'Acme 1', efforts: [] };
const LIMITS = { limits: [{ window: '5-hour', used_percent: 29.5 }] };

const asks = async (messages, tools, { model }, signal) => {
  if (!at.provider) {
    const heard = messages.filter(({ role }) => role === 'user').length;
    const payer = at.pays.local?.way ?? whoIs().signed_in.email;
    return { content: `${payer} paid for ${heard}`, calls: [], usage: { prompt_tokens: 9, completion_tokens: 2 } };
  }
  const { apis, word } = at.provider;
  const response = await fetch(`${apis.chat_completions}/chat/completions`, {
    method: 'POST',
    signal,
    headers: { authorization: `Bearer ${word}`, 'content-type': 'application/json' },
    body: JSON.stringify({ model, messages, stream: true, ...(tools.length ? { tools } : {}) }),
  });
  const text = await response.text();
  if (!response.ok) throw new Error(JSON.parse(text).error.message);
  const parts = text.split('\n\n').filter((part) => part.startsWith('data: {')).map((part) => JSON.parse(part.slice(6)));
  const deltas = parts.map((part) => part.choices[0].delta);
  return {
    content: deltas.map((delta) => delta.content ?? '').join(''),
    calls: deltas.flatMap((delta) => delta.tool_calls ?? []),
    usage: parts.at(-1).usage,
  };
};

const hears = () => {
  if (!waiting) return;
  const { message, text } = waiting;
  waiting = null;
  save({ role: 'user', content: text }, message);
  say('heard', { message, saved: true });
};

const calls = async ({ id, function: { name, arguments: given } }) => {
  const [server, tool] = name.split('__');
  const its = `${server}.${tool}`;
  const step = { id, kind: 'other', subject: its, tool: its };
  say('step', { ...step, status: 'running' });
  const { result, error } = await servers.get(server).ask('tools/call', { name: tool, arguments: JSON.parse(given) });
  say('step', { ...step, status: error ? 'failed' : 'done', result: result?.content ?? [] });
  return { role: 'tool', tool_call_id: id, content: JSON.stringify(result ?? error) };
};

const works = async (choice) => {
  const its = new AbortController();
  turn = its;
  say('turn_began');
  const all = [...servers].flatMap(([server, { tools }]) => tools.map(({ name, description, inputSchema }) => ({ type: 'function', function: { name: `${server}__${name}`, description, parameters: inputSchema } })));
  const stopped = new Promise((_, stops) => its.signal.addEventListener('abort', () => stops(new Error('stopped'))));
  stopped.catch(() => {});
  let how = { how: 'finished' };
  try {
    for (let goes_on = true; goes_on; ) {
      hears();
      const began_ms = Date.now();
      const reply = await asks(saved.map(({ message }) => message), all, choice, its.signal);
      const { prompt_tokens: input, completion_tokens: output } = reply.usage;
      say('used', { model: choice.model, usage: { input, output, cache_read: 0, cache_write: 0 }, began_ms, ended_ms: Date.now() });
      if (reply.content) say('wrote', { reply: `${saved.length}`, text: reply.content });
      const answers = [];
      for (const call of reply.calls) answers.push(await Promise.race([calls(call), stopped]));
      save({ role: 'assistant', content: reply.content, ...(reply.calls.length ? { tool_calls: reply.calls } : {}) });
      answers.forEach((answer) => save(answer));
      if (answers.length) await Promise.race([askMeh('between_steps'), stopped]);
      goes_on = answers.length > 0 || waiting !== null;
    }
  } catch (error) {
    how = its.signal.aborted ? { how: 'stopped' } : { how: 'failed', error: error.message };
  }
  if (waiting) say('dropped', { message: waiting.message });
  waiting = null;
  turn = null;
  say('turn_ended', how);
  say('rests', { can: true, may_begin: false });
};

const takes = ({ message, content }) => {
  if (waiting) refuse(-1, 'one at a time');
  waiting = { message, text: content.map(({ text }) => text).join('\n') };
};

const FOR = {
  session: {
    start: async (given) => {
      at = given;
      session = at.session ?? randomUUID();
      file = fileOf(session);
      if (at.session && !existsSync(file)) refuse(GONE, 'no such session');
      if (!at.provider && !whoIs()) refuse(NOT_SIGNED_IN, 'nobody is signed in');
      mkdirSync(keepsIn(), { recursive: true });
      if (at.session) saved = linesOf(file);
      await Promise.all(at.servers.map(connect));
      say('rests', { can: true, may_begin: false });
      return { session, can: { steer: true }, who: whoIs() };
    },
    who: () => ({ who: whoIs() }),
    say: (given) => {
      takes(given);
      works(given.choice);
    },
    steer: takes,
    give_back: ({ message }) => {
      const given_back = waiting?.message === message;
      if (given_back) waiting = null;
      return { given_back };
    },
    stop: () => (turn ? turn.abort() : refuse(-1, 'nothing is running')),
    stop_task: () => refuse(-1, 'nothing in the background'),
    answer: () => {},
  },
  probe: {
    open: (given) => void (at = given),
    who: () => ({ who: whoIs() }),
    limits: () => LIMITS,
    models: () => ({ models: (at.provider?.models ?? [PLANS]).map(({ id, name, efforts }) => ({ id, name, description: '', efforts, default_effort: null, is_default: false })) }),
    skills: ({ skills }) => ({ skills: skills.map((path) => ({ name: basename(path) })) }),
    ask: async ({ text, choice }) => ({ text: (await asks([{ role: 'user', content: text }], [], choice)).content }),
    what_it_heard: ({ session, messages }) => {
      if (!existsSync(fileOf(session))) refuse(GONE, 'no such session');
      const has = new Set(linesOf(fileOf(session)).map(({ from }) => from));
      return { messages: messages.filter((message) => has.has(message)), knows_all: true };
    },
    files: ({ session }) => ({ records: [fileOf(session)].filter(existsSync) }),
  },
};

const answers = FOR[process.env.MEH_FOR];
createInterface({ input: process.stdin })
  .on('line', async (line) => {
    const { id, method, params } = JSON.parse(line);
    if (!method) return waits.get(id)();
    try {
      write(process.stdout, { id, result: (await answers[method](params)) ?? {} });
    } catch ({ code = -1, message }) {
      write(process.stdout, { id, error: { code, message } });
    }
  })
  .on('close', () => {
    for (const { its } of servers.values()) its.stdin.end();
    process.exit(0);
  });
