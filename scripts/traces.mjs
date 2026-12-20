import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';

const USAGE = `./dev trace                 the latest traces, one line each
./dev trace <words or ID>   those with all of these words, from start to finish, with their logs
  --slow                    the slowest last
  --failed                  only those where something went wrong
  --home meh-moving-01M9    only what a mehd with this in its MEH_HOME did, also in ./dev test --staged
  --since 10m               or 30s or 2h
  --most 5                  how many. It's 30 lines, or 3 whole traces
  --log                     the log, with what belongs to no trace
  --staged                  from ./dev test --staged
  --open                    says where to see it in Sentry's own viewer

Every build that isn't for release sends here, with messages, commands and paths. It stays on this device,
in the memory of \`sentry local\`. Routine requests are left out unless you name them.`;

const root = resolve(import.meta.dirname, '..');
const staged = join(root, 'target/staged/meh');
const ROUTINE = /\/v[12]\/(tokens?|challenges?|news|index)|\/link\/|\/events$|^update panel| (thread\/(panels|look_in_folder|watch_folder)|worker\/take_part|ListPanels|LookInFolder|WatchFolder|ListScreens)$/;
const PREVIOUS = 'sentry.previous_trace';
const PORTS = [8969, 8970, 8971, 8972, 8973];
const addressOf = (folder) => join(folder, 'target/traces-to');

function sentry(...args) {
  const { status, stdout, stderr, error } = spawnSync('sh', ['-c', 'exec 9>&-; exec sentry local "$@"', 'sh', ...args, '--json'], { encoding: 'utf8', timeout: 20_000 });
  if (error || status !== 0) return { problem: (error?.message ?? stderr.trim().split('\n')[0]) || `exit code ${status}` };
  return JSON.parse(stdout.slice(stdout.indexOf('{')));
}

export function receive(folder = root) {
  const file = addressOf(folder);
  const without = (problem) => {
    fs.rmSync(file, { force: true });
    console.log(`not tracing: ${problem}`);
  };
  if (spawnSync('sh', ['-c', 'command -v sentry'], { stdio: 'ignore' }).status !== 0) return without("sentry isn't installed. ./dev setup gets it");
  let started = sentry('daemon', 'status').daemon;
  let problem;
  for (const port of PORTS) {
    if (started) break;
    const tried = sentry('daemon', 'start', '--port', String(port));
    if (tried.port) started = tried;
    problem = tried.problem;
  }
  if (!started) return without(problem);
  const id = createHash('sha256').update(folder).digest('hex').slice(0, 12);
  const session = sentry('session', 'create', `meh ${basename(folder)}`, '--client-id', `meh-${id}`, '--port', String(started.port), '--max-envelopes', '5000');
  if (!session.dsn) return without(session.problem ?? 'sentry local gave no address');
  fs.mkdirSync(dirname(file), { recursive: true });
  if (!fs.existsSync(file) || fs.readFileSync(file, 'utf8') !== session.dsn) fs.writeFileSync(file, session.dsn);
}

const at = (time) => (typeof time === 'number' ? time * 1000 : Date.parse(time));

export function parse(stream) {
  const envelopes = [];
  for (const block of stream.split('\n\n')) {
    if (!block.startsWith('event: application/x-sentry-envelope')) continue;
    const data = block.split('\n').filter((line) => line.startsWith('data: ')).map((line) => line.slice(6)).join('\n');
    envelopes.push(JSON.parse(data));
  }
  return envelopes;
}

export function collect(envelopes) {
  const spans = new Map();
  const logs = [];
  for (const [, items] of envelopes) {
    for (const [{ type }, body] of items) {
      if (type === 'transaction') {
        const { trace_id: trace, span_id: id, parent_span_id: parent, op, status, data } = body.contexts.trace;
        const about = { service: body.tags?.['service.name'] ?? '', home: body.tags?.['meh.home'] ?? '' };
        const span = (it, name, more) => spans.set(it.id, { ...about, name, begin: at(more.start_timestamp), end: at(more.timestamp), ...it });
        span({ trace, id, parent, op, status, data }, body.transaction, body);
        for (const child of body.spans ?? []) {
          span({ trace: child.trace_id, id: child.span_id, parent: child.parent_span_id, op: child.op, status: child.status, data: child.data }, child.description ?? child.op, child);
        }
      } else if (type === 'log') {
        for (const log of body.items) {
          const facts = Object.fromEntries(Object.entries(log.attributes ?? {}).map(([key, { value }]) => [key, value]));
          logs.push({ trace: log.trace_id, parent: log.span_id ?? facts['sentry.trace.parent_span_id'], begin: at(log.timestamp), level: log.level, text: log.body, facts, service: facts['service.name'] ?? '', home: facts['meh.home'] ?? '' });
        }
      }
    }
  }
  const traces = new Map();
  const of = (id) => traces.get(id) ?? traces.set(id, { id, spans: [], logs: [] }).get(id);
  for (const span of spans.values()) of(span.trace).spans.push(span);
  const byTrace = [...traces.values()].map((trace) => {
    trace.spans.sort((one, other) => one.begin - other.begin);
    const [first] = trace.spans;
    const about = first.data?.['meh.panel'] ?? first.data?.['rpc.method'];
    const after = trace.spans.map(({ data }) => data?.[PREVIOUS]?.split('-')[0]).find(Boolean);
    return { ...trace, after, name: about && !first.name.endsWith(about) ? `${first.name} ${about}` : first.name, begin: first.begin, end: Math.max(...trace.spans.map(({ end }) => end)) };
  });
  const known = new Map(byTrace.map((trace) => [trace.id, trace]));
  const alone = logs.filter((log) => !known.get(log.trace)?.logs.push(log));
  return { traces: byTrace.sort((one, other) => one.begin - other.begin), logs, alone };
}

const HIDDEN = /^(code|sentry|otel|thread|os|server|network|url|device|service|telemetry|meh\.home$|meh\.way$|http\.request\.method|http\.route|process\.executable|rpc\.system|log\.|parent_span_id$)/;
const short = (value) => {
  const text = String(typeof value === 'object' ? JSON.stringify(value) : value).replaceAll('\n', ' ');
  return text.length > 100 ? `${text.slice(0, 100)}…` : text;
};
const facts = (data) => Object.entries(data ?? {}).filter(([key]) => !HIDDEN.test(key)).map(([key, value]) => `${key}=${short(value)}`).join(' ');
const ms = (time) => `${Math.max(0, Math.round(time))} ms`;
const clock = (time) => new Date(time).toTimeString().slice(0, 8);
const isWrong = ({ status, level }) => (status && status !== 'ok' && status !== 'unset') || level === 'error';
export const wentWrong = (trace) => [...trace.spans.filter(({ op }) => op !== 'process'), ...trace.logs].some(isWrong);

export function line(trace) {
  return `${clock(trace.begin)}  ${ms(trace.end - trace.begin).padStart(9)}  ${trace.id.slice(0, 8)}  ${trace.name}${trace.spans.length > 1 ? `, ${trace.spans.length} spans` : ''}${wentWrong(trace) ? '  ! went wrong' : ''}`;
}

export function tree(trace) {
  const known = new Set(trace.spans.map(({ id }) => id));
  const all = [...trace.spans, ...trace.logs].sort((one, other) => one.begin - other.begin);
  const out = [`${clock(trace.begin)}  ${trace.id}  ${ms(trace.end - trace.begin)}${trace.after ? `  after ${trace.after.slice(0, 8)}` : ''}`];
  const show = (it, depth) => {
    const after = `+${ms(it.begin - trace.begin)}`.padStart(10);
    const what = it.text === undefined ? `${it.name}  ${ms(it.end - it.begin)}` : `${it.level}: ${short(it.text)}`;
    const about = facts(it.data ?? it.facts);
    out.push(`${after}  ${'  '.repeat(depth)}${isWrong(it) ? '! ' : ''}${it.service ? `${it.service}: ` : ''}${what}${about ? `  ${about}` : ''}`);
    if (it.id) for (const next of all.filter(({ parent }) => parent === it.id)) show(next, depth + 1);
  };
  for (const it of all.filter(({ parent }) => !known.has(parent))) show(it, 0);
  return out.join('\n');
}

const SECONDS = { s: 1, m: 60, h: 3600 };

export function read(args) {
  const wanted = { words: [] };
  for (let index = 0; index < args.length; index++) {
    const value = () => {
      if (args[++index] === undefined) throw new Error(`${args[index - 1]} needs a value`);
      return args[index];
    };
    const option = args[index];
    if (['--slow', '--failed', '--log', '--staged', '--open'].includes(option)) wanted[option.slice(2)] = true;
    else if (option === '--home') wanted.home = value();
    else if (option === '--most') wanted.most = Number(value());
    else if (option === '--since') {
      const [, count, unit] = value().match(/^(\d+)([smh])$/) ?? [];
      if (!unit) throw new Error('--since is like 30s, 10m or 2h');
      wanted.since = count * SECONDS[unit] * 1000;
    } else if (option.startsWith('--')) throw new Error(`don't know ${option}. ./dev trace --help says what there is`);
    else wanted.words.push(option.toLowerCase());
  }
  return wanted;
}

export function pick(traces, { words, slow, failed, home, since, most }, now = Date.now()) {
  const found = traces.filter((trace) => {
    const text = () => [trace.id, trace.after, ...trace.spans.map(({ name, data }) => `${name} ${facts(data)}`), ...trace.logs.map(({ text }) => text)].join(' ').toLowerCase();
    return (
      (words.length ? words.every((word) => text().includes(word)) : !ROUTINE.test(trace.name)) &&
      (!failed || wentWrong(trace)) &&
      (!home || trace.spans.some((span) => span.home.includes(home))) &&
      (!since || now - trace.end < since)
    );
  });
  if (slow) found.sort((one, other) => one.end - one.begin - (other.end - other.begin));
  return { shown: found.slice(-(most ?? (words.length ? 3 : 30))), found: found.length };
}

export async function readUntil(parts, last) {
  const decoder = new TextDecoder();
  let all = '';
  for await (const part of parts) {
    all += decoder.decode(part, { stream: true });
    const end = all.lastIndexOf(`id: ${last}\n`);
    if (end !== -1) return all.slice(0, end);
  }
  throw new Error('it stopped before the end');
}

async function received(address) {
  const { host, pathname } = new URL(address);
  const folder = pathname.replace(/\/[^/]*$/, '');
  const { envelopes, problem } = sentry('envelope', 'list', basename(folder));
  if (problem) throw new Error(problem);
  if (!envelopes.length) return '';
  const answer = await fetch(`http://${host}${folder}`, { headers: { accept: 'text/event-stream' }, signal: AbortSignal.timeout(20_000) });
  if (!answer.ok) throw new Error(`it answered ${answer.status}`);
  return readUntil(answer.body, envelopes.at(-1).id);
}

async function main(args) {
  if (args[0] === '--receive') return receive();
  if (args.includes('--help')) return console.log(USAGE);
  const wanted = read(args);
  const folders = wanted.staged ? [staged] : wanted.home ? [root, staged] : [root];
  const addresses = folders.map(addressOf).filter((file) => fs.existsSync(file)).map((file) => fs.readFileSync(file, 'utf8').trim());
  if (!addresses.length) throw new Error('nothing has been traced here yet. ./dev look, run and test start it');
  const [address] = addresses;
  if (wanted.open) return console.log(`https://local.sentry.dev/?url=${encodeURIComponent(address.replace(/\/\/[^@]*@/, '//').replace(/\/[^/]*$/, ''))}`);
  const streams = await Promise.all(addresses.map(received)).catch((error) => {
    throw new Error(`couldn't read the traces: ${(error.cause?.code ?? error.message).replace(/^Error: |\.$/g, '')}. If sentry local stopped, they're gone, and ./dev look, run and test start it again`);
  });
  const { traces, logs } = collect(streams.flatMap(parse));
  if (wanted.log) {
    const now = Date.now();
    const lines = logs.filter((log) => wanted.words.every((word) => `${log.text} ${facts(log.facts)}`.toLowerCase().includes(word)) && (!wanted.home || log.home.includes(wanted.home)) && (!wanted.since || now - log.begin < wanted.since));
    for (const log of lines.sort((one, other) => one.begin - other.begin).slice(-(wanted.most ?? 60))) console.log(`${clock(log.begin)}  ${log.level.padEnd(5)}  ${log.service ? `${log.service}: ` : ''}${log.text}  ${facts(log.facts)}`.trimEnd());
    return lines.length || console.log('no log lines like that');
  }
  const { shown, found } = pick(traces, wanted);
  if (!found) return console.log(`no traces like that, of ${traces.length}`);
  if (found > shown.length) console.log(`${shown.length} of ${found}. --most shows more`);
  console.log(shown.map(wanted.words.length ? tree : line).join(wanted.words.length ? '\n\n' : '\n'));
}

if (process.argv[1] === import.meta.filename) {
  await main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
