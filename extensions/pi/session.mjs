import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { Refused, SESSION_GONE, later } from './rpc.mjs';
import { eachLine, writeLine } from './ndjson.mjs';
import { environmentFor, fileOf, providerIdOf, sessionsIn, settingsFor } from './settings.mjs';
import { stepOf } from './steps.mjs';
import { ThoughtLine } from './thinking_summary.mjs';

const ITS_PROJECTS = '.agents/skills';
const ITS_OWN_EFFORT = 'medium';
const CAN = { steer: true, steers_at_once: false, names_threads: false, says_when_blocked: false, runs_in_the_background: false };

const isCount = (value) => Number.isSafeInteger(value) && value >= 0;

export const normalizeUsage = (raw, { trustUnmarkedPositiveCost = false } = {}) => {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const read = (value, optional = false) => {
    if (value === undefined) return 0;
    if (value === null) return optional ? 0 : null;
    return isCount(value) ? value : null;
  };
  const input = read(raw.input);
  const output = read(raw.output);
  const cacheRead = read(raw.cacheRead, true);
  const cacheWrite = read(raw.cacheWrite, true);
  if (input === null || output === null || cacheRead === null || cacheWrite === null) return null;
  const sum = input + output + cacheRead + cacheWrite;
  if (!Number.isSafeInteger(sum)) return null;

  let cost_micros;
  const cost = raw.cost;
  if (cost && typeof cost === 'object' && !Array.isArray(cost)) {
    const { total, totalFromProvider } = cost;
    const validTotal = typeof total === 'number' && Number.isFinite(total) && total >= 0 && total < 1e9;
    if (totalFromProvider === true) {
      if (validTotal) cost_micros = Math.round(total * 1e6);
    } else if (totalFromProvider === undefined) {
      if (trustUnmarkedPositiveCost && validTotal && total > 0) cost_micros = Math.round(total * 1e6);
    }
  }

  const totalTokens = isCount(raw.totalTokens) && raw.totalTokens > 0 ? raw.totalTokens : null;
  const tokens = totalTokens ?? sum;
  const reportable = sum > 0 || (cost_micros !== undefined && cost_micros > 0);
  return {
    usage: reportable
      ? {
          input,
          output,
          cache_read: cacheRead,
          cache_write: cacheWrite,
          ...(cost_micros !== undefined ? { cost_micros } : {}),
        }
      : null,
    tokens,
  };
};

const inWords = (error) => {
  const text = /^\d{3}: (\{.*\})$/s.exec(error ?? '')?.[1];
  try {
    const its = JSON.parse(text);
    return its.error?.message ?? its.message ?? error;
  } catch {
    return error ?? 'Pi stopped without saying why';
  }
};

export class Session {
  #say;
  #asks;
  #pi;
  #settings;
  #answers = new Map();
  #asked = 0;
  #taken = null;
  #takingBack = new Map();
  #waiting = null;
  #inTurn = false;
  #stopping = false;
  #last = null;
  #began = 0;
  #compactionBegan = 0;
  #args = new Map();
  #toolBegan = new Map();
  #replies = 0;
  #choice = {};
  #provider = 'meh';
  #windows = new Map();
  #servers = [];
  #thought = new ThoughtLine();

  constructor(say, asks) {
    this.#say = say;
    this.#asks = asks;
  }

  async start(asked) {
    const { program, folder, keeps_in: keepsIn, session, choice, provider, skills } = asked;
    if (session && !fileOf(keepsIn, session)) throw new Refused(SESSION_GONE, 'Pi has no such session');
    const id = session ?? randomUUID();
    this.#provider = providerIdOf(provider);
    this.#windows = new Map(
      (provider?.models ?? [])
        .filter((model) => Number.isSafeInteger(model.context) && model.context > 0)
        .map((model) => [model.id, model.context]),
    );
    this.#servers = (asked.servers ?? []).map(({ name }) => name);
    this.#settings = settingsFor(id, asked, { registerInExtension: true });
    const own = ['mcp', 'tool-search'].flatMap((name) => ['-e', `builtin:${name}`]);
    const its = join(folder, ITS_PROJECTS);
    const given = [...skills, ...(existsSync(its) ? [its] : [])].flatMap((path) => ['--skill', path]);
    const args = ['--mode', 'rpc', '--agent-dir', this.#settings, '--session-dir', sessionsIn(keepsIn), '--session-id', id];
    const only = ['-ne', ...own, '-e', join(import.meta.dirname, 'pi_plugin.mjs'), '-ns', '-np', ...given];
    const providerFile = provider ? join(this.#settings, 'provider.json') : undefined;
    this.#pi = spawn(program, [...args, '--model', `${this.#provider}/${choice.model}`, ...only], {
      cwd: folder,
      env: environmentFor(provider, providerFile),
      stdio: ['pipe', 'pipe', 'inherit'],
    });
    eachLine(this.#pi.stdout, (line) => this.#hears(JSON.parse(line)));
    const gone = later();
    this.#pi.on('error', (error) => gone.reject(error));
    this.#pi.on('exit', () => {
      rmSync(this.#settings, { recursive: true, force: true });
      process.exit(1);
    });
    await Promise.race([this.#ask('get_state'), gone.promise]);
    await this.#choose(choice);
    this.#rests();
    return { session: id, can: CAN };
  }

  async say({ message, content, choice }) {
    await this.#choose(choice);
    this.#stopping = false;
    this.#begins();
    try {
      await this.#give(message, content, true);
    } catch (error) {
      this.#ended({ how: 'failed', error: error.message });
      throw error;
    }
    return {};
  }

  async steer({ message, content }) {
    if (this.#stopping) throw new Refused(-1, 'Pi is stopping');
    await this.#give(message, content, false);
    return {};
  }

  async give_back({ message }) {
    if (this.#waiting !== message) return { given_back: false };
    const given_back = (await this.#takesBack(false)) === message;
    if (given_back) this.#waiting = null;
    return { given_back };
  }

  async stop() {
    if (!this.#inTurn) throw new Refused(-1, 'nothing is running');
    this.#stopping = true;
    await this.#ask('abort');
    return {};
  }

  close() {
    this.#pi?.stdin.end();
  }

  #ask(type, more = {}) {
    const id = `q${++this.#asked}`;
    const answer = later();
    this.#answers.set(id, answer);
    writeLine(this.#pi.stdin, { id, type, ...more });
    return answer.promise;
  }

  async #choose({ model, effort }) {
    if (model !== this.#choice.model) await this.#ask('set_model', { provider: this.#provider, modelId: model });
    const level = effort ?? ITS_OWN_EFFORT;
    if (level !== this.#choice.level || model !== this.#choice.model) await this.#ask('set_thinking_level', { level });
    this.#choice = { model, level };
  }

  async #give(message, content, begins) {
    if (this.#waiting) throw new Refused(-1, 'Pi takes one message at a time');
    const text = content.flatMap((block) => {
      if (block.type === 'text') return [block.text];
      if (block.type === 'resource_link') return [`${block.name}: ${block.uri}`];
      if (block.type === 'resource' && block.data.text) return [`${block.uri}\n${block.data.text}`];
      return [];
    });
    const images = content.filter((block) => block.type === 'image' && block.data.base64).map((block) => ({ type: 'image', mimeType: block.mime, data: block.data.base64 }));
    const said = { message, begins, text: text.join('\n\n'), images, names_a_skill: text[0]?.startsWith('/skill:') ?? false };
    this.#waiting = message;
    this.#taken = later();
    this.#ask('prompt', { message: `/meh-say ${JSON.stringify(said)}` }).catch((error) => this.#taken?.reject(error));
    try {
      await this.#taken.promise;
    } catch (error) {
      [this.#waiting, this.#taken] = [null, null];
      throw new Refused(-1, error.message);
    }
  }

  async #takesBack(is_lost) {
    const [key, left] = [`b${++this.#asked}`, later()];
    this.#takingBack.set(key, left);
    await this.#ask('prompt', { message: `/meh-take-back ${JSON.stringify({ key, is_lost })}` });
    return left.promise;
  }

  async #dropsWhatIsLost() {
    await this.#ask('clear_queue');
    const message = await this.#takesBack(true);
    if (!message || message !== this.#waiting) return;
    this.#waiting = null;
    this.#say('dropped', { message });
  }

  #rests() {
    this.#say('rests', { can: true, may_begin: false });
  }

  #begins() {
    if (this.#inTurn) return;
    this.#inTurn = true;
    this.#last = null;
    this.#toolBegan.clear();
    this.#say('turn_began');
  }

  #ended(how) {
    if (!this.#inTurn) return;
    this.#inTurn = false;
    this.#say('turn_ended', how);
    this.#rests();
  }

  #minds(work) {
    work.catch((error) => {
      this.#ask('abort');
      this.#ended({ how: 'failed', error: error.message });
    });
  }

  async #settles({ aborted }) {
    const last = this.#last;
    if (this.#waiting) await this.#dropsWhatIsLost();
    if (this.#stopping || aborted) return this.#ended({ how: 'stopped' });
    if (last?.stopReason === 'error') return this.#ended({ how: 'failed', error: inWords(last.errorMessage) });
    this.#ended({ how: 'finished' });
  }

  async #isLost(error) {
    if (this.#waiting) await this.#dropsWhatIsLost();
    const { isStreaming } = await this.#ask('get_state');
    if (!isStreaming) this.#ended({ how: 'failed', error: inWords(error) });
  }

  #hears(it) {
    const does = {
      response: () => {
        const answer = this.#answers.get(it.id);
        this.#answers.delete(it.id);
        if (it.success) answer?.resolve(it.data);
        else answer?.reject(new Error(it.error));
      },
      extension_ui_request: () => it.message?.startsWith?.('meh:') && this.#inside(JSON.parse(it.message.slice(4))),
      extension_error: () => it.event === 'send_user_message' && this.#minds(this.#isLost(it.error)),
      agent_start: () => {
        this.#begins();
        if (this.#stopping) this.#ask('abort');
      },
      agent_settled: () => this.#minds(this.#settles(it)),
      message_start: () => {
        if (it.message?.role !== 'assistant') return;
        this.#thought.clear();
        this.#began = Date.now();
        this.#replies += 1;
      },
      message_update: () => this.#writes(it.assistantMessageEvent),
      message_end: () => {
        if (it.message?.role === 'assistant') this.#wrote(it.message);
        else if (it.message?.role === 'toolResult') this.#toolWrote(it.message);
      },
      tool_execution_start: () => {
        this.#toolBegan.set(it.toolCallId, Date.now());
        this.#args.set(it.toolCallId, it.args);
        this.#say('step', stepOf(it, 'running', this.#servers));
      },
      tool_execution_end: () => {
        const args = this.#args.get(it.toolCallId);
        this.#args.delete(it.toolCallId);
        this.#say('step', stepOf({ ...it, args }, 'done', this.#servers));
      },
      auto_retry_start: () => this.#say('retries', { why: inWords(it.errorMessage) }),
      compaction_start: () => {
        this.#compactionBegan = Date.now();
      },
      compaction_end: () => this.#compacted(it),
    };
    does[it.type]?.();
  }

  #inside({ took, refused, saved, answers, left, between_steps: step }) {
    if (step) this.#minds(this.#goesOn(step));
    if (took) {
      this.#taken?.resolve();
      this.#taken = null;
    }
    if (refused) this.#taken?.reject(new Error('Pi takes no message right now'));
    if (saved && saved === this.#waiting) {
      this.#waiting = null;
      this.#say('heard', { message: saved, saved: true });
    }
    if (answers) {
      this.#takingBack.get(answers)?.resolve(left);
      this.#takingBack.delete(answers);
    }
  }

  async #goesOn(step) {
    await this.#asks('between_steps').catch(() => {});
    await this.#ask('prompt', { message: `/meh-go-on ${step}` });
  }

  #writes({ type, delta, contentIndex }) {
    if (type === 'text_delta') {
      this.#thought.clear();
      this.#say('writes', { reply: `${this.#replies}.${contentIndex}`, append: delta });
    }
    if (type === 'thinking_start') {
      this.#thought.clear();
      this.#say('thinks');
    }
    if (type === 'thinking_delta') {
      const summary = this.#thought.push(delta);
      if (summary) this.#say('thinking', { summary });
    }
  }

  #wrote(message) {
    this.#last = message;
    (message.content ?? []).forEach((part, at) => {
      if (part.type === 'text' && part.text) this.#say('wrote', { reply: `${this.#replies}.${at}`, text: part.text });
    });
    const normalized = normalizeUsage(message.usage, { trustUnmarkedPositiveCost: message.api === 'pi-messages' });
    if (!normalized) return;
    const model = message.model || this.#choice.model;
    const stopReason = message.stopReason;
    const cut_off = stopReason === 'aborted' || stopReason === 'error' || stopReason === 'length';
    if (normalized.usage) {
      this.#say('used', {
        model,
        usage: normalized.usage,
        began_ms: this.#began,
        ended_ms: Date.now(),
        ...(cut_off ? { cut_off: true } : {}),
      });
    }
    if (stopReason === 'aborted' || stopReason === 'error') return;
    if (normalized.tokens <= 0) return;
    const window = this.#windows.get(model);
    this.#say('context_used', {
      tokens: normalized.tokens,
      ...(Number.isSafeInteger(window) && window > 0 ? { window } : {}),
      model,
    });
  }

  #toolWrote(message) {
    const normalized = normalizeUsage(message.usage, { trustUnmarkedPositiveCost: false });
    if (!normalized?.usage) {
      this.#toolBegan.delete(message.toolCallId);
      return;
    }
    const ended_ms = isCount(message.timestamp) ? message.timestamp : Date.now();
    const duration = isCount(message.durationMs) ? message.durationMs : null;
    const started = this.#toolBegan.get(message.toolCallId);
    this.#toolBegan.delete(message.toolCallId);
    let began_ms = ended_ms;
    if (duration !== null) {
      began_ms = Math.max(0, ended_ms - duration);
    } else if (isCount(started) && started <= ended_ms) {
      began_ms = started;
    }
    if (began_ms > ended_ms) began_ms = ended_ms;
    this.#say('used', { usage: normalized.usage, began_ms, ended_ms });
  }

  #compacted(it) {
    const ended_ms = Date.now();
    const began_ms = this.#compactionBegan > 0 && this.#compactionBegan <= ended_ms ? this.#compactionBegan : ended_ms;
    this.#compactionBegan = 0;
    if (!it.result) return;
    const normalized = normalizeUsage(it.result.usage, { trustUnmarkedPositiveCost: false });
    if (normalized?.usage) this.#say('used', { usage: normalized.usage, began_ms, ended_ms });
    this.#say('compacted');
  }
}
