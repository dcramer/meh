import * as fs from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fix, kind, long, sleep, title } from './pretend.mjs';

if (process.argv.includes('--version')) {
  console.log('1.5.32');
  process.exit();
}

const given = process.argv.indexOf('--gemini-dir') + 1;
const folder = given ? process.argv[given] : join(homedir(), '.gemini');
const token = join(folder, 'antigravity-cli/antigravity-oauth-token');
if (process.argv.includes('--login')) {
  const page = 'https://accounts.google.com/o/oauth2/auth?client_id=pretend&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&state=abc';
  console.log(`Open this link in a browser to log in with Google:\n\n  ${page}\n`);
  console.log('Then paste the authorization code, or the full URL of the page you land on, and press Enter:');
  createInterface({ input: process.stdin }).once('line', (code) => {
    if (code.trim() === 'wrong') {
      console.log('error: the authorization code was not accepted');
      process.exit(1);
    }
    fs.mkdirSync(dirname(token), { recursive: true });
    fs.writeFileSync(token, 'pretend');
    console.log('Logged in as you@example.com.');
    process.exit();
  });
} else if (process.argv.includes('usage')) {
  usage();
} else {
  serve();
}

function usage() {
  if (!fs.existsSync(token)) {
    console.error('Error: Please sign in to view account usage.');
    process.exit(1);
  }
  const at = (hours) => new Date(Date.now() + hours * 3_600_000).toISOString();
  const bucket = (id, window, remaining_fraction, reset_time) => ({ id, window, remaining_fraction, reset_time });
  const groups = [
    { name: 'Gemini Models', buckets: [bucket('gemini-weekly', 'weekly', 0.71, at(90)), bucket('gemini-5h', '5h', 0.18, at(2))] },
    { name: 'Claude and GPT models', buckets: [bucket('3p-weekly', 'weekly', 1), bucket('3p-5h', '5h', 1)] },
  ];
  console.log(JSON.stringify({ status: 'SUCCESS', command: { name: 'usage', data: { groups } } }));
}

function serve() {
  const send = (message) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
  const sessions = new Map();
  const levels = { flash: ['low', 'medium', 'high'], pro: ['low', 'high'] };
  let made = 0;
  let method = 'oauth-personal';

  const isSignedIn = () => (method === 'oauth-personal' ? fs.existsSync(token) : method !== null);
  const option = (value, name, description) => ({ value, name, description });
  const configOptions = ({ model, level }) => [
    {
      id: 'model',
      name: 'Model',
      type: 'select',
      currentValue: model,
      options: [option('flash', 'Gemini Flash', 'Fast'), option('pro', 'Gemini Pro', 'Most capable')],
    },
    {
      id: 'thought_level',
      name: 'Thinking',
      type: 'select',
      currentValue: level,
      options: levels[model].map((value) => option(value, value, '')),
    },
  ];

  async function turn(session, sessionId, words) {
    const update = (update) => send({ method: 'session/update', params: { sessionId, update } });
    const over = () => session.stopped;
    const say = async (text) => {
      const messageId = `m_${++made}`;
      for (const part of text.match(/.{1,6}/gs)) {
        if (over()) return;
        update({ sessionUpdate: 'agent_message_chunk', messageId, content: { type: 'text', text: part } });
        await sleep(25);
      }
    };
    const run = async (command, output, status, ms) => {
      if (over()) return;
      const toolCallId = `t_${++made}`;
      update({ sessionUpdate: 'tool_call', toolCallId, title: command, name: 'run_command', kind: 'execute', status: 'in_progress', rawInput: { CommandLine: command } });
      for (let waited = 0; waited < ms && !over(); waited += 100) await sleep(100);
      const content = [{ type: 'content', content: { type: 'text', text: output } }];
      update({ sessionUpdate: 'tool_call_update', toolCallId, status: over() ? 'failed' : status, content });
    };
    if (words.includes('<asked>')) return say(title(words));
    const what = kind(words);
    update({ sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: 'Hm.' } });
    await say("I'll run the tests first.");
    if (what === 'quick') return;
    if (what === 'fail') throw new Error('The model is at capacity');
    if (what === 'out') throw new Error('Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 36m46s.');
    if (what === 'long') for (const text of long) await say(text);
    await run('python3 -m unittest', 'FAILED (failures=1)', 'failed', what === 'slow' ? 600_000 : 1000);
    if (over()) return;
    fix(session.cwd);
    const diff = { type: 'diff', path: join(session.cwd, 'calc.py'), oldText: '    return a - b', newText: '    return a + b' };
    update({ sessionUpdate: 'tool_call', toolCallId: `t_${++made}`, title: 'Edit calc.py', name: 'edit_file', kind: 'edit', status: 'completed', content: [diff] });
    await run('python3 -m unittest', 'OK', 'completed', 1000);
    await say('Done. `add` adds now, and the tests pass.');
  }

  const open = ({ cwd, sessionId }) => {
    if (!isSignedIn()) throw Object.assign(new Error('Authentication required'), { code: -32000 });
    const id = sessionId ?? crypto.randomUUID();
    const session = { cwd, model: 'flash', level: 'medium' };
    sessions.set(id, session);
    return { sessionId: id, configOptions: configOptions(session), _meta: { antigravity: { tier: 'Google AI Pro' } } };
  };
  const methods = {
    initialize: () => ({ protocolVersion: 1, agentCapabilities: { loadSession: true }, agentInfo: { name: 'Antigravity ACP Server', version: '1.5.32' } }),
    authenticate({ methodId }) {
      if (methodId === 'agent-platform' && process.env.GOOGLE_CLOUD_PROJECT !== 'acme-1') {
        throw new Error('could not find default credentials');
      }
      method = methodId;
      return {};
    },
    'session/new': open,
    'session/resume': open,
    'session/close': () => ({}),
    'session/set_config_option'({ sessionId, configId, value }) {
      const session = sessions.get(sessionId);
      if (configId === 'model') Object.assign(session, { model: value, level: levels[value].at(-1) });
      else session.level = value;
      return { configOptions: configOptions(session) };
    },
    async 'session/prompt'({ sessionId, prompt }) {
      const session = sessions.get(sessionId);
      session.stopped = true;
      const before = session.turn;
      const words = prompt.map((part) => part.text ?? '').join('\n');
      session.cancelled = false;
      session.turn = (async () => {
        await before?.catch(() => {});
        session.stopped = false;
        await turn(session, sessionId, words);
      })();
      await session.turn;
      return { stopReason: session.cancelled ? 'cancelled' : 'end_turn', usage: { inputTokens: 1200, outputTokens: 80, totalTokens: 1280 } };
    },
    'session/cancel'({ sessionId }) {
      const session = sessions.get(sessionId);
      if (session) session.stopped = session.cancelled = true;
    },
  };

  createInterface({ input: process.stdin })
    .on('line', async (line) => {
      const { id, method, params } = JSON.parse(line);
      if (!method) return;
      try {
        const result = (await methods[method]?.(params ?? {})) ?? {};
        if (id !== undefined) send({ id, result });
      } catch (error) {
        if (id !== undefined) send({ id, error: { code: error.code ?? -32603, message: error.message } });
      }
    })
    .on('close', () => process.exit(0));
}
