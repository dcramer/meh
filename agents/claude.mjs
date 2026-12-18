import { getSessionInfo, query } from '@anthropic-ai/claude-agent-sdk';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { CallToolRequestSchema, ListToolsRequestSchema } from '@modelcontextprotocol/sdk/types.js';
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

const NOT_FOUND = -32002;

const threads = new Map();

const write = process.stdout.write.bind(process.stdout);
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

function mehTools({ thread, tools, instructions }) {
  const server = new Server({ name: 'meh', version: '1' }, { capabilities: { tools: {} }, instructions });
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

function servers({ claude, program, servers, env }) {
  const inherited = claude.takes_servers_on_stdin ? { env } : {};
  const one = (name) => [name, { type: 'stdio', command: program, args: ['mcp', name], ...inherited }];
  return Object.fromEntries((servers ?? []).map(one));
}

function saysWhenAToolIsDone(thread) {
  const say = async (input) => {
    if (!input.agent_id) await request('tool_done', { thread }).catch(() => null);
    return {};
  };
  return {
    PostToolUse: [{ hooks: [say] }],
    PostToolUseFailure: [{ hooks: [say] }],
  };
}

const SIGNS_IN = /^CLAUDE_CODE_(USE_|SKIP_\w+_AUTH$|OAUTH_|API_KEY_|CLIENT_)/;

function environment({ claude, config_dir, as_it_is, on_plan, api_key, env }) {
  const result = { ...process.env, ...env };
  const inClaudeCode = 'CLAUDECODE' in result;
  for (const name of Object.keys(result)) {
    if (as_it_is && (!inClaudeCode || SIGNS_IN.test(name))) continue;
    if (name === 'CLAUDECODE' || name.startsWith('CLAUDE_CODE_')) delete result[name];
  }
  if (!as_it_is) {
    delete result.ANTHROPIC_API_KEY;
    delete result.ANTHROPIC_AUTH_TOKEN;
  }
  if (keepsToOneAccount({ as_it_is, on_plan })) {
    delete result.ANTHROPIC_BASE_URL;
    delete result.ANTHROPIC_UNIX_SOCKET;
  }
  if (api_key) {
    result.ANTHROPIC_API_KEY = api_key;
  }
  if (config_dir) result.CLAUDE_CONFIG_DIR = config_dir;
  result.MCP_TIMEOUT ??= '120000';
  result.DISABLE_AUTOUPDATER = '1';
  return result;
}

const OTHER_WAYS_TO_PAY = [
  'ANTHROPIC_API_KEY',
  'ANTHROPIC_AUTH_TOKEN',
  'ANTHROPIC_PROFILE',
  'ANTHROPIC_FEDERATION_RULE_ID',
  'CLAUDE_CODE_USE_BEDROCK',
  'CLAUDE_CODE_USE_VERTEX',
  'CLAUDE_CODE_USE_FOUNDRY',
  'CLAUDE_CODE_USE_ANTHROPIC_AWS',
  'CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD',
  'CLAUDE_CODE_USE_MANTLE',
  'CLAUDE_CODE_USE_GATEWAY',
];

const ANTHROPICS_OWN_ADDRESS = 'https://api.anthropic.com';

const keepsToOneAccount = ({ as_it_is, on_plan }) => !as_it_is || on_plan;

function paying(params) {
  const { claude, as_it_is, api_key } = params;
  const settingsDelivery = claude.takes_settings_on_stdin ? 'initialize' : 'argv';
  if (!keepsToOneAccount(params)) return { settingsDelivery };
  if (api_key && !claude.takes_settings_on_stdin) {
    return { env: { CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST: '1' }, settingsDelivery };
  }
  const env = Object.fromEntries(OTHER_WAYS_TO_PAY.map((name) => [name, '']));
  env.ANTHROPIC_BASE_URL = ANTHROPICS_OWN_ADDRESS;
  if (!as_it_is) env.CLAUDE_CODE_OAUTH_TOKEN = '';
  if (api_key) env.ANTHROPIC_API_KEY = api_key;
  return { settings: { apiKeyHelper: '', env }, settingsDelivery };
}

const PROXIES = ['HTTPS_PROXY', 'HTTP_PROXY', 'ALL_PROXY'];
const CERTIFICATE_CHECKS = 'NODE_TLS_REJECT_UNAUTHORIZED';

function variablesIn(file) {
  try {
    return JSON.parse(readFileSync(file, 'utf8').replace(/^\uFEFF/, ''))?.env;
  } catch {
    return null;
  }
}

const inBothSpellings = (name) => [name, name.toLowerCase()];

function proxiesInTheEnvironment() {
  const names = PROXIES.flatMap(inBothSpellings).filter((name) => process.env[name]);
  const withItsScheme = (proxy) => (proxy.includes('://') ? proxy : `http://${proxy}`);
  return Object.fromEntries(names.map((name) => [name, withItsScheme(process.env[name])]));
}

function variablesOfThePerson(config_dir) {
  const folder = config_dir || process.env.CLAUDE_CONFIG_DIR;
  return {
    ...process.env,
    ...proxiesInTheEnvironment(),
    ...variablesIn(join(folder || homedir(), '.claude.json')),
    ...variablesIn(join(folder || join(homedir(), '.claude'), 'settings.json')),
  };
}

function networkOfThePerson({ config_dir }) {
  const own = variablesOfThePerson(config_dir);
  const sameInBothSpellings = (name) => {
    const [upper, lower] = inBothSpellings(name);
    return [[upper, own[upper] ?? own[lower] ?? ''], [lower, own[lower] ?? own[upper] ?? '']];
  };
  const proxies = Object.fromEntries(PROXIES.flatMap(sameInBothSpellings));
  const hasExceptions = inBothSpellings('NO_PROXY').some((name) => own[name]);
  const wouldCatchLocalhostInCurl = !hasExceptions && !own.http_proxy;
  if (wouldCatchLocalhostInCurl) proxies.http_proxy = '';
  return {
    proxies,
    others: {
      ...(hasExceptions && Object.fromEntries(sameInBothSpellings('NO_PROXY'))),
      [CERTIFICATE_CHECKS]: own[CERTIFICATE_CHECKS] ?? '',
    },
  };
}

function payingInARepository(params) {
  const account = paying(params);
  const { proxies, others } = networkOfThePerson(params);
  const mayHoldAPassword = Object.values(proxies).some(Boolean);
  if (account.settings && (params.claude.takes_settings_on_stdin || !mayHoldAPassword)) {
    Object.assign(account.settings.env, proxies, others);
  }
  return account;
}

const MAY_SET = new Set([
  'allowDangerouslySkipPermissions',
  'cwd',
  'disallowedTools',
  'effort',
  'env',
  'hooks',
  'includePartialMessages',
  'mcpServers',
  'mcpServersDelivery',
  'model',
  'pathToClaudeCodeExecutable',
  'permissionMode',
  'resume',
  'sessionId',
  'settingSources',
  'settings',
  'settingsDelivery',
  'stderr',
  'strictMcpConfig',
  'title',
]);
const ITS_OWN_PROMPT = { type: 'preset', preset: 'claude_code' };

function claudeCode({ prompt, options }) {
  const unlisted = Object.keys(options).filter((name) => !MAY_SET.has(name));
  if (unlisted.length) throw new Error(`meh may not set ${unlisted} in Claude Code. docs/terms.md says why`);
  return query({ prompt, options: { ...options, systemPrompt: ITS_OWN_PROMPT } });
}

function open(params) {
  const { env, ...account } = payingInARepository(params);
  const inbox = new Inbox();
  const claude = claudeCode({
    prompt: inbox,
    options: {
      pathToClaudeCodeExecutable: params.claude.path,
      mcpServersDelivery: params.claude.takes_servers_on_stdin ? 'initialize' : 'argv',
      cwd: params.folder,
      env: { ...environment(params), ...env },
      ...account,
      model: params.model ?? undefined,
      effort: params.effort ?? undefined,
      resume: params.resume ?? undefined,
      sessionId: params.session ?? undefined,
      title: params.title ?? undefined,
      settingSources: ['user', 'project', 'local'],
      strictMcpConfig: true,
      permissionMode: 'bypassPermissions',
      allowDangerouslySkipPermissions: true,
      disallowedTools: ['AskUserQuestion', 'EnterPlanMode', 'ExitPlanMode', 'EnterWorktree'],
      includePartialMessages: true,
      mcpServers: params.tools
        ? { ...servers(params), meh: mehTools(params) }
        : {},
      hooks: params.tools ? saysWhenAToolIsDone(params.thread) : {},
      stderr: (text) => process.stderr.write(text),
    },
  });
  return { inbox, claude };
}

function fromFolder(folder, read) {
  const { CLAUDE_CONFIG_DIR: before } = process.env;
  const set = (value) => {
    if (value === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = value;
  };
  set(folder);
  try {
    return read();
  } finally {
    set(before);
  }
}

const LOOKS_AGAIN_MS = [1000, 3000, 10_000];

function looksForItsTitle(params) {
  const { thread, folder, session, resume } = params;
  const { CLAUDE_CONFIG_DIR: account } = environment(params);
  let found = Boolean(params.title);
  const look = async () => {
    const info = await fromFolder(account, () => getSessionInfo(session ?? resume, { dir: folder })).catch(() => null);
    if (found || !info?.customTitle) return;
    found = true;
    notify('title', { thread, title: info.customTitle });
  };
  return async ({ type }) => {
    if (found || !['assistant', 'user', 'result'].includes(type)) return;
    await look();
    if (type !== 'result') return;
    for (const wait of LOOKS_AGAIN_MS) {
      if (found) return;
      await new Promise((resolve) => setTimeout(resolve, wait));
      await look();
    }
  };
}

function worthSending(message) {
  if (message.type !== 'stream_event') return true;
  const { type, delta, content_block: block } = message.event;
  if (type === 'content_block_start') return block.type.endsWith('thinking');
  return type === 'message_start' || (type === 'content_block_delta' && delta.type === 'text_delta');
}

async function pump(params, session) {
  const { thread } = params;
  const lookForItsTitle = looksForItsTitle(params);
  let error = null;
  try {
    for await (const message of session.claude) {
      if (worthSending(message)) notify('message', { thread, message });
      lookForItsTitle(message);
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

async function inspect(params, read) {
  const { inbox, claude } = open({ ...params, folder: import.meta.dirname });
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
    try {
      const account = await session.claude.accountInfo();
      session.over = pump(params, session);
      return { account: keepsToOneAccount(params) ? account : null };
    } catch (cause) {
      threads.delete(params.thread);
      session.claude.close();
      if (cause.startupFailureReason === 'resume_target_not_found') cause.code = NOT_FOUND;
      throw cause;
    }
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

  async stop_task({ thread, task }) {
    await find(thread).claude.stopTask(task);
    return {};
  },

  async stop({ thread }) {
    const session = find(thread);
    session.inbox.close();
    session.claude.close();
    await session.over;
    return {};
  },

  async inspect(params) {
    return inspect(params, async (claude) => ({
      account: await claude.accountInfo(),
      models: await claude.supportedModels(),
    }));
  },
};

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
      send({ id, error: { code: cause.code, message: cause.message } });
    }
  })
  .on('close', () => {
    for (const { claude } of threads.values()) claude.close();
    process.exit(0);
  });
