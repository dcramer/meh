import { createHmac, randomBytes } from 'node:crypto';
import { createServer } from 'node:http';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';

export const host = 'events.acme.example';
const META = 'io.modelcontextprotocol';
const EVENTS = `${META}/events`;
const STATELESS = '2026-07-28';
const HANDSHAKE = '2025-06-18';
const CODES = { version: -32022, headers: -32020, method: -32601, arguments: -32602, gone: -32023, changed: -32026, callback: -32027 };
const LEASE_MS = 60 * 60_000;
const MOST_TRIES = 5;
const RETRY_MS = 5000;

const USAGE = `fire ticket.created {"project":"web","title":"Broken"}    an event happens, with that data
burst 25 ticket.created {"project":"web"}   it happens that many times at once
repeat                   the last one is sent again, with the same ID
forget                   drop the log, so an older cursor gets truncated
page 2                   events in one answer. The rest follows with hasMore
next 60000               nextPollMs, or none
cursors off              answer without cursors, or on
fail 429 120             polls fail with this HTTP status or JSON-RPC code, and Retry-After. fail none ends it
change ticket.created    its schema changes, so each cursor from before is refused with ${CODES.changed}
drop ticket.created      the event is no longer there
seen                     every poll until now
webhooks                 who gets webhooks now, and what each one that was sent was answered
challenge off            subscribe without checking that the address answers, or on
lease 60000              how long a subscription lasts at most
bad-signature            the last event is sent again, signed with another secret
gap                      say that events were lost
suspend                  say that each subscription is over, and drop it
expire                   drop each subscription, and say nothing`;

const text = (description, more) => ({ type: 'string', description, ...more });
const event = (name, title, description, fields, more) => ({ name, title, description, delivery: ['poll'], inputSchema: { type: 'object', properties: fields }, payloadSchema: { type: 'object' }, ...more });
const project = text('Only in this project. Leave it out for all.');

const overHttp = (url, headers, body) => fetch(url, { method: 'POST', headers, body });

export function pretendEvents(send = overHttp) {
  let events = [
    event('ticket.created', 'Ticket created', 'Someone made a ticket.', { project }),
    event('ticket.closed', 'Ticket closed', 'A ticket was closed.', { project: { ...project, 'x-mcp-header': 'Project' } }),
    event('deploy.finished', 'Deploy finished', 'A deploy succeeded or failed.', { project }, { delivery: ['poll', 'webhook'] }),
    event('comment.added', 'Comment added', 'Someone commented on a ticket.', { project }, { delivery: ['webhook'] }),
  ];
  let log = [];
  let made = 0;
  let keptFrom = 0;
  let page = 50;
  let next;
  let hasCursors = true;
  let failure;
  let declared;
  const changed = new Map();
  const polls = [];
  let subscriptions = [];
  let leaseMs = LEASE_MS;
  let isChallenged = true;
  const sent = [];
  const called = (name) => {
    const found = events.find((it) => it.name === name);
    if (!found) throw new Error(`no event is called ${name}. There's ${events.map((it) => it.name).join(', ')}`);
    return found;
  };
  const count = (words) => {
    if (!/^[1-9]\d*$/.test(words)) throw new Error('that takes a number');
    return Number(words);
  };

  const isWanted = ({ name, arguments: args }, it) => it.name === name && Object.entries(args).every(([key, value]) => it.data[key] === value);

  async function deliver({ name, url, secret }, its) {
    const body = JSON.stringify(its);
    const id = `msg_${randomBytes(12).toString('hex')}`;
    const note = { name, what: its.type ?? its.eventId, answers: [] };
    sent.push(note);
    for (let left = MOST_TRIES; left > 0; left--) {
      const timestamp = String(Math.floor(Date.now() / 1000));
      const signature = createHmac('sha256', Buffer.from(secret.replace(/^whsec_/, ''), 'base64')).update(`${id}.${timestamp}.${body}`).digest('base64');
      const headers = { 'content-type': 'application/json', 'webhook-id': id, 'webhook-timestamp': timestamp, 'webhook-signature': `v1,${signature}` };
      const answer = await send(url, headers, body).catch(() => undefined);
      note.answers.push(answer?.status ?? 'nothing');
      if (answer && answer.status < 500) return answer;
      await sleep(RETRY_MS, undefined, { ref: false });
    }
  }

  function dropExpired() {
    subscriptions = subscriptions.filter((it) => it.endsAt > Date.now());
  }

  function push(at, to) {
    const its = log[at];
    dropExpired();
    to ??= subscriptions;
    for (const one of to) if (isWanted(one, its)) void deliver(one, { ...its, cursor: hasCursors ? String(at + 1) : null });
  }

  const commands = {
    fire(words) {
      const [, name, data] = words.match(/^(\S+)\s*(.*)$/s) ?? [];
      const its = { name: called(name).name, data: data ? JSON.parse(data) : {}, eventId: `e${++made}`, timestamp: new Date().toISOString() };
      log.push(its);
      push(log.length - 1);
      return `fired ${its.eventId}`;
    },
    burst(words) {
      const [, times, what] = words.match(/^(\S+)\s+(.+)$/s) ?? [];
      if (!what) throw new Error('burst takes a number, then what fire takes');
      for (let left = count(times); left > 0; left--) commands.fire(what);
      return `fired ${times}, the last is e${made}`;
    },
    repeat() {
      const last = log.at(-1);
      if (!last) throw new Error('nothing was fired yet');
      log.push(last);
      push(log.length - 1);
      return `fired ${last.eventId} again`;
    },
    forget() {
      keptFrom = log.length;
    },
    page(words) {
      page = count(words);
    },
    next(words) {
      next = words === 'none' ? undefined : count(words);
    },
    cursors(words) {
      if (!['on', 'off'].includes(words)) throw new Error('cursors on, or cursors off');
      hasCursors = words === 'on';
    },
    fail(words) {
      if (words === 'none') return void (failure = undefined);
      const [, code, retryAfter] = words.match(/^(-32\d{3}|[45]\d\d)(?: (\d+))?$/) ?? [];
      if (!code) throw new Error('fail takes an HTTP status, a JSON-RPC code or none');
      failure = { code: Number(code), retryAfter };
    },
    change(words) {
      called(words).inputSchema.properties.priority = text('Only with this priority.', { enum: ['high', 'low'] });
      changed.set(words, log.length + 1);
      log.push({});
    },
    drop(words) {
      const gone = called(words);
      events = events.filter((it) => it !== gone);
    },
    webhooks() {
      dropExpired();
      const now = subscriptions.map(({ name, arguments: args, url, cursor, endsAt }) => ({ name, arguments: args, url, cursor, ends: new Date(endsAt).toISOString() }));
      return [...now, ...sent].map((it) => JSON.stringify(it)).join('\n') || 'nobody subscribed yet';
    },
    challenge(words) {
      if (!['on', 'off'].includes(words)) throw new Error('challenge on, or challenge off');
      isChallenged = words === 'on';
    },
    lease(words) {
      leaseMs = count(words);
    },
    'bad-signature'() {
      if (!log.length) throw new Error('nothing was fired yet');
      push(log.length - 1, subscriptions.map((it) => ({ ...it, secret: `whsec_${randomBytes(32).toString('base64')}` })));
    },
    gap() {
      dropExpired();
      for (const it of subscriptions) void deliver(it, { type: 'gap', cursor: hasCursors ? String(log.length) : null });
    },
    suspend() {
      dropExpired();
      for (const it of subscriptions.splice(0)) void deliver(it, { type: 'terminated', error: { code: -32024, message: 'It was suspended.' } });
    },
    expire() {
      subscriptions = [];
    },
    seen: () => polls.map((it) => JSON.stringify(it)).join('\n') || 'nobody asked yet',
    help: () => USAGE,
  };

  const refused = (name, args) => {
    const its = events.find((it) => it.name === name);
    if (!its) return refusal(CODES.gone, `There's no event called ${name}.`);
    const unknown = Object.keys(args).filter((key) => !Object.hasOwn(its.inputSchema.properties, key));
    if (unknown.length) return refusal(CODES.arguments, `${name} doesn't take ${unknown.join(', ')}.`);
  };
  const isOf = ({ name, arguments: args = {}, delivery }) => (it) => it.name === name && it.url === delivery.url && JSON.stringify(it.arguments) === JSON.stringify(args);

  async function subscribe({ name, arguments: args = {}, delivery, cursor = null, ttlMs = LEASE_MS }) {
    const why = refused(name, args);
    if (why) return why;
    if (!called(name).delivery.includes('webhook')) return refusal(CODES.changed, `${name} has no webhooks.`);
    dropExpired();
    const its = { name, arguments: args, url: delivery.url, secret: delivery.secret, cursor };
    const known = subscriptions.find(isOf({ name, arguments: args, delivery }));
    if (!known && isChallenged) {
      const challenge = randomBytes(16).toString('hex');
      const answer = await deliver(its, { type: 'verification', challenge });
      const echoed = answer?.ok && (await answer.json().catch(() => undefined));
      if (echoed?.challenge !== challenge) return refusal(CODES.callback, "The address didn't answer the challenge.");
    }
    const from = cursor === null || known ? log.length : Math.max(Number(cursor), keptFrom);
    const endsAt = Date.now() + Math.min(leaseMs, ttlMs);
    subscriptions = [...subscriptions.filter((it) => it !== known), { ...its, endsAt }];
    for (let at = from; at < log.length; at++) push(at, [its]);
    return {
      result: {
        id: `sub_${subscriptions.length}`,
        refreshBefore: new Date(endsAt).toISOString(),
        cursor: hasCursors ? String(from) : null,
        truncated: cursor !== null && Number(cursor) < keptFrom,
      },
    };
  }

  function unsubscribe(params) {
    const known = subscriptions.find(isOf(params));
    if (!known) return refusal(CODES.gone, 'That subscription is gone.');
    subscriptions = subscriptions.filter((it) => it !== known);
    return { result: {} };
  }

  const refusal = (code, message, data, status = 400) => ({ status, error: { code, message, ...(data && { data }) } });

  function poll({ name, arguments: args = {}, cursor = null, maxEvents = Infinity }) {
    polls.push({ at: new Date().toISOString(), name, arguments: args, cursor });
    if (failure) {
      const { code, retryAfter } = failure;
      const headers = retryAfter && { 'retry-after': retryAfter };
      return code > 0 ? { status: code, headers } : { ...refusal(code, 'It fails, for pretend.'), headers };
    }
    const why = refused(name, args);
    if (why) return why;
    if (!called(name).delivery.includes('poll')) return refusal(CODES.changed, `${name} can't be polled.`);
    if (cursor !== null && !/^\d+$/.test(cursor)) return refusal(CODES.arguments, 'That cursor is from elsewhere.');
    if (cursor !== null && Number(cursor) < (changed.get(name) ?? 0)) return refusal(CODES.changed, `${name} changed.`, { reason: 'schema_changed' });
    const from = Math.max(cursor === null ? log.length : Number(cursor), keptFrom);
    const wanted = log.map((it, at) => ({ it, at })).slice(from).filter(({ it }) => isWanted({ name, arguments: args }, it));
    const found = wanted.slice(0, Math.min(page, maxEvents));
    const hasMore = found.length < wanted.length;
    return {
      result: {
        events: found.map(({ it }) => it),
        cursor: hasCursors ? String(hasMore ? found.at(-1).at + 1 : log.length) : null,
        truncated: cursor !== null && Number(cursor) < keptFrom,
        hasMore,
        ...(next && { nextPollMs: next }),
      },
    };
  }

  const hasRightHeaders = (headers, method, params) => {
    if (headers['mcp-method'] !== method || headers['mcp-name'] !== params.name) return false;
    const fields = ['events/poll', 'events/subscribe', 'events/unsubscribe'].includes(method) ? events.find((it) => it.name === params.name)?.inputSchema.properties : undefined;
    return Object.entries(fields ?? {}).every(([key, { 'x-mcp-header': its }]) => !its || headers[`mcp-param-${its.toLowerCase()}`] === params.arguments?.[key]);
  };

  const capabilities = { tools: {}, extensions: { [EVENTS]: {} } };
  const serverInfo = { name: 'events', version: '1.0.0' };
  const methods = {
    'server/discover': () => ({ result: { supportedVersions: [STATELESS], capabilities, ttlMs: 0 } }),
    initialize: () => ({ result: { protocolVersion: HANDSHAKE, capabilities, serverInfo } }),
    'tools/list': () => ({ result: { tools: [{ name: 'find_tickets', description: 'Find tickets by what they say.', inputSchema: { type: 'object', properties: { text: text('Words to look for.') } } }] } }),
    'tools/call': ({ name }) => ({ result: { content: [{ type: 'text', text: `${name} worked, for pretend.` }] } }),
    'events/list': ({ cursor = '0' }) => {
      const at = Number(cursor);
      return { result: { events: events.slice(at, at + 2), ...(at + 2 < events.length && { nextCursor: String(at + 2) }) } };
    },
    'events/poll': poll,
    'events/subscribe': subscribe,
    'events/unsubscribe': unsubscribe,
  };

  async function answers(headers, { method, params = {} }) {
    const isStateless = headers['mcp-protocol-version'] === STATELESS;
    if (isStateless) {
      if (!hasRightHeaders(headers, method, params)) return refusal(CODES.headers, "The headers don't match the request.");
      declared = params._meta?.[`${META}/clientCapabilities`];
    } else if (method === 'initialize') declared = params.capabilities;
    const isServed = Object.hasOwn(methods, method) && (!method.startsWith('events/') || declared?.extensions?.[EVENTS]);
    if (!isServed) return refusal(CODES.method, `${method} isn't here.`);
    const answer = await methods[method](params);
    if (!answer.result || !isStateless) return answer;
    return { result: { ...answer.result, resultType: 'complete', _meta: { [`${META}/serverInfo`]: serverInfo } } };
  }

  return {
    does(line) {
      const [, command, words] = line.trim().match(/^(\S*)\s*(.*)$/s);
      if (!Object.hasOwn(commands, command)) throw new Error(`don't know ${command}.\n${USAGE}`);
      return commands[command](words) ?? 'done';
    },
    async respond(request, body, response) {
      const say = (status, headers, it) => response.writeHead(status, { 'content-type': 'application/json', ...headers }).end(it && JSON.stringify(it));
      if (request.method !== 'POST') return say(405);
      const { id, ...asked } = JSON.parse(body);
      if (id === undefined) return say(202);
      const { status = 200, headers, result, error } = await answers(request.headers, asked);
      say(status, headers, (result || error) && { jsonrpc: '2.0', id, ...(error ? { error } : { result }) });
    },
  };
}

export async function listen(events, port = 0) {
  const server = createServer(async (request, response) => {
    const parts = [];
    for await (const part of request) parts.push(part);
    events.respond(request, Buffer.concat(parts).toString(), response);
  });
  await new Promise((done) => server.listen(port, '127.0.0.1', done));
  return server;
}

if (process.argv[1] === import.meta.filename) {
  const events = pretendEvents();
  const server = await listen(events, Number(process.argv[2] ?? 0));
  console.log(`events are at http://127.0.0.1:${server.address().port}/mcp\n\n${USAGE}`);
  createInterface({ input: process.stdin })
    .on('line', (line) => {
      if (!line.trim()) return;
      try {
        console.log(events.does(line));
      } catch ({ message }) {
        console.log(`! ${message}`);
      }
    })
    .on('close', () => server.close());
}
