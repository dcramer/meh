// A pretend Claude, for looking at meh. It does the same few things each time and calls
// nobody. It stands in for agents/claude.mjs, and for the claude program itself.

import { createInterface } from 'node:readline';
import { fix, kind, long, picture, sleep, title } from './pretend.mjs';

if (process.argv.includes('--version')) {
  console.log('2.1.0 (Claude Code)');
  process.exit();
}

const send = (message) => process.stdout.write(JSON.stringify(message) + '\n');
let next = 0;
const waiting = new Map();
const request = (method, params) =>
  new Promise((resolve, reject) => {
    waiting.set(++next, { resolve, reject });
    send({ id: next, method, params });
  });

const folders = new Map();
let made = 0;

async function turn(thread, words) {
  const message = (message) => send({ method: 'message', params: { thread, message: { parent_tool_use_id: null, ...message } } });
  const say = async (text) => {
    const id = `msg_${++made}`;
    message({ type: 'stream_event', event: { type: 'message_start', message: { id } } });
    for (const part of text.match(/.{1,6}/gs)) {
      message({ type: 'stream_event', event: { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: part } } });
      await sleep(25);
    }
    message({ type: 'assistant', message: { id, content: [{ type: 'text', text }] } });
  };
  const step = async (name, input, content, ms) => {
    const id = `toolu_${++made}`;
    message({ type: 'assistant', message: { id: `msg_${made}`, content: [{ type: 'tool_use', id, name, input }] } });
    await sleep(ms);
    const result = { type: 'tool_result', tool_use_id: id, content };
    message({ type: 'user', message: { role: 'user', content: [result] }, tool_use_result: {} });
  };
  const end = (more) =>
    message({ type: 'result', subtype: 'success', is_error: false, result: 'ok', usage: { input_tokens: 1200, output_tokens: 340 }, ...more });

  const what = kind(words);
  await say("I'll look at how it's done now.");
  if (what === 'quick') return end();
  if (what === 'fail') return end({ is_error: true, result: 'Overloaded' });
  if (what === 'long') {
    for (const text of long) {
      await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 100);
      await say(text);
    }
    return end();
  }
  if (what === 'huge') {
    for (let at = 1; at <= 300; at++) {
      const data = at % 5 ? null : picture(at / 5);
      const seen = data && [{ type: 'image', source: { type: 'base64', media_type: 'image/png', data } }];
      await step('Read', { file_path: data ? `screen-${at}.png` : `part-${at}.py` }, seen ?? 'x = 1\n'.repeat(40), 5);
      if (at % 5 === 0) await say(`That was part ${at}.`);
    }
    return end();
  }
  await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 500);
  await step('Bash', { command: 'python3 -m unittest' }, 'FAILED (failures=1)', what === 'slow' ? 600_000 : 1000);
  await say('`add` subtracts. I can fix it in place or write it again.');
  const question = { question: 'Should I fix `add` in place?', choices: ['Fix it in place', 'Write it again'], pick: 0 };
  await request('tool', { thread, name: 'ask_user', arguments: question }).catch(console.error);
  await say('On it.');
  fix(folders.get(thread));
  await step('Edit', { file_path: 'calc.py', old_string: 'a - b', new_string: 'a + b' }, 'The file calc.py has been updated.', 700);
  await step('Bash', { command: 'python3 -m unittest' }, 'OK', 1000);
  await say('Done. `add` adds now, and the tests pass.');
  end();
}

const methods = {
  start({ thread, folder }) {
    folders.set(thread, folder);
    return {};
  },
  send({ thread, content }) {
    turn(thread, JSON.stringify(content));
    return {};
  },
  interrupt: () => ({}),
  stop: () => ({}),
  ask: ({ prompt }) => title(prompt),
  inspect: () => ({
    account: { email: 'you@example.com', subscriptionType: 'max' },
    models: [
      { value: 'default', displayName: 'Opus', description: 'Most capable', supportsEffort: true, supportedEffortLevels: ['low', 'medium', 'high'] },
      { value: 'haiku', displayName: 'Haiku', description: 'Fastest' },
    ],
  }),
};

createInterface({ input: process.stdin })
  .on('line', async (line) => {
    const { id, method, params, result, error } = JSON.parse(line);
    if (!method) {
      const call = waiting.get(id);
      waiting.delete(id);
      return error ? call?.reject(new Error(error.message)) : call?.resolve(result);
    }
    try {
      send({ id, result: await methods[method](params) });
    } catch (cause) {
      send({ id, error: { message: cause.message } });
    }
  })
  .on('close', () => process.exit(0));
