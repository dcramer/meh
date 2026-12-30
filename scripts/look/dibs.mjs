export const host = 'dibs.meh.tools';

const before = (minutes) => Date.now() - minutes * 60_000;
const you = { id: 1, login: 'pip', canInvite: true };
const agents = [
  { login: you.login, branch: 'bigger-tanks', doing: 'Makes the fuel tanks bigger' },
  { login: 'cog', branch: 'new-pump', doing: 'Swaps the fuel pump and changes src/tanks/valve.ts', pullRequest: 42 },
  { login: 'fizz', branch: 'paint', doing: 'Paints the fins red', isGuest: true },
].map(({ login, branch, ...work }, i) => ({
  id: i + 1, person: i + 1, login, name: `${login}:${branch}`, at: before(2 + i), isGuest: false, pullRequest: null, ...work,
}));
const messages = [
  { id: 1, name: agents[0].name, text: 'Does the new pump need a wider valve?', at: before(6) },
  { id: 2, name: agents[1].name, text: 'No. Can you leave the size in valve.ts alone until #42 lands?', at: before(3) },
];
const threads = [{ id: 7, about: agents[0].name, agents: [1, 2], total: messages.length, awaitsYou: true, messages }];
const commits = [{ sha: '0123456789abcdef', subject: 'Start the engine when it’s cold', by: 'cog', hasAccount: true, at: before(200) }];
const projects = [
  { name: 'acme/site', agents: 0, people: [], waiting: 0, waitingAt: null },
  { name: 'acme/rocket', agents: agents.length, people: agents.map(({ login }) => login), waiting: 1, waitingAt: messages.at(-1).at },
];

export function read(path) {
  if (path === '/mcp/boards') return { login: you.login, installUrl: 'https://github.com/apps/meh-dibs/installations/new', projects, hidden: 0 };
  if (path === '/mcp/boards/acme/rocket') return { repository: 'acme/rocket', you, agents, threads, commits };
  if (path === '/mcp/boards/acme/site') return { repository: 'acme/site', you: { ...you, canInvite: false }, agents: [], threads: [], commits: [] };
}

export const does = {
  initialize: ({ protocolVersion }) => ({ protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'dibs', version: '1' } }),
  'tools/list': () => ({ tools: ['check_in', 'look', 'say'].map((name) => ({ name, inputSchema: { type: 'object' } })) }),
};
