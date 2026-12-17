import { createServer } from 'node:http';

export const repository = 'acme/calc';

export async function serve() {
  const prs = new Map();
  let denied = false;

  const seconds = (pr) => (Date.now() - pr.opened) / 1000;
  const check = (pr, name, takes, conclusion = 'SUCCESS') => {
    const isDone = seconds(pr) > takes;
    return { __typename: 'CheckRun', name, status: isDone ? 'COMPLETED' : 'IN_PROGRESS', conclusion: isDone ? conclusion : null, detailsUrl: null };
  };
  const read = ({ number, title, isDraft, state, branch, comments, ...rest }) => {
    const nodes = [check(rest, 'lint', 5), check(rest, 'test', 15, rest.fails ? 'FAILURE' : 'SUCCESS')];
    return {
      id: `PR_${number}`, number, title, isDraft, state, headRefName: branch, headRefOid: 'a'.repeat(40),
      url: `https://github.com/${repository}/pull/${number}`,
      mergeable: 'MERGEABLE', mergeStateStatus: 'CLEAN', viewerDidAuthor: true, additions: 182, deletions: 40, changedFiles: 4,
      comments: { nodes: comments.map((body, at) => ({ id: `c${at}`, body, author: { login: 'dana' } })) },
      commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { nodes, pageInfo: { hasNextPage: false } } } } }] },
    };
  };

  const change = {
    createPullRequest({ title, body, draft, headRefName }) {
      const number = 482 + prs.size;
      prs.set(number, { number, title, isDraft: draft, state: 'OPEN', branch: headRefName, comments: [], opened: Date.now(), fails: /fails/.test(body) });
      return { pullRequest: { number } };
    },
    markPullRequestReadyForReview: (_, pr) => void (pr.isDraft = false),
    mergePullRequest: (_, pr) => void (pr.state = 'MERGED'),
    addComment: ({ body }, pr) => void pr.comments.push(body),
    addPullRequestReview() {},
  };

  function graphql({ query, variables: { input } }) {
    const what = /^mutation.*?\{ (\w+)\(/s.exec(query)?.[1];
    if (what) {
      const pr = prs.get(Number(/\d+$/.exec(input.pullRequestId ?? input.subjectId ?? '')?.[0]));
      return { data: { [what]: change[what](input, pr) ?? {} } };
    }
    if (query.includes('defaultBranchRef')) return { data: { into: { id: 'R_1', defaultBranchRef: { name: 'main' } }, from: { id: 'R_1' } } };
    const errors = [];
    const each = [...query.matchAll(/(p\d+): repository.*?pullRequest\(number: (\d+)\)/gs)].map(([, at, number]) => {
      const pr = prs.get(Number(number));
      if (!pr) errors.push({ path: [at], message: `Could not resolve to a PullRequest with the number of ${number}.` });
      return [at, pr ? { viewerDefaultMergeMethod: 'SQUASH', pullRequest: read(pr) } : null];
    });
    return { data: Object.fromEntries(each), errors };
  }

  function answer(path, body) {
    if (path === '/graphql') return graphql(JSON.parse(body));
    if (path === '/user') return { login: 'dana' };
    if (path.startsWith('/applications/')) return {};
    return { access_token: 'pretend', refresh_token: 'pretend', expires_in: 8 * 60 * 60 };
  }

  function sendBack(asked) {
    denied = !denied && process.env.LOOK_GITHUB === 'no';
    const back = new URL(asked.get('redirect_uri'));
    back.search = new URLSearchParams({ ...(denied ? { error: 'access_denied' } : { code: 'pretend' }), state: asked.get('state') });
    return back.href;
  }

  const server = createServer(async (request, response) => {
    const { pathname, searchParams } = new URL(request.url, 'http://github');
    if (pathname === '/login/oauth/authorize') return response.writeHead(302, { location: sendBack(searchParams) }).end();
    let body = '';
    for await (const part of request.setEncoding('utf8')) body += part;
    response.setHeader('content-type', 'application/json');
    response.end(JSON.stringify(answer(request.url, body)));
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  return `http://127.0.0.1:${server.address().port}`;
}
