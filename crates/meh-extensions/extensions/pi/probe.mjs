import { execFile } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { promisify } from 'node:util';
import { Refused, SESSION_GONE } from './asked.mjs';
import { EFFORTS, apiOf, environmentFor, fileOf, settingsFor } from './settings.mjs';

const runs = promisify(execFile);
const LARGEST = 16 * 1024 * 1024;
const PLAIN = ['--no-session', '-ne', '-ns', '-np', '-nc', '-nt'];

const entryIn = (line) => {
  try {
    return JSON.parse(line);
  } catch {
    return null;
  }
};

export class Probe {
  #at;

  open(at) {
    this.#at = at;
  }

  models() {
    const { provider } = this.#at;
    const usable = (provider?.models ?? []).filter((model) => apiOf(model, provider));
    const models = usable.map(({ id, name, efforts }) => ({
      id,
      name,
      description: '',
      efforts: EFFORTS.filter((effort) => efforts.includes(effort)),
      default_effort: null,
      is_default: false,
    }));
    return { models };
  }

  async skills({ folder, skills }) {
    if (!skills.length) return { skills: [] };
    const given = skills.flatMap((path) => ['--skill', path]);
    const said = await this.#pi(['--mode', 'rpc', ...PLAIN, ...given], { cwd: folder, input: `${JSON.stringify({ id: 'skills', type: 'get_commands' })}\n` });
    const reply = said.split('\n').filter(Boolean).map((line) => JSON.parse(line)).find(({ id }) => id === 'skills');
    if (!reply?.success) throw new Error(reply?.error ?? "Pi didn't say which skills it has");
    const found = reply.data.commands.filter(({ source }) => source === 'skill');
    return { skills: found.map(({ name, description }) => ({ name: name.replace(/^skill:/, ''), about: description ?? '' })) };
  }

  async ask({ text, choice }) {
    const thinks = choice.effort ? ['--thinking', choice.effort] : [];
    const said = await this.#pi(['--print', ...PLAIN, '--model', `meh/${choice.model}`, ...thinks], { cwd: tmpdir(), input: text });
    return { text: said.trim() };
  }

  what_it_heard({ session, messages }) {
    const file = fileOf(this.#at.keeps_in, session);
    if (!file) throw new Refused(SESSION_GONE, 'Pi has no such session');
    const lines = readFileSync(file, 'utf8').split('\n').filter(Boolean).map(entryIn);
    const marks = new Map(lines.filter((it) => it?.customType === 'meh-message').map((it) => [it.id, it.data.message]));
    const people = lines.filter((it) => it?.type === 'message' && it.message.role === 'user');
    const heard = new Set(people.map((it) => marks.get(it.parentId)));
    const knowsAll = lines.every(Boolean) && people.every((it) => marks.has(it.parentId));
    return { messages: messages.filter((message) => heard.has(message)), knows_all: knowsAll };
  }

  files({ session }) {
    const file = fileOf(this.#at.keeps_in, session);
    return { records: file ? [file] : [], leftovers: [] };
  }

  close() {
    process.exit(0);
  }

  async #pi(args, { cwd, input }) {
    const { program, provider } = this.#at;
    const settings = settingsFor(`probe-${randomUUID()}`, this.#at);
    try {
      const running = runs(program, ['--agent-dir', settings, ...args], { cwd, env: environmentFor(provider), maxBuffer: LARGEST });
      running.child.stdin.end(input);
      return (await running).stdout;
    } catch (error) {
      throw new Error(error.stderr?.trim().split('\n').at(-1) || error.message);
    } finally {
      rmSync(settings, { recursive: true, force: true });
    }
  }
}
