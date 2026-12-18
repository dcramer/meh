import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { after, test } from 'node:test';

const folder = mkdtempSync(join(tmpdir(), 'meh-claude-'));
after(() => rmSync(folder, { recursive: true }));

const put = (path, text) => {
  mkdirSync(dirname(join(folder, path)), { recursive: true });
  writeFileSync(join(folder, path), text);
};
const library = (name, files) => {
  put(`node_modules/${name}/package.json`, JSON.stringify({ name, type: 'module', exports: files }));
};
library('@anthropic-ai/claude-agent-sdk', './sdk.js');
put('node_modules/@anthropic-ai/claude-agent-sdk/sdk.js', `
  export const getSessionInfo = async (session, { dir }) => ({
    customTitle: [session, dir, process.env.CLAUDE_CONFIG_DIR].join(' '),
  });
  export const query = ({ options }) => ({
    accountInfo: async () => {
      if (options.resume === 'broken') throw new Error('it crashed');
      if (options.resume === 'gone') {
        throw Object.assign(new Error('no such session'), { startupFailureReason: 'resume_target_not_found' });
      }
      return options;
    },
    supportedModels: async () => [],
    close() {},
    async *[Symbol.asyncIterator]() {
      yield { type: 'result', subtype: 'success', result: JSON.stringify(options) };
    },
  });
`);
library('@modelcontextprotocol/sdk', { './server/index.js': './none.js', './types.js': './none.js' });
put('node_modules/@modelcontextprotocol/sdk/none.js',
  'export const Server = 0, CallToolRequestSchema = 0, ListToolsRequestSchema = 0;');
copyFileSync(new URL('claude.mjs', import.meta.url), join(folder, 'claude.mjs'));

async function given(env, params, cwd = undefined) {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    cwd,
    env: { PATH: process.env.PATH, ...env },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const claude = { path: '/usr/bin/claude' };
  sidecar.stdin.write(JSON.stringify({ id: 1, method: 'inspect', params: { claude, ...params } }) + '\n');
  for await (const line of createInterface({ input: sidecar.stdout })) {
    sidecar.stdin.end();
    const { result, error } = JSON.parse(line);
    assert.equal(error, undefined);
    return result.account;
  }
}

const everyWay = {
  ANTHROPIC_API_KEY: 'key',
  ANTHROPIC_AUTH_TOKEN: 'token',
  ANTHROPIC_BASE_URL: 'https://gateway.example.com',
  ANTHROPIC_UNIX_SOCKET: '/run/gateway.sock',
  CLAUDE_CODE_OAUTH_TOKEN: 'plan',
  CLAUDE_CODE_USE_BEDROCK: '1',
  CLAUDE_CODE_USE_VERTEX: '1',
  CLAUDE_CODE_USE_FOUNDRY: '1',
  CLAUDE_CODE_SKIP_BEDROCK_AUTH: '1',
  CLAUDE_CODE_API_KEY_HELPER_TTL_MS: '1000',
  AWS_PROFILE: 'work',
};
const session = { CLAUDECODE: '1', CLAUDE_CODE_SESSION_ID: 'one', CLAUDE_CODE_ENTRYPOINT: 'cli' };

test('Claude Code runs just as the device has it set up', async () => {
  const own = { ...everyWay, CLAUDE_CODE_MAX_OUTPUT_TOKENS: '9' };
  const { env, pathToClaudeCodeExecutable } = await given(own, { as_it_is: true });
  assert.equal(pathToClaudeCodeExecutable, '/usr/bin/claude');
  const { MCP_TIMEOUT, DISABLE_AUTOUPDATER, ...rest } = env;
  assert.equal(DISABLE_AUTOUPDATER, '1', 'meh updates it');
  assert.deepEqual(rest, { PATH: process.env.PATH, ...own });
});

test('a session that started mehd is left out, but no way of signing in', async () => {
  const { env } = await given({ ...everyWay, ...session }, { as_it_is: true });
  for (const name in everyWay) assert.equal(env[name], everyWay[name], name);
  for (const name in session) assert.equal(env[name], undefined, name);
});

test('an account picked in meh is the only one used', async () => {
  const subscription = await given({ ...everyWay, ...session }, { config_dir: '/work' });
  assert.equal(subscription.env.CLAUDE_CONFIG_DIR, '/work');
  const key = await given({ ...everyWay, ...session }, { api_key: 'picked' });
  assert.equal(key.env.ANTHROPIC_API_KEY, 'picked');
  for (const { env } of [subscription, key]) {
    assert.notEqual(env.ANTHROPIC_API_KEY, 'key');
    const others = [
      'ANTHROPIC_AUTH_TOKEN', 'ANTHROPIC_BASE_URL', 'ANTHROPIC_UNIX_SOCKET',
      'CLAUDE_CODE_OAUTH_TOKEN', 'CLAUDE_CODE_USE_BEDROCK',
    ];
    for (const name of others) {
      assert.equal(env[name], undefined, name);
    }
  }
});

const claude = { path: '/usr/bin/claude', takes_settings_on_stdin: true };

test('settings on the device or in the repository cannot make another account pay', async () => {
  const plan = await given({}, { claude, on_plan: true });
  assert.equal(plan.settings.apiKeyHelper, '');
  for (const name of ['ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN', 'CLAUDE_CODE_USE_BEDROCK']) {
    assert.equal(plan.settings.env[name], '', name);
  }
  const key = await given({}, { claude, api_key: 'picked' });
  assert.equal(key.settings.env.ANTHROPIC_API_KEY, 'picked');
  assert.equal(key.settings.env.ANTHROPIC_AUTH_TOKEN, '');
  assert.equal(key.settingsDelivery, 'initialize');
});

test('settings on the device or in the repository cannot send an account to another address', async () => {
  const its_own = 'https://api.anthropic.com';
  for (const picked of [{ on_plan: true }, { api_key: 'picked' }, { as_it_is: true, on_plan: true }]) {
    const thread = await given(everyWay, { claude, ...picked });
    assert.equal(thread.env.ANTHROPIC_BASE_URL, undefined);
    assert.equal(thread.env.ANTHROPIC_UNIX_SOCKET, undefined);
    assert.equal(thread.settings.env.ANTHROPIC_BASE_URL, its_own);
  }
});

const proxiesOf = ({ settings }) =>
  Object.fromEntries(Object.entries(settings.env).filter(([name]) => /_PROXY$/i.test(name) && !/^NO_/i.test(name)));
const everyProxy = (https, http = '', all = '') => ({
  HTTPS_PROXY: https, https_proxy: https, HTTP_PROXY: http, http_proxy: http, ALL_PROXY: all, all_proxy: all,
});

test("a repository cannot put a proxy of its own in between, but the person's keeps working", async () => {
  const key = { claude, api_key: 'picked', config_dir: join(folder, 'account') };
  assert.deepEqual(proxiesOf(await given({}, key)), everyProxy(''));
  const shell = { https_proxy: 'http://shell', ALL_PROXY: 'http://all' };
  assert.deepEqual(proxiesOf(await given(shell, key)), everyProxy('http://shell', '', 'http://all'));

  put('account/.claude.json', JSON.stringify({ env: { HTTPS_PROXY: 'http://global' } }));
  assert.deepEqual(proxiesOf(await given(shell, key)), {
    ...everyProxy('http://shell', '', 'http://all'), HTTPS_PROXY: 'http://global',
  });
  put('account/settings.json', '\uFEFF' + JSON.stringify({ env: { HTTPS_PROXY: 'http://settings' } }));
  assert.deepEqual(proxiesOf(await given({}, key)), everyProxy('http://settings'));
  const both = proxiesOf(await given({ HTTPS_PROXY: 'http://shell', HTTP_PROXY: 'http://plain' }, key));
  assert.deepEqual(both, { ...everyProxy('http://settings', 'http://plain'), http_proxy: '' });

  const plan = { claude, as_it_is: true, on_plan: true };
  const usual = await given({ CLAUDE_CONFIG_DIR: key.config_dir }, plan);
  assert.deepEqual(proxiesOf(usual), everyProxy('http://settings'));
  put('home/.claude/settings.json', JSON.stringify({ env: { HTTPS_PROXY: 'http://home' } }));
  assert.deepEqual(proxiesOf(await given({ HOME: join(folder, 'home') }, plan)), everyProxy('http://home'));

  put('home/.claude/settings.json', 'not finished {');
  put('home/.claude.json', JSON.stringify({ env: { HTTPS_PROXY: 'http://global' } }));
  assert.deepEqual(proxiesOf(await given({ HOME: join(folder, 'home') }, plan)), everyProxy('http://global'));
});

test("a proxy in the shell works without http://, as in Claude Code itself", async () => {
  const key = { claude, api_key: 'picked', config_dir: join(folder, 'bare') };
  assert.deepEqual(proxiesOf(await given({ HTTPS_PROXY: 'me:secret@proxy:8080' }, key)),
    everyProxy('http://me:secret@proxy:8080'));
  assert.deepEqual(proxiesOf(await given({ HTTPS_PROXY: 'socks5://proxy' }, key)), everyProxy('socks5://proxy'));
});

test("curl and wget still reach localhost when only HTTP_PROXY in capitals is set", async () => {
  const key = { claude, api_key: 'picked', config_dir: join(folder, 'capitals') };
  const { settings } = await given({ HTTP_PROXY: 'http://plain' }, key);
  assert.deepEqual([settings.env.HTTP_PROXY, settings.env.http_proxy], ['http://plain', '']);
  assert.equal('no_proxy' in settings.env, false);
  const { settings: { env } } = await given({ HTTP_PROXY: 'http://plain', NO_PROXY: 'localhost' }, key);
  assert.deepEqual([env.http_proxy, env.no_proxy, env.NO_PROXY], ['http://plain', 'localhost', 'localhost']);
});

test('a repository cannot turn certificate checks off, but the person can', async () => {
  const checks = 'NODE_TLS_REJECT_UNAUTHORIZED';
  const key = { claude, api_key: 'picked', config_dir: join(folder, 'checks') };
  assert.equal((await given({}, key)).settings.env[checks], '');
  assert.equal((await given({ [checks]: '0' }, key)).settings.env[checks], '0');
});

test("looking up an account reads no repository's settings, wherever mehd was started", async () => {
  put('repository/.claude/settings.json', '{}');
  const { cwd } = await given({}, { as_it_is: true }, join(folder, 'repository'));
  assert.equal(cwd, realpathSync(folder));
});

test("a proxy's password is never put on the command line of an older Claude Code", async () => {
  assert.deepEqual(proxiesOf(await given({}, { on_plan: true })), everyProxy(''));
  const unchecked = await given({ NODE_TLS_REJECT_UNAUTHORIZED: '0', NO_PROXY: 'localhost' }, { on_plan: true });
  assert.deepEqual(proxiesOf(unchecked), everyProxy(''));
  const older = await given({ HTTPS_PROXY: 'http://me:secret@proxy' }, { on_plan: true });
  assert.equal(older.settingsDelivery, 'argv');
  assert.deepEqual(proxiesOf(older), {});
});

test('a plan token on the device keeps paying, whatever else is set up', async () => {
  const { settings } = await given({}, { claude, as_it_is: true, on_plan: true });
  assert.equal(settings.env.ANTHROPIC_API_KEY, '');
  assert.equal('CLAUDE_CODE_OAUTH_TOKEN' in settings.env, false);
  assert.equal((await given({}, { claude, as_it_is: true })).settings, undefined);
});

test('a thread that could not start says if its session is gone, and can be started again', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { stdio: ['pipe', 'pipe', 'inherit'] });
  const start = (id, resume) =>
    sidecar.stdin.write(JSON.stringify({ id, method: 'start', params: { claude, thread: 'one', resume, as_it_is: true } }) + '\n');
  const replies = [];
  start(1, 'gone');
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const reply = JSON.parse(line);
    if (!reply.id) continue;
    replies.push(reply.error ?? reply.result);
    if (replies.length === 1) start(2, 'broken');
    else if (replies.length === 2) start(3);
    else sidecar.stdin.end();
  }
  const gone = { code: -32002, message: 'no such session' };
  assert.deepEqual(replies, [gone, { message: 'it crashed' }, { account: null }]);
});

test('a key is never put on the command line of an older Claude Code', async () => {
  const { env, settings } = await given({}, { api_key: 'picked' });
  assert.equal(settings, undefined);
  assert.equal(env.ANTHROPIC_API_KEY, 'picked');
  assert.equal(env.CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST, '1');
});

async function titles(...threads) {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH, CLAUDE_CONFIG_DIR: '/usual' },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  for (const params of threads) {
    sidecar.stdin.write(JSON.stringify({ id: 1, method: 'start', params: { claude, folder: '/repo', ...params } }) + '\n');
  }
  const found = {};
  let closed = 0;
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { method, params } = JSON.parse(line);
    if (method === 'title') found[params.thread] = params.title;
    if (method === 'closed') closed += 1;
    if (closed === threads.length) setTimeout(() => sidecar.stdin.end(), 100);
  }
  return found;
}

test("a thread gets the name Claude Code gave it, from its own account's folder", async () => {
  const found = await titles(
    { thread: 'one', session: 's1', config_dir: '/work' },
    { thread: 'two', resume: 's2' },
    { thread: 'three', session: 's3', config_dir: '/home' },
  );
  assert.deepEqual(found, { one: 's1 /repo /work', two: 's2 /repo /usual', three: 's3 /repo /home' });
});

test("a thread that has a name doesn't have Claude Code make one", async () => {
  assert.deepEqual(await titles({ thread: 'one', session: 's1', title: 'Mine' }), {});
  assert.equal((await given({}, { title: 'Mine' })).title, 'Mine');
  assert.equal((await given({}, {})).title, undefined);
});

const itsOwn = { type: 'preset', preset: 'claude_code' };

test("Claude Code's own prompt stays as it is", async () => {
  const thread = await given({}, { claude, instructions: 'Be brief.', system: 'Be brief.' });
  assert.deepEqual(thread.systemPrompt, itsOwn);
});

test('an option nobody checked against the terms is refused', () => {
  const source = readFileSync(new URL('claude.mjs', import.meta.url), 'utf8');
  assert.equal(source.match(/\bquery\(/g).length, 1, 'only claudeCode() starts it');
  const [, listed] = /MAY_SET = new Set\(\[(.*?)\]\)/s.exec(source);
  for (const option of ['systemPrompt', 'tools', 'extraArgs', 'agent', 'agents', 'planModeInstructions']) {
    assert.equal(listed.includes(`'${option}'`), false, option);
  }
});

test('a subscription gets no switches but how long to wait for servers and who updates it', async () => {
  const { env } = await given(session, { config_dir: '/work' });
  const own = { PATH: process.env.PATH, CLAUDE_CONFIG_DIR: '/work' };
  assert.deepEqual(env, { ...own, MCP_TIMEOUT: '120000', DISABLE_AUTOUPDATER: '1' });
});
