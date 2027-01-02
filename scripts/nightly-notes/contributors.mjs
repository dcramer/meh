import { execFileSync } from 'node:child_process';

const MOST_ASKED = 100;
const IS_AN_AGENT = /^(noreply@|cursoragent@|\d+\+copilot@)/i;
const IS_A_BOT = /bot(\[bot\])?$/i;
const IS_A_LOGIN = /^[a-z\d][a-z\d-]{0,38}$/i;

const gh = (...args) => JSON.parse(execFileSync('gh', ['api', ...args], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] }));

export function identities(from, cwd, to = 'HEAD') {
  const log = execFileSync('git', ['log', '--no-merges', '--format=%x00%H%x1f%an <%ae>%x1f%(trailers:key=Co-Authored-By,valueonly,separator=%x1f)', `${from}..${to}`, '--'], { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  const all = new Map();
  for (const entry of log.split('\0').slice(1)) {
    const [commit, ...people] = entry.trim().split('\x1f');
    const named = people.flatMap((person) => {
      const [, name, email] = person.match(/^(.*?)\s*<([^<>\s]+)>$/) ?? [];
      return name && !IS_AN_AGENT.test(email) ? [[email.toLowerCase(), name.trim()]] : [];
    });
    for (const [email, name] of new Map(named)) {
      const one = all.get(email) ?? { email, name, commit, commits: 0 };
      one.commits += 1;
      all.set(email, one);
    }
  }
  return [...all.values()].sort((a, b) => b.commits - a.commits).slice(0, MOST_ASKED);
}

function loginsOf(people, ask) {
  const asked = [...new Set(people.map(({ commit }) => commit))].map((commit, at) => `c${at}: object(oid: "${commit}") { ... on Commit { authors(first: 50) { nodes { email user { login } } } } }`);
  const query = `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${asked.join(' ')} } }`;
  const { data } = ask('graphql', '-F', 'owner={owner}', '-F', 'name={repo}', '-f', `query=${query}`);
  const authors = Object.values(data.repository).flatMap((commit) => commit?.authors.nodes ?? []);
  return new Map(authors.flatMap(({ email, user }) => (user && IS_A_LOGIN.test(user.login) ? [[email.toLowerCase(), user.login]] : [])));
}

export function accounts(people, ask = gh) {
  if (!people.length) return [];
  const logins = loginsOf(people, ask);
  const loginByName = new Map(people.filter(({ email }) => logins.has(email)).map(({ email, name }) => [name.toLowerCase(), logins.get(email)]));
  const all = new Map();
  for (const { email, name, commits } of people) {
    const login = logins.get(email) ?? loginByName.get(name.toLowerCase());
    if (IS_A_BOT.test(login ?? '')) continue;
    const key = login ?? name.toLowerCase();
    const one = all.get(key) ?? { login, name, commits: 0 };
    one.commits += commits;
    all.set(key, one);
  }
  return [...all.values()].sort((a, b) => b.commits - a.commits).map(({ login, name }) => (login ? { login } : { name }));
}

export function contributors(people, ask = gh) {
  if (!people.length) return [];
  const team = new Set(ask('repos/{owner}/{repo}/assignees?per_page=100').map(({ login }) => login));
  return accounts(people, ask).filter(({ login }) => !team.has(login));
}
