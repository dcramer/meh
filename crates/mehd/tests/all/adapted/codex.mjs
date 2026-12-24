import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdirSync, readdirSync, renameSync, rmSync, symlinkSync } from 'node:fs';
import { createConnection, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { createInterface } from 'node:readline';

const [, SELF, HOOK, SOCKET] = process.argv;
if (HOOK === '--between-steps') {
  await new Promise((done) => createConnection(SOCKET).on('close', done).on('error', done).resume());
  process.exit(0);
}

const REFUSED = -1;
const NOT_SIGNED_IN = 1;
const GONE = 2;
const NEVER = 3;
const UNSURE = 5;
const BAD_PARAMS = -32602;
const PAGE = 10;
const A_WEEK = 7 * 24 * 60 * 60;
const TRY_AGAIN_MS = 15 * 60 * 1000;
const KEY = 'MEH_WORD';
const refuse = (code, message) => {
  throw Object.assign(new Error(message), { code });
};

class Peer {
  #to;
  #waits = new Map();
  #asked = 0;

  constructor(from, to, { notified, requested }) {
    this.#to = to;
    createInterface({ input: from }).on('line', (line) => {
      const { id, method, params, result, error } = JSON.parse(line);
      if (method && id === undefined) return notified(method, params);
      if (method) return this.#answers(id, () => requested(method, params));
      const wait = this.#waits.get(id);
      this.#waits.delete(id);
      return error ? wait?.fails(Object.assign(new Error(error.message), { its: error.code })) : wait?.done(result);
    });
  }

  async #answers(id, answer) {
    try {
      this.#write({ id, result: (await answer()) ?? {} });
    } catch ({ code = REFUSED, message }) {
      this.#write({ id, error: { code, message } });
    }
  }

  #write(message) {
    this.#to.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
  }

  say(method, params) {
    this.#write({ method, ...(params ? { params } : {}) });
  }

  ask(method, params) {
    const id = `q${++this.#asked}`;
    return new Promise((done, fails) => {
      this.#waits.set(id, { done, fails });
      this.#write({ id, method, params });
    });
  }
}

const APPROVES = {
  'item/commandExecution/requestApproval': { decision: 'accept' },
  'item/fileChange/requestApproval': { decision: 'accept' },
  'mcpServer/elicitation/request': { action: 'decline', content: null, _meta: null },
};

const paysWith = ({ provider }) => {
  if (!provider) return [];
  const its = [`name=${JSON.stringify(provider.name)}`, `base_url=${JSON.stringify(provider.apis.responses)}`];
  const all = [...its, 'wire_api="responses"', 'requires_openai_auth=false', 'supports_websockets=false', `env_key="${KEY}"`];
  return ['model_provider="its_provider"', `model_providers.its_provider={${all.join(',')}}`];
};

const signsInFrom = ({ pays, keeps_in }) => {
  const folder = pays?.signed_in?.folder;
  if (!folder) return;
  const [own, made] = ['auth.json', `auth-${randomUUID()}`].map((name) => join(keeps_in, name));
  symlinkSync(join(folder, 'auth.json'), made);
  renameSync(made, own);
};

const startCodex = async (at, { folder, settings = [], hears = () => {}, ends = () => {} }) => {
  mkdirSync(at.keeps_in, { recursive: true });
  signsInFrom(at);
  const all = ['features.plugins=false', 'features.shell_snapshot=false', 'cli_auth_credentials_store="file"', ...paysWith(at), ...settings].flatMap((setting) => ['-c', setting]);
  const { OPENAI_API_KEY, CODEX_API_KEY, ...env } = process.env;
  const codex = spawn(at.program, ['app-server', ...all], {
    cwd: folder,
    env: { ...env, CODEX_HOME: at.keeps_in, ...(at.provider ? { [KEY]: at.provider.word } : {}) },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  codex.on('exit', ends);
  codex.on('error', ends);
  const requested = (method) => APPROVES[method] ?? refuse(-32601, `no ${method}`);
  const peer = new Peer(codex.stdout, codex.stdin, { notified: hears, requested });
  await peer.ask('initialize', { clientInfo: { name: 'meh', title: 'meh', version: '1' }, capabilities: { experimentalApi: true } });
  peer.say('initialized', {});
  const stop = () =>
    new Promise((done) => {
      if (codex.exitCode !== null || codex.signalCode !== null) return done();
      codex.once('exit', done);
      return codex.kill();
    });
  return { peer, stop };
};

const whoPays = async (peer) => {
  const { account } = await peer.ask('account/read', {});
  const isAPlan = account?.type === 'chatgpt';
  return isAPlan ? { signed_in: { email: account.email, plan: account.planType } } : null;
};

const HOUR = 60;
const windowOf = (minutes) => {
  if (minutes === 7 * 24 * HOUR) return 'week';
  return minutes % HOUR ? `${minutes}-minute` : `${minutes / HOUR}-hour`;
};
const limitsIn = ({ limitId, limitName, primary, secondary }) => {
  const known = [primary, secondary].filter((its) => its?.windowDurationMins);
  const of = limitId && limitId !== 'codex' ? { limit: limitId, name: limitName } : {};
  return known.map(({ usedPercent, windowDurationMins, resetsAt }) => ({
    ...of,
    window: windowOf(windowDurationMins),
    used_percent: usedPercent,
    resets_at_ms: resetsAt && resetsAt * 1000,
  }));
};
const pauseFor = (limits) => {
  const full = limits.filter((its) => its.used_percent >= 100 && its.resets_at_ms > Date.now());
  const last = full.sort((a, b) => b.resets_at_ms - a.resets_at_ms)[0];
  if (last) return { window: last.window, until_ms: last.resets_at_ms, auto_resume: true };
  return { until_ms: Date.now() + TRY_AGAIN_MS, auto_resume: true, tries_again: true };
};

const listed = ({ data }, what) => data.flatMap((place) => place[what] ?? []);
const input = (content) =>
  content.flatMap((block) => {
    const text = (its) => [{ type: 'text', text: its, text_elements: [] }];
    if (block.type === 'text') return text(block.text);
    if (block.type === 'image' && block.data.base64) return [{ type: 'image', url: `data:${block.mime};base64,${block.data.base64}` }];
    if (block.type === 'resource_link') return text(block.uri);
    if (block.type === 'resource' && block.data.text) return text(`${block.uri}:\n${block.data.text}`);
    return [];
  });
const tokens = ({ inputTokens, cachedInputTokens, outputTokens }) => ({ input: inputTokens - cachedInputTokens, output: outputTokens, cache_read: cachedInputTokens, cache_write: 0 });

const stepOf = (item, isOver) => {
  const status = ['failed', 'declined'].includes(item.status) ? 'failed' : isOver ? 'done' : 'running';
  const text = (its) => (its ? [{ type: 'text', text: its }] : []);
  const kinds = {
    commandExecution: () => ({ kind: 'run', subject: item.command, result: text(item.aggregatedOutput) }),
    fileChange: () => ({ kind: 'edit', subject: item.changes.map(({ path }) => path).join(', ') }),
    webSearch: () => ({ kind: 'search', subject: item.query }),
    mcpToolCall: () => ({
      kind: 'other',
      subject: `${item.server}.${item.tool}`,
      tool: `${item.server}.${item.tool}`,
      result: [...(item.result?.content ?? []).filter(({ type }) => type === 'text'), ...text(item.error?.message)],
    }),
  };
  const its = kinds[item.type]?.();
  return its && { id: item.id, status, ...its };
};

const meh = {};

class Session {
  #at;
  #codex;
  #thread;
  #turn = null;
  #inTurn = false;
  #given = null;
  #held = null;
  #limits = new Map();
  #since = 0;
  #hook = join(tmpdir(), `meh-${randomUUID().slice(0, 8)}.sock`);

  async start(at) {
    this.#at = at;
    createServer((socket) => this.#betweenSteps().finally(() => socket.end())).listen(this.#hook);
    const quoted = [process.execPath, SELF, '--between-steps', this.#hook].map((its) => `'${its.replaceAll("'", String.raw`'\''`)}'`);
    const command = JSON.stringify(quoted.join(' '));
    const settings = [`hooks.PostToolUse=[{matcher="*",hooks=[{type="command",command=${command},timeout=30}]}]`];
    this.#codex = await startCodex(at, { folder: at.folder, settings, hears: (...said) => this.#hears(...said), ends: () => this.#ends() });
    const { peer } = this.#codex;
    if (at.skills.length) await peer.ask('skills/extraRoots/set', { extraRoots: at.skills });
    const here = { cwds: [at.folder] };
    const [skills, hooks] = await Promise.all([peer.ask('skills/list', here), peer.ask('hooks/list', here)]);
    const theirs = listed(skills, 'skills').filter(({ scope, path }) => scope === 'user' && !at.skills.some((its) => path.startsWith(its)));
    const servers = at.servers.map(({ name, command: its, args, environment }) => [name, { command: its, args, env: environment, tool_timeout_sec: A_WEEK }]);
    const config = {
      mcp_servers: Object.fromEntries(servers),
      'skills.config': theirs.map(({ path }) => ({ path, enabled: false })),
      'hooks.state': Object.fromEntries(listed(hooks, 'hooks').map(({ key, currentHash, source }) => [key, source === 'sessionFlags' ? { trusted_hash: currentHash } : { enabled: false }])),
    };
    const asked = { cwd: at.folder, model: at.choice.model, approvalPolicy: 'never', sandbox: 'danger-full-access', config };
    const started = at.session ? peer.ask('thread/resume', { ...asked, threadId: at.session }) : peer.ask('thread/start', asked);
    const { thread } = await started.catch((error) => refuse(error.message.startsWith('no rollout found') ? GONE : REFUSED, error.message));
    this.#thread = thread.id;
    this.#rests();
    return { session: thread.id, can: { steer: true, says_when_blocked: true }, ...(at.pays ? { who: await whoPays(peer) } : {}) };
  }

  async who() {
    return { who: await whoPays(this.#codex.peer) };
  }

  async say({ message, content, choice }) {
    const { model, effort } = choice;
    const { turn } = await this.#gives(message, 'turn/start', { input: input(content), model, effort });
    this.#turn ??= turn.id;
  }

  steer({ message, content }) {
    if (!this.#inTurn || this.#held) refuse(REFUSED, 'Codex takes no message right now');
    this.#held = { message, content };
  }

  give_back({ message }) {
    if (this.#held?.message !== message) return { given_back: this.#given === message ? null : false };
    this.#held = null;
    return { given_back: true };
  }

  async stop() {
    if (!this.#turn) refuse(REFUSED, 'nothing is running');
    await this.#codex.peer.ask('turn/interrupt', { threadId: this.#thread, turnId: this.#turn });
  }

  stop_task() {
    refuse(REFUSED, 'nothing in the background');
  }

  answer() {
    refuse(REFUSED, 'Codex asked nothing');
  }

  async close() {
    rmSync(this.#hook, { force: true });
    await this.#codex?.stop();
  }

  async #gives(message, method, params) {
    this.#given = message;
    try {
      return await this.#codex.peer.ask(method, { ...params, threadId: this.#thread, clientUserMessageId: message });
    } catch (error) {
      this.#given = null;
      return refuse(error.its === BAD_PARAMS ? NEVER : error.its ? REFUSED : UNSURE, error.message);
    }
  }

  async #betweenSteps() {
    await meh.peer.ask('between_steps');
    const held = this.#held;
    if (!held) return;
    this.#held = null;
    const steered = this.#gives(held.message, 'turn/steer', { expectedTurnId: this.#turn, input: input(held.content) });
    await steered.catch(() => meh.peer.say('dropped', { message: held.message }));
  }

  #rests() {
    meh.peer.say('rests', { can: true, may_begin: false });
  }

  #ends() {
    if (this.#inTurn) meh.peer.say('cut_off', { error: 'Codex stopped unexpectedly' });
    process.exit(1);
  }

  #hears(method, params) {
    if (method === 'account/rateLimits/updated') return this.#left(params.rateLimits);
    if (params?.threadId !== this.#thread) return;
    const { item } = params;
    const does = {
      'turn/started': () => {
        [this.#turn, this.#inTurn, this.#since] = [params.turn.id, true, Date.now()];
        meh.peer.say('turn_began');
      },
      'item/started': () => {
        if (item.type === 'userMessage' && item.clientId === this.#given) this.#heard();
        if (item.type === 'reasoning') meh.peer.say('thinks');
        this.#steps(item, false);
      },
      'item/agentMessage/delta': () => meh.peer.say('writes', { reply: params.itemId, append: params.delta }),
      'item/completed': () => {
        if (item.type === 'agentMessage' && item.text) meh.peer.say('wrote', { reply: item.id, text: item.text });
        if (item.type === 'contextCompaction') meh.peer.say('compacted');
        this.#steps(item, true);
      },
      'thread/tokenUsage/updated': () => {
        const [began_ms, ended_ms] = [this.#since, Date.now()];
        this.#since = ended_ms;
        if (this.#inTurn) meh.peer.say('used', { usage: tokens(params.tokenUsage.last), began_ms, ended_ms });
      },
      error: () => params.willRetry && meh.peer.say('retries', { why: params.error.message }),
      'turn/completed': () => this.#over(params.turn),
    };
    does[method]?.();
  }

  #left(its) {
    this.#limits.set(its.limitId, limitsIn(its));
    if (this.#at.pays) meh.peer.say('limits', { limits: [...this.#limits.values()].flat() });
  }

  #heard() {
    meh.peer.say('heard', { message: this.#given, saved: false });
    this.#given = null;
  }

  #steps(item, isOver) {
    const step = stepOf(item, isOver);
    if (step) meh.peer.say('step', step);
  }

  #over({ status, error }) {
    for (const message of [this.#given, this.#held?.message].filter(Boolean)) meh.peer.say('dropped', { message });
    [this.#turn, this.#inTurn, this.#given, this.#held] = [null, false, null, null];
    const why = error?.codexErrorInfo;
    const isOut = this.#at.pays && why === 'usageLimitExceeded';
    if (isOut) meh.peer.say('paused', pauseFor([...this.#limits.values()].flat()));
    if (this.#at.pays && why === 'unauthorized') meh.peer.say('signed_out');
    const ends = { completed: { how: 'finished' }, interrupted: { how: 'stopped' } };
    const paused = isOut ? { how: 'stopped' } : null;
    meh.peer.say('turn_ended', paused ?? ends[status] ?? { how: 'failed', error: error?.message ?? 'Codex stopped without saying why' });
    this.#rests();
  }
}

class Probe {
  #at;
  #codex;
  #said = () => {};

  open(at) {
    this.#at = at;
  }

  async models() {
    const { provider } = this.#at;
    if (!provider) return { models: await this.#plans() };
    const its = provider.models.filter(({ apis }) => apis.includes('responses'));
    return { models: its.map(({ id, name, efforts }) => ({ id, name, efforts })) };
  }

  async #plans() {
    const { data } = await (await this.#peer()).ask('model/list', {});
    return data.map((its) => ({
      id: its.model,
      name: its.displayName,
      description: its.description,
      efforts: its.supportedReasoningEfforts.map(({ reasoningEffort }) => reasoningEffort),
      default_effort: its.defaultReasoningEffort,
      is_default: its.isDefault,
    }));
  }

  async who() {
    return { who: await whoPays(await this.#peer()) };
  }

  async limits() {
    const peer = await this.#peer();
    if (!(await whoPays(peer))) refuse(NOT_SIGNED_IN, 'Nobody is signed in to Codex');
    const { rateLimits, rateLimitsByLimitId } = await peer.ask('account/rateLimits/read');
    return { limits: Object.values(rateLimitsByLimitId ?? { rateLimits }).flatMap(limitsIn) };
  }

  async ask({ text, choice }) {
    const peer = await this.#peer();
    const { thread } = await peer.ask('thread/start', { cwd: tmpdir(), ephemeral: true, model: choice.model, approvalPolicy: 'never', sandbox: 'read-only' });
    const over = new Promise((done, fails) => {
      let said;
      this.#said = (method, params) => {
        if (params?.threadId !== thread.id) return;
        if (method === 'item/completed' && params.item.type === 'agentMessage') said = params.item.text;
        if (method === 'turn/completed') said ? done(said) : fails(new Error(params.turn.error?.message ?? "Codex didn't answer"));
      };
    });
    await peer.ask('turn/start', { threadId: thread.id, input: input([{ type: 'text', text }]), effort: choice.effort });
    return { text: await over };
  }

  async what_it_heard({ session, messages, last_known }) {
    const peer = await this.#peer();
    const found = new Set();
    let newest;
    let cursor = null;
    do {
      const asked = peer.ask('thread/turns/list', { threadId: session, limit: PAGE, cursor, itemsView: 'full' });
      const page = await asked.catch((error) => refuse(error.message.startsWith('thread not loaded') ? GONE : REFUSED, error.message));
      newest ??= page.data[0] ?? {};
      for (const { clientId } of page.data.flatMap(({ items }) => items)) found.add(clientId);
      cursor = page.nextCursor;
    } while (cursor && !found.has(last_known) && !messages.every((its) => found.has(its)));
    const heard = messages.filter((its) => found.has(its));
    const isWhole = ['completed', 'failed'].includes(newest.status) || newest.items?.at(-1)?.type === 'userMessage';
    return { messages: heard, knows_all: isWhole || heard.length === messages.length };
  }

  files({ session }) {
    const all = readdirSync(this.#at.keeps_in, { recursive: true, withFileTypes: true });
    const its = all.filter((entry) => entry.isFile() && entry.name.includes(session) && entry.name.startsWith('rollout-'));
    return { records: its.map((entry) => join(entry.parentPath, basename(entry.name))) };
  }

  async close() {
    await (await this.#codex)?.stop();
  }

  async #peer() {
    this.#codex ??= startCodex(this.#at, { folder: tmpdir(), hears: (...said) => this.#said(...said) });
    return (await this.#codex).peer;
  }
}

const its = new { session: Session, probe: Probe }[process.env.MEH_FOR]();
const closes = () => its.close().finally(() => process.exit(0));
const requested = (method, params) => (method === 'close' ? refuse(-32601, 'no') : its[method](params));
meh.peer = new Peer(process.stdin, process.stdout, { notified: () => {}, requested });
process.stdin.on('end', closes);
process.on('SIGTERM', closes);
