#!/usr/bin/env node
import * as fs from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

const given = process.argv.indexOf('--gemini-dir') + 1;
const home = given ? process.argv[given] : join(homedir(), '.gemini');
const conversations = join(home, 'antigravity-cli/conversations');
const at = (id) => join(conversations, `${id}.db`);
const open = new Map();
const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
const refuse = (code, message) => {
  throw Object.assign(new Error(message), { code });
};

const read = (id) => {
  try {
    return JSON.parse(fs.readFileSync(at(id), 'utf8'));
  } catch {
    return null;
  }
};

const methods = {
  initialize: () => ({ protocolVersion: 1, agentCapabilities: { loadSession: true } }),
  authenticate: () => ({}),
  'session/new'() {
    const sessionId = crypto.randomUUID();
    open.set(sessionId, []);
    return { sessionId };
  },
  'session/resume'({ sessionId }) {
    open.set(sessionId, read(sessionId) ?? refuse(-32603, 'Failed to read session'));
    return {};
  },
  'session/load'({ sessionId }) {
    open.set(sessionId, read(sessionId) ?? refuse(-32002, 'Session not found'));
    return {};
  },
  'session/prompt'({ sessionId, prompt }) {
    const said = open.get(sessionId);
    said.push(prompt.map((part) => part.text ?? '').join('\n'));
    fs.appendFileSync(join(home, 'heard.jsonl'), `${JSON.stringify(said)}\n`);
    said.push('Done.');
    fs.mkdirSync(conversations, { recursive: true });
    fs.writeFileSync(at(sessionId), JSON.stringify(said));
    const content = { type: 'text', text: 'Done.' };
    const update = { sessionUpdate: 'agent_message_chunk', messageId: crypto.randomUUID(), content };
    send({ method: 'session/update', params: { sessionId, update } });
    return { stopReason: 'end_turn', usage: { inputTokens: 3, outputTokens: 1, totalTokens: 4 } };
  },
};

createInterface({ input: process.stdin })
  .on('line', (line) => {
    const { id, method, params } = JSON.parse(line);
    if (id === undefined || !method) return;
    try {
      send({ id, result: methods[method]?.(params) ?? {} });
    } catch ({ code = -32603, message }) {
      send({ id, error: { code, message } });
    }
  })
  .on('close', () => process.exit());
