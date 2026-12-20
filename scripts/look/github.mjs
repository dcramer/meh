import { createServer } from 'node:http';
import * as skills from './skills.mjs';

export const repository = 'acme/calc';

const broken = `\`add(2, 3)\` gives **-1**.

## How to see it

1. Open a Python prompt
2. Run this:

\`\`\`python
from calc import add
add(2, 3)
\`\`\`

<!-- This can't be seen, so it isn't sent either -->

| Call | Is | Should be |
| --- | --- | --- |
| \`add(2, 3)\` | -1 | 5 |

![A screenshot](https://example.com/broken.png) See [the docs](https://example.com/docs).`;

export async function serve() {
  const prs = new Map();
  let denied = false;

  const seconds = (pr) => (Date.now() - pr.opened) / 1000;
  const check = (pr, name, takes, conclusion = 'SUCCESS') => {
    const isDone = seconds(pr) > takes;
    return { __typename: 'CheckRun', name, status: isDone ? 'COMPLETED' : 'IN_PROGRESS', conclusion: isDone ? conclusion : null, detailsUrl: null };
  };
  const isQueued = ({ queued, is }) => Boolean(queued) && !(is('drops') && Date.now() - queued > 10_000);
  const read = ({ number, title, isDraft, state, branch, comments, ...rest }) => {
    const nodes = [check(rest, 'lint', 5), check(rest, 'test', 15, rest.is('red') ? 'FAILURE' : 'SUCCESS')];
    return {
      id: `PR_${number}`, number, title, isDraft, state, headRefName: branch, headRefOid: 'a'.repeat(40),
      url: `https://github.com/${repository}/pull/${number}`,
      mergeable: !rest.is('conflicts') ? 'MERGEABLE' : seconds(rest) > 10 ? 'CONFLICTING' : 'UNKNOWN',
      mergeStateStatus: rest.is('behind') ? 'BEHIND' : rest.is('review') ? 'BLOCKED' : 'CLEAN',
      reviewDecision: rest.is('review') ? 'REVIEW_REQUIRED' : null,
      baseRefName: 'main', isMergeQueueEnabled: rest.is('queue') || rest.is('drops'), viewerCanEnableAutoMerge: rest.is('review'),
      autoMergeRequest: rest.goesInLater ? { enabledBy: { login: 'dana' } } : null,
      isInMergeQueue: isQueued(rest), mergeQueueEntry: isQueued(rest) ? { position: 2, enqueuer: { login: 'dana' } } : null,
      timelineItems: { nodes: rest.queued && !isQueued(rest) ? [{ reason: 'failed_checks' }] : [] },
      viewerDidAuthor: true, additions: 182, deletions: 40, changedFiles: 4,
      comments: { nodes: comments.map((body, at) => ({ id: `c${at}`, body, author: { login: 'dana' } })) },
      commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { nodes, pageInfo: { hasNextPage: false } } } } }] },
    };
  };

  const change = {
    createPullRequest({ title, body, draft, headRefName }) {
      const number = 482 + prs.size;
      prs.set(number, { number, title, isDraft: draft, state: 'OPEN', branch: headRefName, comments: [], opened: Date.now(), is: (word) => new RegExp(`\\b${word}\\b`, 'i').test(body) });
      return { pullRequest: { number } };
    },
    markPullRequestReadyForReview: (_, pr) => void (pr.isDraft = false),
    mergePullRequest: (_, pr) => void (pr.state = 'MERGED'),
    enqueuePullRequest: (_, pr) => void (pr.queued = Date.now()),
    dequeuePullRequest: (_, pr) => void (pr.queued = null),
    enablePullRequestAutoMerge: (_, pr) => void (pr.goesInLater = true),
    disablePullRequestAutoMerge: (_, pr) => void (pr.goesInLater = false),
    updatePullRequestBranch: (_, pr) => void (pr.is = () => false),
    addComment: ({ body }, pr) => void pr.comments.push(body),
    addPullRequestReview() {},
  };

  function graphql({ query, variables: { input } }) {
    const what = /^mutation.*?\{ (\w+)\(/s.exec(query)?.[1];
    if (what) {
      const pr = prs.get(Number(/\d+$/.exec(input.pullRequestId ?? input.subjectId ?? input.id ?? '')?.[0]));
      return { data: { [what]: change[what](input, pr) ?? {} } };
    }
    if (query.includes('viewer {')) {
      const day = 24 * 60 * 60 * 1000;
      const there = (name, days) => ({ nameWithOwner: name, url: `https://github.com/${name}`, pushedAt: new Date(Date.now() - days * day).toISOString(), isArchived: false });
      const nodes = [there('acme/storefront', 0.1), there(repository, 1), there('acme/billing', 3), there('dana/dotfiles', 40), ...Array.from({ length: Number(process.env.LOOK_REPOS ?? 0) }, (_, at) => there(`acme/service-${at + 1}`, 50 + at))];
      return { data: { viewer: { repositories: { totalCount: nodes.length, nodes, pageInfo: { hasNextPage: false } } } } };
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
    if (pathname === '/graphql' && process.env.LOOK_GITHUB === 'down') return response.writeHead(502).end();
    if (pathname.startsWith('/repos/') && !pathname.startsWith(`/repos/${repository}/`)) {
      const said = await skills.answer(pathname, Boolean(request.headers.authorization));
      return response.writeHead(said === undefined ? 404 : 200).end(said);
    }
    let body = '';
    for await (const part of request.setEncoding('utf8')) body += part;
    response.setHeader('content-type', 'application/json');
    response.end(JSON.stringify(answer(request.url, body)));
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  return `http://127.0.0.1:${server.address().port}`;
}
