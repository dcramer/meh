import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fix, heardIn, kind, long, saveHeard, skills, sleep, title } from './pretend.mjs';

if (process.argv.includes('--version')) {
  console.log('codex-cli 0.177.0');
  process.exit();
}

const send = (message) => process.stdout.write(JSON.stringify(message) + '\n');
const folders = new Map();
let made = 0;
let packs = [];
let steered = [];
const interrupted = new Set();

async function turn(threadId, id, input, handover) {
  const notify = (method, params) => send({ method, params: { threadId, ...params } });
  const item = (item) => notify('item/completed', { item: { id: `item_${++made}`, ...item } });
  const say = async (text) => {
    const itemId = `item_${++made}`;
    for (const delta of text.match(/.{1,6}/gs)) {
      notify('item/agentMessage/delta', { itemId, delta });
      await sleep(25);
    }
    notify('item/completed', { item: { type: 'agentMessage', id: itemId, text } });
  };
  const read = (clientId) => {
    saveHeard(threadId, clientId);
    notify('item/started', { item: { type: 'userMessage', id: `item_${++made}`, clientId, content: [] } });
  };
  const run = async (command, aggregatedOutput, exitCode, ms) => {
    const step = { type: 'commandExecution', id: `item_${++made}`, command, commandActions: [] };
    notify('item/started', { item: { ...step, status: 'inProgress' } });
    for (const end = Date.now() + ms; Date.now() < end; await sleep(20)) if (interrupted.delete(id)) throw 'interrupted';
    notify('item/completed', { item: { ...step, status: exitCode ? 'failed' : 'completed', aggregatedOutput, exitCode } });
    for (const late of steered.splice(0)) {
      read(late);
      await say('Noted.');
    }
  };
  const end = (more) => notify('turn/completed', { turn: { id, status: 'completed', ...more } });

  const { folder, titles } = folders.get(threadId);
  const words = input.map((part) => part.text ?? '').join('\n');
  await sleep(10);
  notify('turn/started', { turn: { id } });
  if (titles) {
    item({ type: 'agentMessage', text: title(words) });
    return end();
  }
  read(handover);
  const what = kind(words);
  const opened = skills(folder, packs).filter(({ name }) => words.match(/\$[\w:-]+/g)?.includes(`$${name}`));
  if (opened.length) await say(`Using ${opened.map(({ name }) => `\`${name}\``).join(' and ')}.`);
  await say("I'll run the tests first.");
  if (what === 'quick') return end();
  if (what === 'fail') return end({ status: 'failed', error: { message: 'The model is at capacity' } });
  if (what === 'long') for (const text of long) await say(text);
  await run('python3 -m unittest', 'FAILED (failures=1)', 1, what === 'slow' ? 600_000 : 1000);
  fix(folder);
  item({ type: 'fileChange', status: 'completed', changes: [{ path: `${folder}/calc.py`, kind: { type: 'update' }, diff: '@@ -2 +2 @@\n-    return a - b\n+    return a + b\n' }] });
  await run('python3 -m unittest', 'OK', 0, 1000);
  await say('Done. `add` adds now, and the tests pass.');
  end();
}

const isSignedIn = () => existsSync(join(process.env.CODEX_HOME ?? join(homedir(), '.codex'), 'auth.json'));
const open = ({ cwd, ephemeral, threadId }) => {
  const id = threadId ?? crypto.randomUUID();
  folders.set(id, { folder: cwd, titles: ephemeral });
  return { thread: { id } };
};
const methods = {
  initialize: () => ({}),
  'hooks/list': () => ({ data: [] }),
  'account/read': () => ({ account: isSignedIn() ? { type: 'chatgpt', email: 'you@example.com', planType: 'plus' } : null }),
  'model/list': () => ({
    data: [
      { model: 'gpt-pretend', displayName: 'GPT', description: 'Most capable', isDefault: true, defaultReasoningEffort: 'medium', supportedReasoningEfforts: ['low', 'medium', 'high'].map((reasoningEffort) => ({ reasoningEffort })) },
    ],
    nextCursor: null,
  }),
  'skills/extraRoots/set'({ extraRoots }) {
    packs = extraRoots.map(dirname);
    return {};
  },
  'skills/list': ({ cwds: [folder] }) => ({
    data: [{ skills: skills(folder, packs).map(({ name, about }) => ({ name, description: about, scope: 'user', enabled: true })) }],
  }),
  'thread/start': open,
  'thread/resume': open,
  'thread/turns/list'({ threadId }) {
    const heard = heardIn(threadId);
    if (!heard) throw Object.assign(new Error(`thread not loaded: ${threadId}`), { code: -32600 });
    return { data: [{ items: heard.map((clientId) => ({ type: 'userMessage', clientId })) }], nextCursor: null };
  },
  'turn/steer'({ expectedTurnId, clientUserMessageId }) {
    steered.push(clientUserMessageId);
    return { turnId: expectedTurnId };
  },
  'turn/interrupt'({ turnId }) {
    interrupted.add(turnId);
    steered = [];
    return {};
  },
  'turn/start'({ threadId, input, clientUserMessageId }) {
    const id = `turn_${++made}`;
    turn(threadId, id, input, clientUserMessageId).catch((cause) => {
      if (cause !== 'interrupted') throw cause;
      send({ method: 'turn/completed', params: { threadId, turn: { id, status: 'interrupted' } } });
    });
    return { turn: { id } };
  },
};

createInterface({ input: process.stdin })
  .on('line', (line) => {
    const { id, method, params } = JSON.parse(line);
    if (id === undefined || !method) return;
    try {
      send({ id, result: methods[method]?.(params ?? {}) ?? {} });
    } catch ({ code, message }) {
      send({ id, error: { code, message } });
    }
  })
  .on('close', () => process.exit(0));
