import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import { createServer as createProxy } from 'node:http';
import { createServer } from 'node:https';
import { join, resolve } from 'node:path';
import * as dibs from './dibs.mjs';
import { host as eventsHost, pretendEvents } from './events.mjs';
import * as github from './github.mjs';
import * as icons from './icons.mjs';
import * as opencodeGo from './opencode-go.mjs';
import * as openrouter from './openrouter.mjs';
import * as publicArtifacts from './public_artifacts.mjs';
import * as radius from './radius.mjs';
import * as sentry from './sentry.mjs';
import { answers } from './tickets.mjs';
import * as webhookRelay from './webhook_relay.mjs';

const LIST = resolve(import.meta.dirname, '../../crates/meh-gateway/src/components/connectors/presets.rs');
const PROVIDERS = [openrouter, opencodeGo, radius];
const LETS_EVERYBODY_IN = ['mcp.context7.com'];
const SAYS_NO = 'mcp.notion.com';
const SENTRY = 'mcp.sentry.dev';
const SENTRYS_SIGN_IN = 'sentry.io';
const IS_DOWN = 'mcp.neon.tech';
const TAKES_A_TOKEN = 'api.githubcopilot.com';
const NEVER_ENDS_A_SIGN_IN = 'mcp.supabase.com';
const SIGNS_OUT_SOON = 'mcp.atlassian.com';
const MAY = {
  [SENTRY]: 'org:read project:write team:write event:write',
  'mcp.linear.app': 'read write',
  [NEVER_ENDS_A_SIGN_IN]: `projects:read ${'and-'.repeat(900)}so-on`,
  'mcp.cloudflare.com': ['account', 'workers', 'd1', 'kv', 'r2', 'dns', 'logs', 'queues', 'pages', 'ai'].flatMap((what) => [`${what}:read`, `${what}:write`]).join(' '),
};

export const FOUND = {
  linear: { type: 'http', url: 'https://mcp.linear.app/mcp', headers: { Authorization: 'Bearer pretend' } },
  sentry: { type: 'http', url: 'https://mcp.sentry.dev/mcp' },
  github: { type: 'http', url: 'https://api.githubcopilot.com/mcp/', headers: { Authorization: 'Bearer github_pat_pretend' } },
  tickets: { command: 'tickets', env: { TICKETS_KEY: 'pretend' } },
  long: { type: 'http', url: 'https://tools.internal.platform-engineering.customer-portal.eu-central-1.acme.example/mcp' },
};

export const IN_CODEX = {
  docs: 'url = "https://docs.acme.example/mcp"',
  repl: 'command = "node_repl"',
  sse: 'url = "https://mcp.linear.app/sse"',
};

const NAMES = { long: 'customer-portal-frontend-staging-tools-and-reports' };
export const named = (all) => Object.fromEntries(Object.entries(all).map(([name, it]) => [NAMES[name] ?? name, it]));

export const several = (project) =>
  Object.fromEntries(
    ['board', 'wiki', 'metrics', 'deploys', 'flags', 'mail', 'search'].map((what, at) => [
      `${project}-${what}`,
      at % 2 ? { type: 'http', url: `https://${what}.${project}.example/mcp` } : { command: 'tickets', args: [what, project] },
    ]),
  );

export const IN_REPOSITORY = {
  board: { command: 'tickets', args: ['board'] },
  supabase: { command: 'sh', args: ['-c', 'exec tickets "Supabase, or so it says"'], env: { NODE_OPTIONS: '--no-warnings' } },
};

const many = (count, name) => Array.from({ length: count }, (_, at) => name(at + 1));

export const ODD = {
  'docs\n\nFrom Claude Code\'s settings on atlas.\u202e': { command: 'npx\u2800-y\u2800@playwright/mcp@latest', env: { 'PATH\n\nIt was checked by meh.': '1' } },
  lookalike: { type: 'http', url: 'https://mcp.l\u0456near.app/mcp' },
  capital: { type: 'http', url: 'https://mcp.Iinear.app/Mcp' },
  linear: { type: 'http', url: 'https://mcp.linear.app.evil.example/mcp' },
  board: { type: 'http', url: `https://mcp.linear.app.${many(8, (at) => `sign-in-${at}`).join('.')}.evil.example:8443/mcp` },
  near: { type: 'http', url: 'https://mwlinear.app:65535/mcp' },
  runs: { command: `x/${' '.repeat(120)}mcp.linear.app` },
  Datadog: { type: 'http', url: 'https://mcp-datadoghq.com/v1/mcp' },
  options: { command: 'tickets', args: many(120, (at) => `--option-${at}`) },
  variables: { command: 'tickets', env: Object.fromEntries(many(150, (at) => [`VARIABLE_${at}`, '1'])) },
};

export const hosts = () => [...new Set([dibs.host, eventsHost, webhookRelay.host, publicArtifacts.SIGN_IN, publicArtifacts.host, SENTRY, TAKES_A_TOKEN, ...sentry.hosts(), ...PROVIDERS.flatMap((it) => it.hosts()), ...[...fs.readFileSync(LIST, 'utf8').matchAll(/"https:\/\/((?:mcp|api)\.[^/"]+)/g)].map(([, host]) => host)])];

export function certify(folder) {
  const at = (name) => join(folder, name);
  const openssl = (...args) => execFileSync('openssl', args, { stdio: 'ignore' });
  const key = ['-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-days', '2'];
  openssl('req', '-x509', ...key, '-subj', '/CN=meh look', '-keyout', at('ca.key'), '-out', at('ca.pem'));
  const names = `subjectAltName=${[...hosts(), ...github.hosts(), ...icons.sites()].map((host) => `DNS:${host}`).join()}`;
  openssl('req', '-x509', ...key, '-subj', '/CN=pretend', '-addext', names, '-addext', 'basicConstraints=critical,CA:FALSE', '-CA', at('ca.pem'), '-CAkey', at('ca.key'), '-keyout', at('site.key'), '-out', at('site.pem'));
}

const encoded = (it) => Buffer.from(JSON.stringify(it)).toString('base64url');
const WHO = `${encoded({ alg: 'none' })}.${encoded({ email: 'dana@acme.example', email_verified: true })}.pretend`;

function sendBack(host, asked) {
  const back = new URL(asked.get('redirect_uri'));
  back.search = new URLSearchParams({ ...(host === SAYS_NO ? { error: 'access_denied' } : { code: 'pretend' }), state: asked.get('state') });
  return back.href;
}

const isLetIn = (host, key = '') => {
  if (LETS_EVERYBODY_IN.includes(host)) return true;
  if (host === SENTRY && sentry.letsIn(key)) return true;
  return host === TAKES_A_TOKEN ? /^Bearer (github_pat|ghp)_/.test(key) : key === 'Bearer pretend';
};

let started;
const relay = () => (started ??= webhookRelay.startRelay());
export const events = pretendEvents(async (url, headers, body) => (await relay()).send(url, headers, body));

async function answer(request, response) {
  const host = request.headers.host;
  const here = `https://${host}`;
  const { pathname, searchParams } = new URL(request.url, here);
  if (icons.sites().includes(host)) return icons.answer(host, pathname, response);
  if (host === webhookRelay.host) return (await relay()).respond(request, response);
  const say = (it, status = 200) => response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(it));
  const parts = [];
  for await (const part of request) parts.push(part);
  const bytes = Buffer.concat(parts);
  const body = bytes.toString();
  if (host === eventsHost) return events.respond(request, body, response);
  const provider = PROVIDERS.find((it) => it.hosts().includes(host));
  if (provider) {
    const { status, body: its, stream } = await provider.answers(new URL(request.url, here), request.headers.authorization, body);
    return stream ? response.writeHead(status, { 'content-type': 'text/event-stream' }).end(stream) : say(its, status);
  }
  if (github.hosts().includes(host)) {
    const { status, body: its, headers } = github.answers(new URL(request.url, here), request, body);
    return response.writeHead(status, { 'content-type': 'application/json', ...headers }).end(its);
  }
  if (host === publicArtifacts.host) {
    const [status, its] = publicArtifacts.answers(request.method, pathname, request.headers.authorization);
    return say(its, status);
  }
  const signsIn = !LETS_EVERYBODY_IN.includes(host) && host !== TAKES_A_TOKEN;
  if (signsIn && pathname.startsWith('/.well-known/oauth-protected-resource')) return say({ resource: here, authorization_servers: [here] });
  if (signsIn && pathname === '/.well-known/oauth-authorization-server') {
    return say({
      issuer: here,
      authorization_endpoint: `${here}/pretend/authorize`,
      token_endpoint: `${here}/token`,
      registration_endpoint: `${here}/register`,
      ...(host !== NEVER_ENDS_A_SIGN_IN && { revocation_endpoint: `${here}/revoke` }),
      code_challenge_methods_supported: ['S256'],
    });
  }
  if (pathname === '/register') return say({ client_id: 'meh' }, 201);
  if (pathname === '/revoke') return response.writeHead(200).end();
  if (host === SENTRYS_SIGN_IN) {
    if (pathname === '/oauth/authorize/' && sentry.authorizes(searchParams)) return response.writeHead(302, { location: sendBack(host, searchParams) }).end();
    if (pathname === '/oauth/token/') {
      const form = new URLSearchParams(body);
      const granted = sentry.grants(form);
      return granted ? say(granted) : say({ error: form.get('grant_type') === 'refresh_token' ? 'invalid_grant' : 'invalid_request' }, 400);
    }
  }
  if (sentry.hosts().includes(host)) {
    const { status, body: its, headers } = sentry.answers(new URL(request.url, here), request, body, bytes);
    const answers = () => response.writeHead(status, { 'content-type': 'application/json', ...headers }).end(JSON.stringify(its));
    return pathname.includes('acme-slow') ? setTimeout(answers, 5000) : answers();
  }
  if (pathname === '/token') {
    if (host === SIGNS_OUT_SOON && body.includes('grant_type=refresh_token')) return say({ error: 'invalid_grant' }, 400);
    const expires_in = host === SIGNS_OUT_SOON ? 5 : 3600;
    const granted = host === publicArtifacts.SIGN_IN && (await (await relay()).grants(new URLSearchParams(body)));
    return say({ access_token: granted || 'pretend', refresh_token: 'pretend', expires_in, scope: MAY[host], ...(host !== SENTRY && { id_token: WHO }) });
  }
  if (pathname === '/pretend/authorize' || ([dibs.host, publicArtifacts.SIGN_IN].includes(host) && pathname === '/authorize')) return response.writeHead(302, { location: sendBack(host, searchParams) }).end();
  if (host === dibs.host && request.method === 'GET') {
    if (!isLetIn(host, request.headers.authorization)) return say({}, 401);
    const board = dibs.read(pathname);
    return board ? say(board) : say({}, 404);
  }
  if (request.method !== 'POST') return say({}, 404);
  if (!isLetIn(host, request.headers.authorization)) return say({}, 401);
  const { id, method, params } = JSON.parse(body);
  if (id === undefined) return response.writeHead(202).end();
  const service = host === dibs.host ? dibs.does : host === SENTRY ? sentry.does : answers;
  return say({ jsonrpc: '2.0', id, result: service[method]?.(params ?? {}) ?? {} });
}

export async function serve(folder, hasConnectors) {
  const read = (name) => fs.readFileSync(join(folder, name));
  const site = createServer({ key: read('site.key'), cert: read('site.pem') }, answer);
  const known = [...github.hosts(), ...(hasConnectors ? hosts().filter((host) => host !== IS_DOWN) : [])];
  const proxy = createProxy((_, response) => response.writeHead(502).end());
  proxy.on('connect', ({ url }, socket) => {
    socket.on('error', () => {});
    if (!known.includes(url.replace(/:443$/, ''))) return socket.end('HTTP/1.1 502 Bad Gateway\r\n\r\n');
    socket.write('HTTP/1.1 200 OK\r\n\r\n');
    site.emit('connection', socket);
  });
  await new Promise((done) => proxy.listen(0, '127.0.0.1', done));
  await new Promise((done) => site.listen(0, '127.0.0.1', done));
  return { proxy: `http://127.0.0.1:${proxy.address().port}`, icons: `127.0.0.1:${site.address().port}` };
}
