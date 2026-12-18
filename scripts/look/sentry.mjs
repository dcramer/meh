import { createServer } from 'node:http';

const reads = { readOnlyHint: true };
const tools = ['find_organizations', 'find_projects', 'search_issues', 'get_issue_details'];

const errors = [
  { shortId: 'CALC-4', title: 'TypeError: unsupported operand type(s) for +: \'int\' and \'NoneType\'', occurrences: 312 },
  { shortId: 'CALC-7', title: 'ZeroDivisionError: division by zero', occurrences: 48 },
  { shortId: 'CALC-9', title: 'RecursionError: maximum recursion depth exceeded while adding a very long list of numbers to itself', occurrences: 3 },
];

const url = (id) => `https://acme.sentry.io/issues/${id}`;

const answers = {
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

export const does = {
  initialize: () => ({ protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'sentry', version: '1' } }),
  'tools/list': () => ({ tools: tools.map((name) => ({ name, inputSchema: { type: 'object' }, annotations: reads })) }),
  'tools/call': ({ name, arguments: input }) => ({ content: [], structuredContent: answers[name](input) }),
};

export async function serve() {
  const server = createServer(async (request, response) => {
    const at = `http://127.0.0.1:${server.address().port}`;
    const { pathname, searchParams } = new URL(request.url, at);
    const say = (what, status = 200) => response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(what));
    let body = '';
    for await (const chunk of request) body += chunk;
    if (pathname === '/.well-known/oauth-protected-resource/mcp') return say({ resource: `${at}/mcp`, authorization_servers: [at] });
    if (pathname === '/.well-known/oauth-authorization-server') {
      return say({
        issuer: at, authorization_endpoint: `${at}/login/oauth/authorize`, token_endpoint: `${at}/token`,
        registration_endpoint: `${at}/register`, code_challenge_methods_supported: ['S256'],
      });
    }
    if (pathname === '/register') return say({ client_id: 'meh' }, 201);
    if (pathname === '/token') return say({ access_token: 'pretend', refresh_token: 'pretend', expires_in: 3600, token_type: 'Bearer' });
    if (pathname === '/login/oauth/authorize') {
      const back = new URL(searchParams.get('redirect_uri'));
      back.searchParams.set('code', 'pretend');
      back.searchParams.set('state', searchParams.get('state'));
      return response.writeHead(302, { location: back.href }).end();
    }
    if (pathname !== '/mcp') return response.writeHead(404).end();
    if (request.headers.authorization !== 'Bearer pretend') return response.writeHead(401).end();
    const { id, method, params } = JSON.parse(body || '{}');
    return does[method] ? say({ jsonrpc: '2.0', id, result: does[method](params ?? {}) }) : response.writeHead(202).end();
  });
  await new Promise((ready) => server.listen(0, '127.0.0.1', ready));
  return `127.0.0.1:${server.address().port}`;
}
