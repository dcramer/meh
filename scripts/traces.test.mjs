import assert from 'node:assert/strict';
import { test } from 'node:test';
import { collect, line, parse, pick, read, readUntil, tree } from './traces.mjs';

const start = 1_797_489_000;
const span = (id, parent, name, from, to, more = {}) => ({ trace_id: 'aa11', span_id: id, parent_span_id: parent, description: name, start_timestamp: start + from, timestamp: start + to, ...more });
const sent = (service, home, { description, start_timestamp, timestamp, ...trace }, spans = []) => [
  {},
  [[{ type: 'transaction' }, { transaction: description, start_timestamp, timestamp, tags: { 'service.name': service, 'meh.home': home }, contexts: { trace }, spans }]],
];
const logged = (trace, parent, body, level = 'info') => [
  {},
  [[{ type: 'log' }, { items: [{ trace_id: trace, timestamp: start + 5, level, body, attributes: { 'service.name': { value: 'mehd' }, 'sentry.trace.parent_span_id': { value: parent } } }] }]],
];
const git = span('3', '2', 'git fetch', 0.1, 6.1, { op: 'process', status: 'internal_error', data: { 'process.exit.code': 128, 'code.line.number': 50 } });
const slow = [
  sent('mehd', '/tmp/meh-moving-01M9', span('2', '1', 'POST /v2/threads', 0.01, 6.2), [git]),
  sent('meh-app', '', span('1', undefined, 'POST /v2/threads', 0, 6.25)),
  logged('aa11', '2', 'made the folder'),
];
const quick = sent('meh-app', '', { ...span('9', undefined, 'GET /v2/news', 10, 10.1), trace_id: 'bb22' });

test('one trace holds what every program did, in order, with its log', () => {
  const { traces } = collect(slow);
  assert.equal(traces.length, 1);
  const lines = tree(traces[0]).split('\n').map((text) => text.trim());
  assert.deepEqual(lines.slice(1), [
    '+0 ms  meh-app: POST /v2/threads  6250 ms',
    '+10 ms    mehd: POST /v2/threads  6190 ms',
    '+100 ms      ! mehd: git fetch  6000 ms  process.exit.code=128',
    '+5000 ms      mehd: info: made the folder',
  ]);
});

test('a program that says no is not a failed trace, but an error in the log is', () => {
  assert.doesNotMatch(line(collect(slow).traces[0]), /went wrong/);
  assert.match(line(collect([...slow, logged('aa11', '2', 'gave up', 'error')]).traces[0]), /went wrong/);
});

test('routine requests only show when asked for', () => {
  const { traces } = collect([...slow, quick]);
  const names = (args) => pick(traces, read(args)).shown.map(({ name }) => name);
  assert.deepEqual(names([]), ['POST /v2/threads']);
  assert.deepEqual(names(['news']), ['GET /v2/news']);
  assert.deepEqual(names(['FETCH', 'threads']), ['POST /v2/threads']);
  assert.deepEqual(names(['--home', 'meh-moving-01M9']), ['POST /v2/threads']);
  assert.deepEqual(names(['--home', 'meh-moving-02']), []);
});

test('a panel is listed by name, and one that only updates is routine', () => {
  const panel = (trace, name) => sent('meh-app', '', { ...span(trace, undefined, name, 0, 0.2), trace_id: trace, data: { 'meh.panel': 'files' } });
  const { traces } = collect([panel('dd44', 'open panel'), panel('ee55', 'update panel')]);
  assert.deepEqual(pick(traces, read([])).shown.map(({ name }) => name), ['open panel files']);
});

test('a request says what it asked for, and what is asked all the time is routine', () => {
  const asks = (trace, method) => sent('meh-app', '', { ...span(trace, undefined, 'POST /v2/threads/{thread}/messages', 0, 0.2), trace_id: trace, data: { 'rpc.method': method } });
  const { traces } = collect([asks('dd44', 'SendMessage'), asks('ee55', 'ListPanels'), asks('ff66', 'WatchFolder')]);
  assert.deepEqual(pick(traces, read([])).shown.map(({ name }) => name), ['POST /v2/threads/{thread}/messages SendMessage']);
});

test('a turn says which trace it came after', () => {
  const turn = sent('mehd', '', { ...span('7', undefined, 'invoke_agent Codex', 0, 9), trace_id: 'cc77', data: { 'sentry.previous_trace': 'aa11223344-2-1' } });
  const { traces } = collect([turn]);
  assert.match(tree(traces[0]), /  after aa112233\n/);
  assert.equal(pick(traces, read(['aa112233'])).shown.length, 1);
});

test('a log line outside any trace is kept', () => {
  assert.deepEqual(collect([logged('cc33', undefined, 'ready')]).alone.map(({ text }) => text), ['ready']);
});

test('only whole envelopes are read from the stream', () => {
  const stream = 'event: sentry.local.session\ndata: {"state":"open"}\n\nevent: application/x-sentry-envelope\ndata: [{},[]]\nid: 1\n\n';
  assert.deepEqual(parse(stream), [[{}, []]]);
});

test('a slow stream is read to its last envelope, and half of one is never taken for all', async () => {
  async function* slowly() {
    for (const part of ['data: 1\nid: a\n\n', 'data: 2\ni', 'd: b\n\n']) {
      await new Promise((done) => setTimeout(done, 400));
      yield new TextEncoder().encode(part);
    }
  }
  assert.equal(await readUntil(slowly(), 'b'), 'data: 1\nid: a\n\ndata: 2\n');
  await assert.rejects(readUntil(slowly(), 'c'), /before the end/);
});

test('an option that makes no sense is refused', () => {
  assert.throws(() => read(['--since', 'yesterday']), /--since is like/);
  assert.throws(() => read(['--fast']), /don't know --fast/);
  assert.equal(read(['--since', '10m']).since, 600_000);
});
