import { getSessionInfo, getSessionMessages, query } from '@anthropic-ai/claude-agent-sdk';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { CallToolRequestSchema, ListToolsRequestSchema } from '@modelcontextprotocol/sdk/types.js';
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { Worker, isMainThread, parentPort, workerData } from 'node:worker_threads';

const NOT_FOUND = -32002;
const NOT_RUNNING = -32001;

const runs = new Map();
const asks = new Map();
const aboutToStart = new Set();

const write = process.stdout.write.bind(process.stdout);
process.stdout.on('error', () => process.exit(0));
process.on('unhandledRejection', (cause) => console.error(cause));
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

function mehTools({ run, tools, instructions }) {
  const server = new Server({ name: 'meh', version: '1' }, { capabilities: { tools: {} }, instructions });
  server.setRequestHandler(ListToolsRequestSchema, async () => ({ tools }));
  server.setRequestHandler(CallToolRequestSchema, async ({ params }) => {
    try {
      return await request('tool', { run, name: params.name, arguments: params.arguments ?? {} });
    } catch (error) {
      return { content: [{ type: 'text', text: error.message }], isError: true };
    }
  });
  return { type: 'sdk', name: 'meh', instance: server };
}

function servers({ program, servers, env }) {
  const one = (name) => [name, { type: 'stdio', command: program, args: ['mcp', name], env }];
  return Object.fromEntries((servers ?? []).map(one));
}

function saysWhenAToolIsDone(run) {
  const say = async (input) => {
    if (!input.agent_id) await request('tool_done', { run }).catch(() => null);
    return {};
  };
  return {
    PostToolUse: [{ hooks: [say] }],
    PostToolUseFailure: [{ hooks: [say] }],
  };
}

function plannedOnDisk(folder) {
  try {
    const { tasks } = JSON.parse(readFileSync(join(folder, '.claude/scheduled_tasks.json'), 'utf8'));
    return (tasks ?? []).map((task) => ({ ...task, on_disk: true }));
  } catch {
    return [];
  }
}

function saysWhenItGoesOn({ run, folder }) {
  const say = async ({ session_crons: inMemory }) => {
    if (!inMemory) return {};
    const isOnlyOnDisk = ({ id }) => !inMemory.some((one) => one.id === id);
    const wake_ups = [...inMemory, ...plannedOnDisk(folder).filter(isOnlyOnDisk)];
    notify('wake_ups', { run, wake_ups });
    return {};
  };
  return { Stop: [{ hooks: [say] }] };
}

const SIGNS_IN = /^CLAUDE_CODE_(USE_|SKIP_\w+_AUTH$|OAUTH_|API_KEY_|CLIENT_)/;

function environment({ config_dir, settings_from, as_it_is, on_plan, api_key, provider, env }) {
  const result = { ...process.env };
  const inClaudeCode = 'CLAUDECODE' in result;
  for (const name of Object.keys(result)) {
    if (as_it_is && (!inClaudeCode || SIGNS_IN.test(name))) continue;
    if (name === 'CLAUDECODE' || name.startsWith('CLAUDE_CODE_')) delete result[name];
  }
  const own = variablesInSettings({ config_dir, settings_from });
  const isKept = ([name]) => as_it_is || KEPT_VARIABLES.includes(name);
  Object.assign(result, Object.fromEntries(Object.entries(own).filter(isKept)), env);
  delete result.CLAUDECODE;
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
  Object.assign(result, provider);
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

const addressOf = ({ env }) => env?.ANTHROPIC_BASE_URL ?? ANTHROPICS_OWN_ADDRESS;

const keepsToOneAccount = ({ as_it_is, on_plan }) => !as_it_is || on_plan;

function paying(params) {
  const { as_it_is, api_key, provider } = params;
  const env = Object.fromEntries(OTHER_WAYS_TO_PAY.map((name) => [name, '']));
  env.ANTHROPIC_BASE_URL = addressOf(params);
  if (!as_it_is) env.CLAUDE_CODE_OAUTH_TOKEN = '';
  if (api_key) env.ANTHROPIC_API_KEY = api_key;
  return { ...env, ...provider };
}

const PROXIES = ['HTTPS_PROXY', 'HTTP_PROXY', 'ALL_PROXY'];
const CERTIFICATE_CHECKS = 'NODE_TLS_REJECT_UNAUTHORIZED';
const HEADERS = 'ANTHROPIC_CUSTOM_HEADERS';
const PAYS_IN_A_HEADER = ['x-api-key', 'authorization'];

const KEPT_VARIABLES = [
  'NODE_EXTRA_CA_CERTS',
  'CLAUDE_CODE_CLIENT_CERT',
  'CLAUDE_CODE_CLIENT_KEY',
  'CLAUDE_CODE_CLIENT_KEY_PASSPHRASE',
  'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC',
  'DISABLE_ERROR_REPORTING',
  'DISABLE_TELEMETRY',
  'DO_NOT_TRACK',
];
const KEPT_SETTINGS = ['autoMemoryEnabled', 'cleanupPeriodDays', 'proxyAuthHelper'];
const NEVER = { cleanupPeriodDays: 36500 };
const THINKS_IN_NOTES = { showThinkingSummaries: false };
const HOW_ITS_SET_UP = ['apiKeyHelper', 'awsAuthRefresh', 'awsCredentialExport', 'gcpAuthRefresh', 'modelOverrides'];
const ONLY_COUNT_IN_ITS_OWN_FILE = ['customHeadersHelper', 'forceLoginGatewayUrl'];

function settingsIn(file) {
  try {
    return JSON.parse(readFileSync(file, 'utf8').replace(/^\uFEFF/, '')) ?? {};
  } catch {
    return {};
  }
}

const usualFolder = () => join(homedir(), '.claude');
const folderOfThePerson = ({ settings_from, config_dir }) =>
  settings_from || config_dir || process.env.CLAUDE_CONFIG_DIR || usualFolder();

const isInMehsFolder = ({ as_it_is, config_dir }) => !as_it_is && !!config_dir;

const settingsOfThePerson = (params) => settingsIn(join(folderOfThePerson(params), 'settings.json'));

function variablesInSettings(params) {
  const folder = folderOfThePerson(params);
  const isTheUsual = folder === usualFolder() && process.env.CLAUDE_CONFIG_DIR !== folder;
  const besides = settingsIn(join(isTheUsual ? homedir() : folder, '.claude.json'));
  return { ...besides.env, ...settingsOfThePerson(params).env };
}

function sourcesOfSettings(params) {
  const own = params.as_it_is ? settingsOfThePerson(params) : {};
  const needsItsFile = ONLY_COUNT_IN_ITS_OWN_FILE.some((name) => own[name]);
  return [...(needsItsFile ? ['user'] : []), 'project', 'local'];
}

const INSTRUCTIONS_OF_THE_PERSON = ['CLAUDE.md', 'AGENTS.md', 'rules/**'];
const INSTRUCTIONS_IN_A_FOLDER = [
  'CLAUDE.md',
  'CLAUDE.local.md',
  'AGENTS.md',
  'AGENTS.local.md',
  ...INSTRUCTIONS_OF_THE_PERSON.map((file) => join('.claude', file)),
];
const MEANS_MORE_IN_A_PATTERN = /[!"$()*+,?@[\\\]^{|}]/g;

function withoutItsLinks(folder) {
  try {
    return realpathSync(folder);
  } catch {
    return folder;
  }
}

function foldersAbove(folder) {
  const above = dirname(folder);
  return above === folder ? [] : [above, ...foldersAbove(above)];
}

function instructionsOutside(params) {
  const { folder } = params;
  const patternsIn = (at, files) => files.map((file) => join(at.replace(MEANS_MORE_IN_A_PATTERN, '?'), file));
  const above = [folder, withoutItsLinks(folder)].flatMap(foldersAbove);
  const isRead = sourcesOfSettings(params).includes('user');
  const theirs = isRead ? [folderOfThePerson(params)] : [];
  return [...new Set([
    ...above.flatMap((at) => patternsIn(at, INSTRUCTIONS_IN_A_FOLDER)),
    ...[...theirs, ...theirs.map(withoutItsLinks)].flatMap((at) => patternsIn(at, INSTRUCTIONS_OF_THE_PERSON)),
  ])];
}

function keptFromThePerson(params) {
  const own = settingsOfThePerson(params);
  const names = [
    ...KEPT_SETTINGS,
    ...(params.as_it_is ? ['autoMemoryDirectory'] : []),
    ...(keepsToOneAccount(params) ? [] : HOW_ITS_SET_UP),
  ];
  const kept = Object.fromEntries(names.filter((name) => name in own).map((name) => [name, own[name]]));
  const { deny } = own.permissions ?? {};
  return deny?.length ? { ...kept, permissions: { deny } } : kept;
}

const inBothSpellings = (name) => [name, name.toLowerCase()];

function proxiesInTheEnvironment() {
  const names = PROXIES.flatMap(inBothSpellings).filter((name) => process.env[name]);
  const withItsScheme = (proxy) => (proxy.includes('://') ? proxy : `http://${proxy}`);
  return Object.fromEntries(names.map((name) => [name, withItsScheme(process.env[name])]));
}

function variablesOfThePerson(params) {
  return { ...process.env, ...proxiesInTheEnvironment(), ...variablesInSettings(params) };
}

const linesOf = (headers) => String(headers ?? '').split('\n').filter((line) => line.trim());

function headersBeside(mehs, own) {
  const nameIn = (line) => line.split(':')[0].trim().toLowerCase();
  const taken = [...PAYS_IN_A_HEADER, ...linesOf(mehs).map(nameIn)];
  return [...linesOf(own).filter((line) => !taken.includes(nameIn(line))), ...linesOf(mehs)].join('\n');
}

function connectionOfThePerson(params) {
  const own = variablesOfThePerson(params);
  const sameInBothSpellings = (name) => {
    const [upper, lower] = inBothSpellings(name);
    return [[upper, own[upper] ?? own[lower] ?? ''], [lower, own[lower] ?? own[upper] ?? '']];
  };
  const proxies = Object.fromEntries(PROXIES.flatMap(sameInBothSpellings));
  const hasExceptions = inBothSpellings('NO_PROXY').some((name) => own[name]);
  const wouldCatchLocalhostInCurl = !hasExceptions && !own.http_proxy;
  if (wouldCatchLocalhostInCurl) proxies.http_proxy = '';
  return {
    ...proxies,
    ...(hasExceptions && Object.fromEntries(sameInBothSpellings('NO_PROXY'))),
    [CERTIFICATE_CHECKS]: own[CERTIFICATE_CHECKS] ?? '',
    [HEADERS]: headersBeside(params.provider?.[HEADERS], own[HEADERS]),
  };
}

function settingsOver(params) {
  const claudeMdExcludes = instructionsOutside(params);
  const deletes = isInMehsFolder(params) ? NEVER : {};
  const own = { ...keptFromThePerson(params), ...deletes, claudeMdExcludes };
  if (!keepsToOneAccount(params)) return own;
  return { ...own, ...THINKS_IN_NOTES, apiKeyHelper: '', env: { ...paying(params), ...connectionOfThePerson(params) } };
}

const MAY_SET = new Set([
  'additionalDirectories',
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
  'plugins',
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
const SAYS_WHAT_IT_READS = { 'replay-user-messages': null };

function claudeCode({ prompt, options }) {
  const unlisted = Object.keys(options).filter((name) => !MAY_SET.has(name));
  if (unlisted.length) throw new Error(`meh may not set ${unlisted} in Claude Code. docs/terms.md says why`);
  return query({ prompt, options: { ...options, systemPrompt: ITS_OWN_PROMPT, extraArgs: SAYS_WHAT_IT_READS } });
}

const hasSkillsOfTheProject = (path) => existsSync(join(path, '.claude/skills'));

function open(params) {
  const inbox = new Inbox();
  const packs = Map.groupBy(params.skills ?? [], hasSkillsOfTheProject);
  const permissionMode = params.permission_mode ?? 'bypassPermissions';
  const bypass = permissionMode === 'bypassPermissions';
  const claude = claudeCode({
    prompt: inbox,
    options: {
      pathToClaudeCodeExecutable: params.claude_code,
      mcpServersDelivery: 'initialize',
      cwd: params.folder,
      env: environment(params),
      settings: settingsOver(params),
      settingsDelivery: 'initialize',
      model: params.model ?? undefined,
      effort: params.effort ?? undefined,
      resume: params.resume ?? undefined,
      sessionId: params.session ?? undefined,
      title: params.title ?? undefined,
      settingSources: sourcesOfSettings(params),
      strictMcpConfig: true,
      additionalDirectories: packs.get(true) ?? [],
      plugins: (packs.get(false) ?? []).map((path) => ({ type: 'local', path, skipMcpDiscovery: true })),
      permissionMode,
      ...(bypass ? { allowDangerouslySkipPermissions: true } : {}),
      disallowedTools: ['AskUserQuestion', 'EnterPlanMode', 'ExitPlanMode', 'EnterWorktree'],
      includePartialMessages: true,
      mcpServers: params.tools
        ? { ...servers(params), meh: mehTools(params) }
        : {},
      hooks: params.tools ? { ...saysWhenAToolIsDone(params.run), ...saysWhenItGoesOn(params) } : {},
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

const READS_WITHIN_MS = 30_000;
const MOST_MEMORY = { maxOldGenerationSizeMb: 512 };

async function readWhatItHeard({ session, handovers, last_known }) {
  const said = await getSessionMessages(session, { includeSystemMessages: true });
  if (!said.length && !(await getSessionInfo(session))) return { has: null };
  const known = new Set(said.map(({ uuid }) => uuid));
  const wasCompacted = said[0]?.type === 'system';
  return {
    has: handovers.filter((handover) => known.has(handover)),
    would_show_the_rest: !wasCompacted || known.has(last_known),
  };
}

function apartFromTheRest({ config_dir, ...asked }) {
  const env = { ...process.env, ...(config_dir && { CLAUDE_CONFIG_DIR: config_dir }) };
  const reader = new Worker(fileURLToPath(import.meta.url), { workerData: asked, env, resourceLimits: MOST_MEMORY });
  const timer = setTimeout(() => reader.terminate(), READS_WITHIN_MS);
  const read = new Promise((resolve, reject) => {
    reader.once('message', ({ found, error }) => (error ? reject(new Error(error)) : resolve(found)));
    reader.once('error', reject);
    reader.once('exit', () => reject(new Error("Claude Code's session couldn't be read in time")));
  });
  return read.finally(() => {
    clearTimeout(timer);
    return reader.terminate();
  });
}

let reading = Promise.resolve();

function oneAtATime(read) {
  const next = reading.then(read);
  reading = next.catch(() => null);
  return next;
}

const LOOKS_AFTER_MS = [...Array(10).fill(500), 1000, 2000, 4000, 8000, 16_000, 30_000];
const TURNS_IT_LOOKS_IN = 3;

function looksForItsTitle(params) {
  const { run, folder, session, resume } = params;
  const { CLAUDE_CONFIG_DIR: account } = environment(params);
  let turnsLeft = params.title ? 0 : TURNS_IT_LOOKS_IN;
  return async () => {
    if (!turnsLeft) return;
    turnsLeft -= 1;
    const turn = turnsLeft;
    const isOver = () => turn !== turnsLeft || !runs.has(run);
    for (const wait of LOOKS_AFTER_MS) {
      await new Promise((resolve) => setTimeout(resolve, wait));
      if (isOver()) return;
      const info = await fromFolder(account, () => getSessionInfo(session ?? resume, { dir: folder })).catch(() => null);
      if (isOver()) return;
      if (info?.customTitle) {
        turnsLeft = 0;
        notify('title', { run, title: info.customTitle });
        return;
      }
    }
  };
}

const hasSomething = ({ content_block: block, delta }) =>
  Boolean(block?.name || delta?.text || delta?.thinking || delta?.partial_json);

function choosy() {
  let hasBegun = false;
  let thinking = null;
  return (message) => {
    if (message.type !== 'stream_event') return true;
    if (message.parent_tool_use_id) return false;
    const { event } = message;
    const { type, delta, content_block: block, index } = event;
    if (type === 'message_start') {
      hasBegun = false;
      thinking = null;
    }
    if (type === 'content_block_start' && block?.type.endsWith('thinking')) {
      thinking = index ?? null;
    }
    const isThinkingStop = type === 'content_block_stop' && thinking !== null && index === thinking;
    if (isThinkingStop) thinking = null;
    const isFirst = !hasBegun && hasSomething(event);
    hasBegun ||= isFirst;
    if (isFirst || type === 'message_start' || type === 'message_delta' || isThinkingStop) return true;
    return (
      block?.type.endsWith('thinking') ||
      delta?.type === 'text_delta' ||
      (delta?.type === 'thinking_delta' && Boolean(delta.thinking))
    );
  };
}

const withoutWhatItRead = ({ type, uuid, isReplay }) => ({ type, uuid, isReplay });

function keepsWhatRuns({ runsNow }, { type, parent_tool_use_id: inASubagent, message }) {
  if (type === 'result') runsNow.clear();
  if (inASubagent || !Array.isArray(message?.content)) return;
  for (const block of message.content) {
    if (block.type === 'tool_use') runsNow.add(block.id);
    else if (block.type === 'tool_result') runsNow.delete(block.tool_use_id);
  }
}

async function pump(params, session) {
  const { run } = params;
  const isWorthSending = choosy();
  let error = null;
  try {
    for await (const message of session.claude) {
      keepsWhatRuns(session, message);
      if (message.type === 'result') notify('on_disk', { run, wake_ups: plannedOnDisk(params.folder) });
      if (message.isReplay) notify('message', { run, message: withoutWhatItRead(message) });
      else if (isWorthSending(message)) notify('message', { run, message });
    }
  } catch (cause) {
    error = cause.message;
  }
  await session.claude.return();
  runs.delete(run);
  notify('closed', { run, error });
}

const notRunning = () => Object.assign(new Error('that thread is not running'), { code: NOT_RUNNING });

const find = (run) => {
  const session = runs.get(run);
  if (!session) throw notRunning();
  return session;
};

function wayItPays(account) {
  const text = (key, usual) =>
    typeof account?.[key] === 'string' && account[key] !== 'none' && account[key] !== usual ? account[key] : null;
  const key = text('apiKeySource', 'none');
  return text('apiProvider', 'firstParty') ?? (key === 'ANTHROPIC_API_KEY' ? key : null) ?? text('tokenSource', 'claude.ai') ?? key;
}

function assistantText(message) {
  if (message?.type !== 'assistant' || !Array.isArray(message.message?.content)) return '';
  return message.message.content
    .filter((block) => block?.type === 'text' && typeof block.text === 'string')
    .map((block) => block.text)
    .join('');
}

async function askOnce(params) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-claude-ask-'));
  let session = null;
  try {
    session = open({ ...params, folder, permission_mode: 'dontAsk' });
    if (params.ask_id !== undefined) asks.set(params.ask_id, session);
    const { inbox, claude } = session;
    if (keepsToOneAccount(params)) {
      const account = await claude.accountInfo();
      const isPlan = typeof account?.subscriptionType === 'string';
      const way = isPlan ? null : wayItPays(account);
      if (way && way !== (params.expected_pay ?? '')) return { paid_by: way };
    }
    inbox.push({
      type: 'user',
      message: { role: 'user', content: [{ type: 'text', text: params.prompt }] },
      parent_tool_use_id: null,
    });
    let text = '';
    for await (const message of claude) {
      const chunk = assistantText(message);
      if (chunk) text = text ? `${text}\n${chunk}` : chunk;
      if (message.type === 'result') {
        if (message.is_error) {
          const why = Array.isArray(message.errors) && message.errors.length ? message.errors.join('; ') : message.result;
          throw new Error(why || 'Claude Code refused');
        }
        const said = typeof message.result === 'string' && message.result.trim() ? message.result : text;
        return { text: said.trim() };
      }
    }
    if (text.trim()) return { text: text.trim() };
    throw new Error("Claude Code didn't answer");
  } finally {
    if (params.ask_id !== undefined) asks.delete(params.ask_id);
    session?.inbox.close();
    session?.claude.close();
    rmSync(folder, { recursive: true, force: true });
  }
}

async function inspect(params, read) {
  const { inbox, claude } = open({ folder: import.meta.dirname, ...params });
  try {
    return await read(claude);
  } finally {
    inbox.close();
    claude.close();
  }
}

async function stop(session) {
  session.inbox.close();
  session.claude.close();
  await session.over;
}

async function choose(session, { model, effort }) {
  if (model !== session.choice.model) {
    await session.claude.setModel(model ?? undefined);
    session.choice.model = model;
  }
  if (effort !== session.choice.effort) {
    await session.claude.applyFlagSettings({ effortLevel: effort ?? null });
    session.choice.effort = effort;
  }
}

async function itsSkills(claude) {
  const all = await claude.supportedCommands();
  const skills = all.filter(({ builtin }) => !builtin);
  return { skills: skills.map(({ name, description }) => ({ name, about: description })) };
}

const methods = {
  async start(params) {
    const { run, thread } = params;
    aboutToStart.add(run);
    await Promise.all([...runs.values()].filter((other) => other.thread === thread).map(stop));
    if (!aboutToStart.delete(run)) throw notRunning();
    const session = open(params);
    session.thread = thread;
    session.runsNow = new Set();
    session.choice = { model: params.model, effort: params.effort };
    session.lookForItsTitle = looksForItsTitle(params);
    runs.set(run, session);
    try {
      const account = await session.claude.accountInfo();
      session.over = pump(params, session);
      return { account: keepsToOneAccount(params) ? account : null };
    } catch (cause) {
      runs.delete(run);
      session.claude.close();
      if (cause.startupFailureReason === 'resume_target_not_found') cause.code = NOT_FOUND;
      throw cause;
    }
  },

  what_it_heard: (params) => oneAtATime(() => apartFromTheRest(params)),

  async send({ run, handover, content, model, effort }) {
    const session = find(run);
    try {
      await choose(session, { model, effort });
    } catch (cause) {
      await new Promise(setImmediate);
      if (runs.get(run) !== session) throw notRunning();
      throw cause;
    }
    find(run);
    session.inbox.push({
      type: 'user',
      message: { role: 'user', content },
      parent_tool_use_id: null,
      uuid: handover,
    });
    session.lookForItsTitle();
    return {};
  },

  async steer({ run, handover, content }) {
    find(run).inbox.push({
      type: 'user',
      message: { role: 'user', content },
      parent_tool_use_id: null,
      uuid: handover,
      priority: 'next',
    });
    return {};
  },

  async give_back({ run, handover }) {
    return { is_back: await find(run).claude.cancelAsyncMessage(handover) };
  },

  async move_to_background({ run }) {
    const { claude, runsNow } = find(run);
    const all = [...runsNow].map((id) => claude.backgroundTasks(id).catch(() => false));
    const moved = await Promise.all(all);
    return { has_moved: moved.length > 0 && moved.every(Boolean) };
  },

  async interrupt({ run }) {
    await find(run).claude.interrupt();
    return {};
  },

  async stop_task({ run, task }) {
    await find(run).claude.stopTask(task);
    return {};
  },

  async stop({ run }) {
    if (aboutToStart.delete(run)) return {};
    await stop(find(run));
    return {};
  },

  async skills({ run }) {
    return itsSkills(find(run).claude);
  },

  async inspect(params) {
    return inspect(params, async (claude) => ({
      account: await claude.accountInfo(),
      models: await claude.supportedModels(),
    }));
  },

  async ask(params) {
    return askOnce(params);
  },

  cancel_ask({ ask_id }) {
    const session = asks.get(ask_id);
    if (session) {
      asks.delete(ask_id);
      session.inbox.close();
      session.claude.close();
    }
    return {};
  },
};

function listen() {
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
      for (const { claude } of runs.values()) claude.close();
      process.exit(0);
    });
}

if (isMainThread) listen();
else {
  const read = readWhatItHeard(workerData);
  parentPort.postMessage(await read.then((found) => ({ found }), ({ message }) => ({ error: message })));
}
