import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fix, kind, long, skills, sleep, title } from './pretend.mjs';

if (process.argv.includes('--version')) {
  console.log('codex-cli 0.177.0');
  process.exit();
}

const send = (message) => process.stdout.write(JSON.stringify(message) + '\n');
const folders = new Map();
let made = 0;
let packs = [];

async function turn(threadId, id, input) {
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
  const run = async (command, aggregatedOutput, exitCode, ms) => {
    const step = { type: 'commandExecution', id: `item_${++made}`, command, commandActions: [] };
    notify('item/started', { item: { ...step, status: 'inProgress' } });
    await sleep(ms);
    notify('item/completed', { item: { ...step, status: exitCode ? 'failed' : 'completed', aggregatedOutput, exitCode } });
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
  const what = kind(words);
  const opened = skills(packs).filter(({ name }) => words.match(/\$[\w:-]+/g)?.includes(`$${name}`));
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

const isSignedIn = () => existsSync(join(homedir(), '.codex/auth.json'));
const open = ({ cwd, ephemeral, threadId }) => {
  const id = threadId ?? `thread_${++made}`;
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
  'skills/list': () => ({
    data: [{ skills: skills(packs).map(({ name, about }) => ({ name, description: about, scope: 'user', enabled: true })) }],
  }),
  'thread/start': open,
  'thread/resume': open,
  'turn/start'({ threadId, input }) {
    const id = `turn_${++made}`;
    turn(threadId, id, input);
    return { turn: { id } };
  },
};

createInterface({ input: process.stdin })
  .on('line', (line) => {
    const { id, method, params } = JSON.parse(line);
    if (id === undefined || !method) return;
    send({ id, result: methods[method]?.(params ?? {}) ?? {} });
  })
  .on('close', () => process.exit(0));
