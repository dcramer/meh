import { createHash } from 'node:crypto';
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

const SITE = 'github.com';
const API = 'api.github.com';
export const hosts = () => [SITE, API];

const APP = { id: 'pretend', secret: 'pretend' };
const SCOPES = new Set(['repo', 'workflow', 'read:org', 'gist', 'user', 'read:user']);
const LASTS = Number(process.env.LOOK_GITHUB_LASTS ?? 0);

const access = (at) => `gho_pretend_${at}`;
const renews = (at) => `ghr_pretend_${at}`;
const live = new Set();
let asked;
let last = 0;
let denied = false;

const isLive = (authorization) => live.has(authorization?.replace(/^Bearer /, ''));

function authorizes(it) {
  const scopes = it.get('scope').split(' ');
  const isRight = it.get('client_id') === APP.id && it.get('state') && it.get('code_challenge_method') === 'S256' && it.get('code_challenge')?.length === 43 && scopes.every((scope) => SCOPES.has(scope));
  if (!isRight) return { status: 404 };
  asked = { redirect: it.get('redirect_uri'), challenge: it.get('code_challenge'), scope: scopes.join(',') };
  denied = !denied && process.env.LOOK_GITHUB === 'no';
  const back = new URL(asked.redirect);
  back.search = new URLSearchParams({ ...(denied ? { error: 'access_denied' } : { code: 'pretend' }), state: it.get('state') });
  return { status: 302, headers: { location: back.href } };
}

function grants(it) {
  const no = (error) => ({ error, error_description: 'See the docs.', error_uri: 'https://docs.github.com' });
  if (it.get('client_id') !== APP.id || it.get('client_secret') !== APP.secret) return no('incorrect_client_credentials');
  const isRenewed = it.get('grant_type') === 'refresh_token';
  if (isRenewed && (LASTS || it.get('refresh_token') !== renews(last) || !live.has(access(last)))) return no('bad_refresh_token');
  const proof = createHash('sha256').update(it.get('code_verifier') ?? '').digest('base64url');
  if (!isRenewed && (it.get('code') !== 'pretend' || proof !== asked?.challenge)) return no('bad_verification_code');
  if (!isRenewed && it.get('redirect_uri') !== asked.redirect) return no('redirect_uri_mismatch');
  if (isRenewed) live.delete(access(last));
  last += 1;
  live.add(access(last));
  if (LASTS) setTimeout(live.delete.bind(live), LASTS * 1000, access(last));
  const { scope } = asked;
  asked.challenge = undefined;
  return { access_token: access(last), expires_in: LASTS || 28800, refresh_token: renews(last), refresh_token_expires_in: 15897600, token_type: 'bearer', scope: isRenewed ? '' : scope };
}

function ends(what, authorization, body) {
  const basic = Buffer.from(`${APP.id}:${APP.secret}`).toString('base64');
  if (authorization !== `Basic ${basic}`) return { status: 401 };
  const token = JSON.parse(body).access_token;
  if (!live.has(token)) return { status: 422 };
  if (what === 'grant') live.clear();
  live.delete(token);
  return { status: 204 };
}

export function answers({ host, pathname, searchParams }, { method, headers }, body) {
  if (!headers['user-agent']) return { status: 403 };
  if (host === SITE && pathname === '/login/oauth/authorize') return authorizes(searchParams);
  if (host === SITE && pathname === '/login/oauth/access_token' && method === 'POST') {
    const said = grants(new URLSearchParams(body));
    return headers.accept === 'application/json' ? { status: 200, body: JSON.stringify(said) } : { status: 200, body: String(new URLSearchParams(said)) };
  }
  if (host === API && pathname === '/user') return isLive(headers.authorization) ? { status: 200, body: JSON.stringify({ login: 'dana', id: 1, email: null }) } : { status: 401 };
  const [, what] = new RegExp(`^/applications/${APP.id}/(grant|token)$`).exec(pathname) ?? [];
  if (host === API && what && method === 'DELETE') return ends(what, headers.authorization, body);
  return { status: 404 };
}

const MANY = ['deploy', 'e2e (1)', 'e2e (2)', 'e2e (3)', 'e2e (4)', 'types', 'Socket Security: Project Report', 'Socket Security: Pull Request Alerts'];
const SAID = [
  ['src/add.js', 2, 'This keeps the text but drops the focus. Can `add` hold **both**?'],
  ['test/integration/with/a/long/path/add.test.js', 118, 'Wait for the bar, not for 500 ms.'],
  ['src/add.js', 9, `<!-- a bot -->\n### Three things\n\n${['It never stops', 'It never says why', 'It never starts'].map((it) => `- ${it}. ${'And that goes on for a while. '.repeat(4)}`).join('\n')}\n\n\`\`\`js\nadd(1, 2)\n\`\`\``],
];

const MORE = ['Round what add gives', 'Test numbers below zero', 'Say in the docs what add takes, and what it gives back when one of them is missing', 'Drop the old parser', 'Speed up the tests'];

export async function open(folder) {
  skills.setRoot(folder);
  const prs = new Map();

  const seconds = (pr) => (Date.now() - pr.opened) / 1000;
  const check = (pr, name, takes, conclusion = 'SUCCESS') => {
    const isDone = seconds(pr) > takes;
    const at = (after) => new Date(pr.opened + after * 1000).toISOString();
    return { __typename: 'CheckRun', name, status: isDone ? 'COMPLETED' : 'IN_PROGRESS', conclusion: isDone ? conclusion : null, detailsUrl: `https://github.com/${repository}/actions/runs/${name.length}`, startedAt: at(0), completedAt: isDone ? at(takes) : null };
  };
  const isQueued = ({ queued, is }) => Boolean(queued) && !(is('drops') && Date.now() - queued > 10_000);
  const goesOn = (pr) => {
    if (pr.ends && seconds(pr) > 25) pr.state = pr.ends;
    return pr;
  };
  const read = ({ number, title, isDraft, state, branch, comments, ...rest }) => {
    const nodes = [check(rest, 'lint', 5), check(rest, 'test', 15, rest.is('red') ? 'FAILURE' : 'SUCCESS'), ...(rest.is('many') ? MANY.map((name, at) => check(rest, name, at + 1, at ? 'SUCCESS' : 'SKIPPED')) : [])];
    return {
      id: `PR_${number}`, number, title, isDraft, state, headRefName: branch, headRefOid: 'a'.repeat(40),
      url: `https://github.com/${repository}/pull/${number}`,
      mergeable: !rest.is('conflicts') ? 'MERGEABLE' : seconds(rest) > 10 ? 'CONFLICTING' : 'UNKNOWN',
      mergeStateStatus: rest.is('behind') ? 'BEHIND' : rest.is('review') ? 'BLOCKED' : 'CLEAN',
      reviewDecision: rest.is('review') ? 'REVIEW_REQUIRED' : rest.is('comments') ? 'CHANGES_REQUESTED' : null,
      latestReviews: { nodes: rest.is('comments') ? [{ id: 'r1', state: 'CHANGES_REQUESTED', body: '', author: { login: 'maria' } }] : rest.is('approved') ? [{ id: 'r1', state: 'APPROVED', body: '', author: { login: 'maria' } }] : [] },
      reviewThreads: { nodes: rest.is('comments') ? SAID.map(([path, line, body], at) => ({ isResolved: false, comments: { nodes: [{ id: `t${at}`, body, path, line, author: { login: at === 2 ? 'a-bot-with-a-long-name' : 'maria' } }] } })) : [] },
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
      const [, all] = /\bpull (\d+)/i.exec(body) ?? [];
      for (let at = 2; at <= Number(all ?? 0); at += 1) {
        const more = number + at - 1;
        const isDone = at > 5;
        prs.set(more, { number: more, title: MORE[at % MORE.length], isDraft: at === 5, state: 'OPEN', branch: `more-${at}`, comments: [], opened: Date.now(), is: (word) => at === 3 && word === 'red', ...(isDone && { ends: at % 7 ? 'MERGED' : 'CLOSED' }) });
      }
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
      return [at, pr ? { viewerDefaultMergeMethod: 'SQUASH', pullRequest: read(goesOn(pr)) } : null];
    });
    const found = [...query.matchAll(/(b\d+): repository.*?headRefName: "([^"]+)"/gs)].map(([, at, branch]) => {
      const nodes = [...prs.values()].filter((pr) => pr.branch === branch && pr.state === 'OPEN');
      return [at, { id: 'R_1', parent: null, pullRequests: { nodes: nodes.map((pr) => ({ url: `https://github.com/${repository}/pull/${pr.number}`, createdAt: new Date(pr.opened).toISOString(), headRepository: { id: 'R_1' } })) } }];
    });
    return { data: Object.fromEntries([...each, ...found]), errors };
  }

  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://github');
    const { pathname } = url;
    if (pathname === '/graphql' && process.env.LOOK_GITHUB === 'down') return response.writeHead(502).end();
    if (pathname.startsWith('/repos/') && !pathname.startsWith(`/repos/${repository}/`)) {
      const said = await skills.answer(pathname, isLive(request.headers.authorization));
      return response.writeHead(said === undefined ? 404 : 200).end(said);
    }
    if (skills.isGit(pathname)) return skills.serveGit(request, response, url);
    if (pathname !== '/graphql') return response.writeHead(404).end();
    let body = '';
    for await (const part of request.setEncoding('utf8')) body += part;
    if (!isLive(request.headers.authorization)) return response.writeHead(401).end();
    response.setHeader('content-type', 'application/json');
    response.end(JSON.stringify(graphql(JSON.parse(body))));
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const close = () => {
    server.closeAllConnections();
    skills.clean();
    return new Promise((done) => server.close(done));
  };
  return { url: `http://127.0.0.1:${server.address().port}`, close };
}

export const serve = async (folder) => (await open(folder)).url;
