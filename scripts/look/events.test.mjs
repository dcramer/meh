import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createHmac, randomBytes } from 'node:crypto';
import { listen, pretendEvents } from './events.mjs';

const META = 'io.modelcontextprotocol';

async function served(t, send) {
  const events = pretendEvents(send);
  const server = await listen(events);
  t.after(() => server.close());
  const ask = async (method, params = {}, headers = {}) => {
    const _meta = { [`${META}/clientCapabilities`]: { extensions: { [`${META}/events`]: {} } } };
    const response = await fetch(`http://127.0.0.1:${server.address().port}/mcp`, {
      method: 'POST',
      headers: { 'mcp-protocol-version': '2026-07-28', 'mcp-method': method, ...(params.name && { 'mcp-name': params.name }), ...headers },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params: { _meta, ...params } }),
    });
    const body = await response.text();
    return { status: response.status, retryAfter: response.headers.get('retry-after'), ...(body && JSON.parse(body)) };
  };
  const poll = (more) => ask('events/poll', { name: 'ticket.created', arguments: {}, cursor: null, ...more });
  return { does: events.does, ask, poll };
}

test('events that happen after the first poll arrive once, in pages', async (t) => {
  const { does, poll } = await served(t);
  does('fire ticket.created {"n":0}');
  const first = (await poll()).result;
  assert.deepEqual([first.events, first.hasMore, first.truncated], [[], false, false]);
  does('page 1');
  does('next 60000');
  does('fire ticket.created {"n":1,"project":"web"}');
  does('fire deploy.finished');
  does('fire ticket.created {"n":2}');
  const some = (await poll({ cursor: first.cursor })).result;
  assert.deepEqual([some.events.map((it) => it.data.n), some.hasMore, some.nextPollMs], [[1], true, 60000]);
  const rest = (await poll({ cursor: some.cursor })).result;
  assert.deepEqual([rest.events.map((it) => it.data.n), rest.hasMore], [[2], false]);
  const ofWeb = (await poll({ cursor: first.cursor, arguments: { project: 'web' } })).result;
  assert.deepEqual(ofWeb.events.map((it) => it.data.n), [1]);
  does('repeat');
  const again = (await poll({ cursor: rest.cursor })).result;
  assert.equal(again.events[0].eventId, rest.events[0].eventId);
  does('page 50');
  assert.equal(does('burst 25 ticket.created {"n":3}'), 'fired 25, the last is e29');
  assert.equal((await poll({ cursor: again.cursor })).result.events.length, 25);
  assert.throws(() => does('burst ticket.created'), /a number/);
});

test('it can lose events, change them and fail', async (t) => {
  const { does, poll, ask } = await served(t);
  does('fire ticket.created');
  does('forget');
  assert.equal((await poll({ cursor: '0' })).result.truncated, true);
  does('change ticket.created');
  assert.equal((await poll({ cursor: '1' })).error.code, -32026);
  assert.ok((await poll()).result.cursor);
  assert.equal((await poll({ arguments: { nothing: 1 } })).error.code, -32602);
  does('fail 429 120');
  const busy = await poll();
  assert.deepEqual([busy.status, busy.retryAfter], [429, '120']);
  does('fail -32024');
  assert.equal((await poll()).error.code, -32024);
  does('fail none');
  does('cursors off');
  assert.equal((await poll()).result.cursor, null);
  does('drop ticket.created');
  assert.equal((await poll()).error.code, -32023);
  const pages = [await ask('events/list'), await ask('events/list', { cursor: '2' })].map(({ result }) => result);
  assert.deepEqual(pages.flatMap((it) => it.events.map(({ name }) => name)), ['ticket.closed', 'deploy.finished', 'comment.added']);
  assert.throws(() => does('fire ticket.created'), /no event/);
});

test('it is as strict as a real one about what a client declares and its headers', async (t) => {
  const { ask, poll } = await served(t);
  assert.equal((await ask('events/list', { _meta: {} })).error.code, -32601);
  assert.equal((await ask('events/poll', { name: 'ticket.created' }, { 'mcp-name': 'another' })).error.code, -32020);
  const closed = { name: 'ticket.closed', arguments: { project: 'web' } };
  assert.equal((await poll(closed)).error.code, -32020);
  assert.ok((await ask('events/poll', closed, { 'mcp-param-project': 'web' })).result);
});

test('an event that only has webhooks is sent, signed, to who answered the challenge', async (t) => {
  const got = [];
  let does;
  const secret = randomBytes(32);
  const isSigned = (headers, body) => headers['webhook-signature'] === `v1,${createHmac('sha256', secret).update(`${headers['webhook-id']}.${headers['webhook-timestamp']}.${body}`).digest('base64')}`;
  const its = await served(t, async (_, headers, body) => {
    const { challenge, ...rest } = JSON.parse(body);
    if (challenge) return Response.json({ challenge });
    got.push({ ...rest, isSigned: isSigned(headers, body) });
    return new Response();
  });
  ({ does } = its);
  const asked = { name: 'comment.added', arguments: {} };
  const url = 'https://hooks.acme.example/a';
  const delivery = { mode: 'webhook', url, secret: `whsec_${secret.toString('base64')}` };
  assert.equal((await its.poll(asked)).error.code, -32026);
  const { result } = await its.ask('events/subscribe', { ...asked, delivery, cursor: null });
  assert.equal(result.cursor, '0');
  does('fire comment.added {"n":1}');
  does('fire ticket.created');
  does('bad-signature');
  does('gap');
  does('repeat');
  assert.deepEqual(got.map((it) => [it.type ?? it.data.n, it.isSigned]), [[1, true], ['gap', true]]);
  does('expire');
  does('fire comment.added {"n":2}');
  assert.equal(got.length, 2);
  await its.ask('events/subscribe', { ...asked, delivery, cursor: '1' });
  assert.equal(got.at(-1).data.n, 2);
  assert.ok((await its.ask('events/unsubscribe', { ...asked, delivery: { url } })).result);
  assert.equal((await its.ask('events/unsubscribe', { ...asked, delivery: { url } })).error.code, -32023);
  assert.match(does('webhooks'), /"what":"gap","answers":\[200\]/);
});
