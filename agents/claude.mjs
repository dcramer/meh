// Runs every Claude Code thread on this worker, and nothing else.
//
// mehd talks to this over stdin and stdout, one JSON-RPC message per line. What
// Claude says is passed on as it came; mehd turns it into meh's events, so there
// is one place to test that and it isn't here.

import { query } from '@anthropic-ai/claude-agent-sdk';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { CallToolRequestSchema, ListToolsRequestSchema } from '@modelcontextprotocol/sdk/types.js';
import { createInterface } from 'node:readline';

const threads = new Map();

// --- Talking to mehd ---------------------------------------------------------

// stdout carries the protocol, so nothing else may write to it.
const write = process.stdout.write.bind(process.stdout);
// mehd is gone, so there's nobody to work for.
process.stdout.on('error', () => process.exit(0));
console.log = console.info = console.debug = (...args) => console.error(...args);

const send = (message) => write(JSON.stringify(message) + '\n');
const notify = (method, params) => send({ method, params });

let nextId = 0;
const waiting = new Map();
const request = (method, params) =>
  new Promise((resolve, reject) => {
    const id = ++nextId;
    waiting.set(id, { resolve, reject });
    send({ id, method, params });
  });

// --- One thread --------------------------------------------------------------

/** Messages for Claude, which the SDK reads as an endless stream. */
class Inbox {
  #items = [];
  #wake = null;
  #closed = false;

  push(item) {
    this.#items.push(item);
    this.#wake?.();
  }

  close() {
    this.#closed = true;
    this.#wake?.();
  }

  async *[Symbol.asyncIterator]() {
    while (true) {
      while (this.#items.length) yield this.#items.shift();
      if (this.#closed) return;
      await new Promise((resolve) => (this.#wake = resolve));
      this.#wake = null;
    }
  }
}

/** meh's own tools. mehd says what they are and does the work. */
function mehTools(thread, tools) {
  const server = new Server({ name: 'meh', version: '1' }, { capabilities: { tools: {} } });
  server.setRequestHandler(ListToolsRequestSchema, async () => ({ tools }));
  server.setRequestHandler(CallToolRequestSchema, async ({ params }) => {
    try {
      return await request('tool', { thread, name: params.name, arguments: params.arguments ?? {} });
    } catch (error) {
      return { content: [{ type: 'text', text: error.message }], isError: true };
    }
  });
  return { type: 'sdk', name: 'meh', instance: server };
}

/** The project's own servers. mehd runs them, and its program passes on what's said. */
function servers({ program, servers, env }) {
  const one = (name) => [name, { type: 'stdio', command: program, args: ['mcp', name], env }];
  return Object.fromEntries((servers ?? []).map(one));
}

/** Lets mehd refuse a tool call, or add a note after one. */
function steering(thread) {
  const ask = (when) => async (input) => {
    const advice = await request('steer', {
      thread,
      when,
      tool: input.tool_name,
      input: input.tool_input,
      // One of Claude's helpers, not Claude itself.
      helper: Boolean(input.agent_id),
    }).catch(() => null);
    if (advice?.deny) {
      return {
        hookSpecificOutput: {
          hookEventName: input.hook_event_name,
          permissionDecision: 'deny',
          permissionDecisionReason: advice.deny,
        },
      };
    }
    if (!advice?.note) return {};
    return {
      hookSpecificOutput: { hookEventName: input.hook_event_name, additionalContext: advice.note },
    };
  };
  return {
    PreToolUse: [{ hooks: [ask('before')] }],
    PostToolUse: [{ hooks: [ask('after')] }],
    PostToolUseFailure: [{ hooks: [ask('after')] }],
  };
}

function environment({ config_dir, api_key, env }) {
  // The SDK uses this in place of the real environment, not on top of it.
  const result = { ...process.env, ...env };
  // Left over when mehd itself was started from inside Claude Code.
  for (const name of Object.keys(result)) {
    if (name === 'CLAUDECODE' || name.startsWith('CLAUDE_CODE_')) delete result[name];
  }
  // A key in the environment would quietly bill a thread that's meant to use a
  // subscription, so only the profile's own key gets through.
  delete result.ANTHROPIC_API_KEY;
  delete result.ANTHROPIC_AUTH_TOKEN;
  if (api_key) {
    result.ANTHROPIC_API_KEY = api_key;
  } else {
    // Opening and making artifacts, claude.ai's pages, takes a subscription. Claude Code
    // leaves it out for programs that run it, unless they ask.
    result.CLAUDE_CODE_ARTIFACT = '1';
    // Nobody may be at this computer to see a page open, and only meh starts turns.
    result.CLAUDE_CODE_ARTIFACT_AUTO_OPEN = '0';
    result.CLAUDE_CODE_ARTIFACT_COMMENTS_AUTOREACT = '0';
  }
  if (config_dir) result.CLAUDE_CONFIG_DIR = config_dir;
  // The first time, a project's server may have to be downloaded.
  result.MCP_TIMEOUT ??= '120000';
  return result;
}

function open(params) {
  const inbox = new Inbox();
  const claude = query({
    prompt: inbox,
    options: {
      cwd: params.folder,
      env: environment(params),
      model: params.model ?? undefined,
      effort: params.effort ?? undefined,
      resume: params.resume ?? undefined,
      sessionId: params.session ?? undefined,
      settingSources: ['user', 'project', 'local'],
      systemPrompt: {
        type: 'preset',
        preset: 'claude_code',
        append: params.instructions ?? undefined,
      },
      permissionMode: 'bypassPermissions',
      allowDangerouslySkipPermissions: true,
      // meh has its own way to ask you things, and makes the worktrees.
      disallowedTools: ['AskUserQuestion', 'EnterPlanMode', 'ExitPlanMode', 'EnterWorktree'],
      includePartialMessages: true,
      mcpServers: params.tools
        ? { ...servers(params), meh: mehTools(params.thread, params.tools) }
        : {},
      hooks: params.tools ? steering(params.thread) : {},
      stderr: (text) => process.stderr.write(text),
    },
  });
  return { inbox, claude };
}

/** Only the parts of a live message that apps draw. */
function worthSending(message) {
  if (message.type !== 'stream_event') return true;
  const { type, delta, content_block: block } = message.event;
  if (type === 'content_block_start') return block.type.endsWith('thinking');
  return type === 'message_start' || (type === 'content_block_delta' && delta.type === 'text_delta');
}

async function pump(thread, session) {
  let error = null;
  try {
    for await (const message of session.claude) {
      if (worthSending(message)) notify('message', { thread, message });
    }
  } catch (cause) {
    error = cause.message;
  }
  if (threads.get(thread) === session) threads.delete(thread);
  notify('closed', { thread, error });
}

const find = (thread) => {
  const session = threads.get(thread);
  if (!session) throw new Error('that thread is not running');
  return session;
};

/** Ask Claude something without starting a conversation. */
async function inspect(params, read) {
  const { inbox, claude } = open({ ...params, folder: params.folder ?? process.cwd() });
  try {
    return await read(claude);
  } finally {
    inbox.close();
    claude.close();
  }
}

const methods = {
  async start(params) {
    if (threads.has(params.thread)) throw new Error('that thread is already running');
    const session = open(params);
    session.choice = { model: params.model, effort: params.effort };
    threads.set(params.thread, session);
    pump(params.thread, session);
    return {};
  },

  async send({ thread, content, model, effort }) {
    const session = find(thread);
    if (model !== session.choice.model) await session.claude.setModel(model ?? undefined);
    if (effort !== session.choice.effort) {
      await session.claude.applyFlagSettings({ effortLevel: effort ?? null });
    }
    session.choice = { model, effort };
    session.inbox.push({
      type: 'user',
      message: { role: 'user', content },
      parent_tool_use_id: null,
    });
    return {};
  },

  /** Something new for the turn that's running. Claude takes it in after its tool calls. */
  async steer({ thread, content }) {
    find(thread).inbox.push({
      type: 'user',
      message: { role: 'user', content },
      parent_tool_use_id: null,
      priority: 'next',
    });
    return {};
  },

  async interrupt({ thread }) {
    await find(thread).claude.interrupt();
    return {};
  },

  async stop({ thread }) {
    const session = find(thread);
    session.inbox.close();
    session.claude.close();
    return {};
  },

  /** One short answer from a small model, with no tools and nothing kept. */
  async ask({ system, prompt, ...sign_in }) {
    const claude = query({
      prompt,
      options: {
        env: environment(sign_in),
        model: 'haiku',
        systemPrompt: system,
        tools: [],
        mcpServers: {},
        settingSources: [],
        maxTurns: 1,
        persistSession: false,
        stderr: (text) => process.stderr.write(text),
      },
    });
    for await (const message of claude) {
      if (message.type !== 'result') continue;
      if (message.subtype !== 'success' || message.is_error) {
        throw new Error(message.result ?? message.errors?.join(' ') ?? message.subtype);
      }
      return message.result;
    }
    throw new Error('Claude stopped without answering');
  },

  /** Who is signed in, and which models they can use. Spends nothing. */
  async inspect(params) {
    return inspect(params, async (claude) => ({
      account: await claude.accountInfo(),
      models: await claude.supportedModels(),
    }));
  },
};

// --- Main loop ---------------------------------------------------------------

createInterface({ input: process.stdin })
  .on('line', async (line) => {
    const { id, method, params, result, error } = JSON.parse(line);
    if (!method) {
      const call = waiting.get(id);
      waiting.delete(id);
      if (error) call?.reject(new Error(error.message));
      else call?.resolve(result);
      return;
    }
    try {
      if (!Object.hasOwn(methods, method)) throw new Error(`no such method: ${method}`);
      send({ id, result: await methods[method](params) });
    } catch (cause) {
      send({ id, error: { message: cause.message } });
    }
  })
  // mehd went away, so nothing is left to work for.
  .on('close', () => {
    for (const { claude } of threads.values()) claude.close();
    process.exit(0);
  });
