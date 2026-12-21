import { EXTENSION, keepsSkills } from './kept_skills.mjs';
import { createHash } from 'node:crypto';
import * as api from './sentrys_api.mjs';

const SCOPES = ['org', 'project', 'team', 'member', 'event'].flatMap((what) => ['read', 'write', 'admin'].map((may) => `${what}:${may}`));
const MORE = ['project:releases', 'project:distribution', 'org:integrations', 'org:ci', 'alerts:read', 'alerts:write', 'dashboard:read', 'dashboard:write', 'saved_query:read', 'saved_query:write'];
const EXISTS = new Set([...SCOPES, ...MORE]);

const LASTS = Number(process.env.LOOK_SENTRY_LASTS ?? 0);
const SAYS_WHO = process.env.LOOK_SENTRY_WHO !== 'no';

let asked;
let last = 0;
const access = (at) => `sntryu_pretend_${at}`;
const renews = (at) => `sntryr_pretend_${at}`;

export const letsIn = (key) => key === `Sentry-Bearer ${access(last)}`;

const SITE = 'sentry.io';
export const hosts = () => [SITE, ...api.hosts()];

export function answers(at, request, body, bytes) {
  if (at.host.includes('ingest')) return request.method === 'POST' ? api.takes(at, request.headers, bytes) : { status: 405, body: {} };
  if (!['GET', 'POST'].includes(request.method)) return { status: 405, body: { detail: `Method "${request.method}" not allowed.` } };
  if (request.headers.authorization !== `Bearer ${access(last)}`) return { status: 401, body: { detail: 'Invalid token' } };
  const granted = asked.scope.split(' ');
  return request.method === 'POST' ? api.writes(at, granted, body) : api.reads(at, granted);
}

export function authorizes(it) {
  const scopes = it.get('scope').split(' ');
  const isRight = it.get('client_id') && it.get('response_type') === 'code' && it.get('code_challenge_method') === 'S256' && it.get('code_challenge')?.length === 43 && scopes.every((scope) => EXISTS.has(scope));
  if (isRight) asked = { client: it.get('client_id'), challenge: it.get('code_challenge'), scope: scopes.join(' ') };
  return isRight;
}

export function grants(it) {
  const proves = () => createHash('sha256').update(it.get('code_verifier') ?? '').digest('base64url') === asked.challenge;
  const isRight = {
    authorization_code: () => it.get('code') === 'pretend' && proves(),
    refresh_token: () => !LASTS && !it.has('scope') && it.get('refresh_token') === renews(last),
  }[it.get('grant_type')];
  if (!asked || it.has('client_secret') || it.get('client_id') !== asked.client || !isRight?.()) return undefined;
  last += 1;
  return { access_token: access(last), refresh_token: renews(last), expires_in: LASTS || 2592000, scope: asked.scope, ...(SAYS_WHO && { user: { id: '1', name: 'Dana', email: 'dana@acme.example' } }) };
}

const reads = { readOnlyHint: true };
const tools = ['find_organizations', 'find_projects', 'search_issues', 'get_issue_details'];

const errors = [
  { shortId: 'CALC-4', title: 'TypeError: unsupported operand type(s) for +: \'int\' and \'NoneType\'', occurrences: 312 },
  { shortId: 'CALC-7', title: 'ZeroDivisionError: division by zero', occurrences: 48 },
  { shortId: 'CALC-9', title: 'RecursionError: maximum recursion depth exceeded while adding a very long list of numbers to itself', occurrences: 3 },
];

const url = (id) => `https://acme.sentry.io/issues/${id}`;

const tells = {
  find_organizations: () => ({ organizations: [{ slug: 'acme', webUrl: null, regionUrl: null }], hasMore: false, nextCursor: null }),
  find_projects: ({ query }) => {
    const all = ['calculator', 'mobile', 'website'].filter((slug) => slug.includes(query ?? ''));
    return { projects: all.map((slug) => ({ slug })), hasMore: false, nextCursor: null };
  },
  search_issues: () => ({ issues: errors.map((error) => ({ ...error, url: url(error.shortId) })) }),
  get_issue_details: ({ issueId }) => {
    const error = errors.find(({ shortId }) => shortId === issueId);
    const [type, value] = error.title.split(/: (.*)/s);
    const frames = [
      { filename: 'http/server.py', lineNo: 203, function: 'serve' },
      { filename: 'calc.py', lineNo: 6, function: 'total', inApp: true, contextLine: '    return add(all[0], total(all[1:]))' },
      { filename: 'calc.py', lineNo: 2, function: 'add', inApp: true, contextLine: '    return a + b' },
    ];
    return {
      issue: { ...error, url: url(issueId), culprit: 'calc.total', usersImpacted: 40, lastSeen: new Date().toISOString() },
      event: { message: null, exceptions: [{ type, value, stacktrace: { frames, framesOmitted: null } }] },
    };
  },
};

const askedFirst = Date.now();

export const does = {
  ...keepsSkills(() => askedFirst),
  initialize: () => ({ protocolVersion: '2025-06-18', capabilities: { tools: {}, resources: {}, extensions: { [EXTENSION]: {} } }, serverInfo: { name: 'sentry', version: '1' } }),
  'tools/list': () => ({ tools: tools.map((name) => ({ name, inputSchema: { type: 'object' }, annotations: reads })) }),
  'tools/call': ({ name, arguments: input }) => ({ content: [], structuredContent: tells[name](input) }),
};
