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
