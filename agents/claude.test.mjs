import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { after, test } from 'node:test';
import { until } from '../scripts/until.mjs';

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
  const looks = {};
  export const getSessionInfo = async (session, { dir } = {}) => {
    const customTitle = [session, dir, process.env.CLAUDE_CONFIG_DIR].join(' ');
    looks[session] = (looks[session] ?? 0) + 1;
    process.stderr.write('looked ');
    if (session === 'none') return undefined;
    if (session === 'unnamed' || (session === 'late' && looks.late < 14)) return {};
    return { customTitle };
  };
  const said = {
    whole: ['h-1', 'h-2'],
    compacted: ['h-2'],
    empty: [],
  };
  export const getSessionMessages = async (session, { includeSystemMessages }) => {
    if (session === 'broken') throw new Error('it is not JSON');
    if (session === 'home') return [{ type: 'user', uuid: process.env.CLAUDE_CONFIG_DIR }];
    const all = (said[session] ?? []).map((uuid) => ({ type: 'user', uuid }));
    return session === 'compacted' && includeSystemMessages ? [{ type: 'system', uuid: 's' }, ...all] : all;
  };
  export const query = ({ options }) => ({
    accountInfo: async () => {
      if (options.resume === 'broken') throw new Error('it crashed');
      if (options.resume === 'gone') {
        throw Object.assign(new Error('no such session'), { startupFailureReason: 'resume_target_not_found' });
      }
      return options;
    },
    supportedModels: async () => [],
    supportedCommands: async () => options.model === 'hangs' ? new Promise(() => {}) : [
      { name: 'init', description: '', builtin: true },
      { name: 'acme-skills:ship', description: JSON.stringify(options) },
    ],
    close: () => {
      if (options.model === 'hangs') process.stderr.write('closed');
      options.closes?.();
    },
    async return() {
      if (options.model !== 'exits late') return;
      await new Promise((resolve) => setTimeout(resolve, 100));
      process.stdout.write(JSON.stringify({ method: 'exited' }) + String.fromCharCode(10));
    },
    cancelAsyncMessage: async (handover) => handover === 'unread',
    async backgroundTasks(id) {
      if (id === 'off') throw new Error('background tasks are off');
      return id.startsWith('command');
    },
    async setModel(model) {
      if (model === 'refused') throw new Error('no such model');
      if (model === 'dies') throw options.dies();
    },
    async *[Symbol.asyncIterator]() {
      if (options.resume === 'dies') {
        throw await new Promise((resolve) => (options.dies = () => (resolve(new Error('killed')), new Error('killed'))));
      }
      if (options.resume === 'streams') yield* JSON.parse(process.env.STREAMS).map((event) => (event.isReplay ? event : { type: 'stream_event', event }));
      if (options.resume === 'strays') void Promise.reject(new Error('nobody looked at this'));
      if (options.resume === 'plans') {
        for (const input of JSON.parse(process.env.PLANS)) await options.hooks.Stop[0].hooks[0](input);
      }
      if (options.resume?.startsWith('runs')) {
        const says = (type, block, parent_tool_use_id = null) => ({ type, parent_tool_use_id, message: { content: [block] } });
        yield says('assistant', { type: 'tool_use', id: 'done' });
        yield says('user', { type: 'tool_result', tool_use_id: 'done' });
        yield says('assistant', { type: 'tool_use', id: 'a-subagents' }, 'done');
        for (const id of options.resume.split(' ').slice(1)) yield says('assistant', { type: 'tool_use', id });
        yield { type: 'system', subtype: 'all_said' };
        return await new Promise((resolve) => (options.closes = resolve));
      }
      if ([options.resume, options.model].includes('stays')) return await new Promise((resolve) => (options.closes = () => setTimeout(resolve, 50)));
      yield { type: 'result', subtype: 'success', result: JSON.stringify(options) };
    },
  });
`);
library('@modelcontextprotocol/sdk', { './server/index.js': './none.js', './types.js': './none.js' });
put('node_modules/@modelcontextprotocol/sdk/none.js',
  'export class Server { setRequestHandler() {} } export const CallToolRequestSchema = 0, ListToolsRequestSchema = 0;');
copyFileSync(new URL('claude.mjs', import.meta.url), join(folder, 'claude.mjs'));

const claude_code = '/usr/bin/claude';

async function given(env, params, cwd = undefined) {
  return (await asked(env, 'inspect', params, cwd)).account;
}

async function asked(env, method, params, cwd = undefined) {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    cwd,
    env: { PATH: process.env.PATH, ...env },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  sidecar.stdin.write(JSON.stringify({ id: 1, method, params: { claude_code, ...params } }) + '\n');
  for await (const line of createInterface({ input: sidecar.stdout })) {
    sidecar.stdin.end();
    const { result, error } = JSON.parse(line);
    assert.equal(error, undefined);
    return result;
  }
}

const withoutWhatMacOSAdds = ({ __CF_USER_TEXT_ENCODING: added, ...env }) => env;
test('a session says what it heard, and whether it would show the rest', async () => {
  const ask = (session, handovers, more) => asked({}, 'what_it_heard', { session, handovers, ...more });
  assert.deepEqual(await ask('whole', ['h-2', 'h-9']), { has: ['h-2'], would_show_the_rest: true });
  assert.deepEqual(await ask('compacted', ['h-1']), { has: [], would_show_the_rest: false });
  assert.deepEqual(await ask('compacted', ['h-9'], { last_known: 'h-2' }), { has: [], would_show_the_rest: true });
  assert.deepEqual(await ask('empty', ['h-1']), { has: [], would_show_the_rest: true });
  assert.deepEqual(await ask('none', ['h-1']), { has: null });
  assert.deepEqual((await ask('home', ['/account'], { config_dir: '/account' })).has, ['/account']);
  await assert.rejects(ask('broken', ['h-1']), /it is not JSON/);
});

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
  const { MCP_TIMEOUT, DISABLE_AUTOUPDATER, ...rest } = withoutWhatMacOSAdds(env);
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

test('settings on the device or in the repository cannot make another account pay', async () => {
  const plan = await given({}, { on_plan: true });
  assert.equal(plan.settings.apiKeyHelper, '');
  for (const name of ['ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN', 'CLAUDE_CODE_USE_BEDROCK']) {
    assert.equal(plan.settings.env[name], '', name);
  }
  const key = await given({}, { api_key: 'picked' });
  assert.equal(key.settings.env.ANTHROPIC_API_KEY, 'picked');
  assert.equal(key.settings.env.ANTHROPIC_AUTH_TOKEN, '');
});

test('what a person set up for themselves stays out, but not what keeps their files, their rules or their way in', async () => {
  const kept = {
    cleanupPeriodDays: 365,
    autoMemoryEnabled: false,
    proxyAuthHelper: 'own-proxy',
  };
  const setUp = { apiKeyHelper: 'own-key', awsAuthRefresh: 'own-aws', modelOverrides: { sonnet: 'arn' } };
  const preferences = {
    model: 'opus',
    outputStyle: 'Pirate',
    enabledPlugins: { 'mine@home': true },
    hooks: { Stop: [{ hooks: [{ type: 'command', command: 'mine' }] }] },
  };
  const variables = { NODE_EXTRA_CA_CERTS: '/own.pem', DISABLE_TELEMETRY: '1' };
  put('personal/settings.json', JSON.stringify({
    ...kept,
    ...setUp,
    ...preferences,
    permissions: { allow: ['Bash'], deny: ['Read(~/.ssh/**)'] },
    env: { ...variables, AWS_REGION: 'eu-west-1', CLAUDE_CODE_USE_BEDROCK: '1' },
  }));
  const config_dir = join(folder, 'personal');
  const permissions = { deny: ['Read(~/.ssh/**)'] };

  const thread = { PORT: '4100', AWS_REGION: 'of the thread' };
  const there = await given({}, { as_it_is: true, config_dir, env: thread });
  assert.deepEqual(there.settingSources, ['project', 'local']);
  const { claudeMdExcludes: _, ...settings } = there.settings;
  assert.deepEqual(settings, { ...kept, ...setUp, permissions });
  assert.partialDeepStrictEqual(there.env, { ...variables, ...thread, CLAUDE_CODE_USE_BEDROCK: '1' });

  for (const picked of [{ api_key: 'picked' }, { on_plan: true }]) {
    const { settingSources, settings: { env: _, claudeMdExcludes: __, ...settings }, env } = await given({}, { ...picked, config_dir });
    assert.deepEqual(settingSources, ['project', 'local']);
    assert.deepEqual(settings, { ...kept, permissions, apiKeyHelper: '' });
    assert.partialDeepStrictEqual(env, variables);
    assert.deepEqual([env.AWS_REGION, env.CLAUDE_CODE_USE_BEDROCK], [undefined, undefined]);
  }
});

test("in meh's own folder a person's rules and connection still count, but not where they keep an agent's memory", async () => {
  put('theirs/settings.json', JSON.stringify({
    autoMemoryDirectory: '~/notes',
    autoMemoryEnabled: false,
    customHeadersHelper: 'own-headers',
    permissions: { deny: ['Read(~/.ssh/**)'] },
    env: { NODE_EXTRA_CA_CERTS: '/own.pem' },
  }));
  put('ours/settings.json', JSON.stringify({ cleanupPeriodDays: 1, permissions: { deny: ['Bash'] } }));
  const [settings_from, config_dir] = ['theirs', 'ours'].map((name) => join(folder, name));
  const { settingSources, settings: { env: _, claudeMdExcludes: __, ...settings }, env } = await given({}, { on_plan: true, settings_from, config_dir });
  assert.deepEqual(settingSources, ['project', 'local']);
  assert.deepEqual(settings, { autoMemoryEnabled: false, permissions: { deny: ['Read(~/.ssh/**)'] }, apiKeyHelper: '' });
  assert.equal(env.NODE_EXTRA_CA_CERTS, '/own.pem');
  assert.equal(env.CLAUDE_CONFIG_DIR, config_dir);
  const there = await given({}, { as_it_is: true, config_dir: settings_from });
  assert.equal(there.settings.autoMemoryDirectory, '~/notes', 'their memory stays where it is');
});

test("variables beside a person's folder count too", async () => {
  put('at-home/.claude.json', JSON.stringify({ env: { NODE_EXTRA_CA_CERTS: '/beside.pem' } }));
  const HOME = join(folder, 'at-home');
  const { env } = await given({ HOME }, { on_plan: true, settings_from: join(HOME, '.claude'), config_dir: join(folder, 'ours') });
  assert.equal(env.NODE_EXTRA_CA_CERTS, '/beside.pem');
});

test("a person's own file still counts when it has what Claude Code reads nowhere else", async () => {
  put('company/settings.json', JSON.stringify({ customHeadersHelper: 'own-headers' }));
  const { settingSources } = await given({}, { as_it_is: true, config_dir: join(folder, 'company') });
  assert.deepEqual(settingSources, ['user', 'project', 'local']);
});

test("a person's own instructions stay out when their file counts, and nothing else is left out for them", async () => {
  put('company/settings.json', JSON.stringify({ customHeadersHelper: 'own-headers' }));
  put('home/settings.json', '{}');
  const excludedFor = async (account) => (await given({}, { as_it_is: true, folder: '/work/api', config_dir: join(folder, account) })).settings.claudeMdExcludes;
  const theirs = (excluded) => excluded.filter((pattern) => pattern.startsWith(`${folder}/`)).sort();
  const files = ['AGENTS.md', 'CLAUDE.md', 'rules/**'].map((file) => join(folder, 'company', file));
  assert.deepEqual(theirs(await excludedFor('company')), files);
  assert.deepEqual(theirs(await excludedFor('home')), []);
});

test('instructions in every folder above the one a thread runs in stay out, also behind a link', async () => {
  const excludedIn = async (at) => (await given({}, { as_it_is: true, folder: at })).settings.claudeMdExcludes;
  const files = ['CLAUDE.md', 'CLAUDE.local.md', 'AGENTS.md', 'AGENTS.local.md', '.claude/CLAUDE.md', '.claude/AGENTS.md', '.claude/rules/**'];
  const inEach = (...folders) => folders.flatMap((above) => files.map((file) => join(above, file))).sort();
  assert.deepEqual((await excludedIn('/home/ann (work)/[a]/api')).sort(), inEach('/home/ann ?work?/?a?', '/home/ann ?work?', '/home', '/'));

  put('linked/real/api/calc.py', '');
  symlinkSync(join(folder, 'linked/real'), join(folder, 'linked/link'));
  const excluded = await excludedIn(join(folder, 'linked/link/api'));
  for (const above of [join(folder, 'linked/link'), realpathSync(join(folder, 'linked/real'))]) {
    for (const file of inEach(above)) assert(excluded.includes(file), file);
  }
  assert(!excluded.some((pattern) => pattern.includes('/api/')), "the repository's own stay");
});

test('nothing meh passes can be read on the command line', async () => {
  for (const account of [{ as_it_is: true }, { on_plan: true }, { api_key: 'picked' }]) {
    const { settingsDelivery, mcpServersDelivery } = await given({}, account);
    assert.deepEqual([settingsDelivery, mcpServersDelivery], ['initialize', 'initialize']);
  }
});

test('settings on the device or in the repository cannot send an account to another address', async () => {
  const its_own = 'https://api.anthropic.com';
  for (const picked of [{ on_plan: true }, { api_key: 'picked' }, { as_it_is: true, on_plan: true }]) {
    const thread = await given(everyWay, picked);
    assert.equal(thread.env.ANTHROPIC_BASE_URL, undefined);
    assert.equal(thread.env.ANTHROPIC_UNIX_SOCKET, undefined);
    assert.equal(thread.settings.env.ANTHROPIC_BASE_URL, its_own);
  }
});

test("a provider's key goes to the provider, and nothing else pays or answers", async () => {
  const provider = {
    ANTHROPIC_BASE_URL: 'https://models.acme.dev/api',
    ANTHROPIC_AUTH_TOKEN: 'picked',
    ANTHROPIC_DEFAULT_HAIKU_MODEL: 'anthropic/claude-haiku-5.5',
  };
  const { env, settings } = await given({ ...everyWay, ...session }, { provider });
  assert.partialDeepStrictEqual(env, provider);
  assert.partialDeepStrictEqual(settings.env, { ...provider, ANTHROPIC_API_KEY: '', CLAUDE_CODE_OAUTH_TOKEN: '' });
  assert.equal(env.ANTHROPIC_API_KEY, undefined);
  assert.equal(settings.apiKeyHelper, '');
});

test("a provider gets the header it asks for, beside the person's own", async () => {
  const provider = { ANTHROPIC_AUTH_TOKEN: 'picked', ANTHROPIC_CUSTOM_HEADERS: 'x-acme-session: mehs' };
  const alone = await given(everyWay, { provider });
  assert.equal(alone.settings.env.ANTHROPIC_CUSTOM_HEADERS, 'x-acme-session: mehs');
  const ANTHROPIC_CUSTOM_HEADERS = 'x-team: api\nX-Acme-Session: theirs\nAuthorization: Bearer theirs';
  const { settings } = await given({ ...everyWay, ANTHROPIC_CUSTOM_HEADERS }, { provider });
  assert.equal(settings.env.ANTHROPIC_CUSTOM_HEADERS, 'x-team: api\nx-acme-session: mehs');
});

test('in a sandbox an account goes to the address meh gave it', async () => {
  const inside = { ANTHROPIC_BASE_URL: 'http://api.anthropic.com' };
  const { settings } = await given(everyWay, { api_key: 'placeholder', env: inside });
  assert.equal(settings.env.ANTHROPIC_BASE_URL, inside.ANTHROPIC_BASE_URL);
  assert.equal(settings.env.ANTHROPIC_API_KEY, 'placeholder');
});

test("the project's shared skills keep their names, as those of another folder", async () => {
  put('shared/.claude/skills/ship/SKILL.md', 'Ship it');
  const shared = join(folder, 'shared');
  const { additionalDirectories, plugins } = await given({}, { skills: ['/skills/acme', shared] });
  assert.deepEqual(additionalDirectories, [shared]);
  assert.deepEqual(plugins.map(({ path }) => path), ['/skills/acme']);
});

test('looking for skills in a repository runs none of its hooks and is as careful with the account', async () => {
  const { skills } = await asked(everyWay, 'skills_in', { as_it_is: true, on_plan: true, folder: '/work/api', skills: ['/skills/acme'], within_ms: 5000 });
  assert.deepEqual(skills.map(({ name }) => name), ['acme-skills:ship'], "not Claude Code's own");
  const { cwd, settings, plugins, strictMcpConfig } = JSON.parse(skills[0].about);
  assert.equal(cwd, '/work/api');
  assert.equal(settings.disableAllHooks, true);
  assert.equal(settings.env.ANTHROPIC_BASE_URL, 'https://api.anthropic.com');
  assert.deepEqual(plugins, [{ type: 'local', path: '/skills/acme', skipMcpDiscovery: true }]);
  assert.equal(strictMcpConfig, true);
});

test('looking for skills runs no command a repository set up for signing in', async () => {
  const { skills } = await asked({}, 'skills_in', { as_it_is: true, folder: '/work/api', within_ms: 5000 });
  const { settings } = JSON.parse(skills[0].about);
  for (const name of ['apiKeyHelper', 'proxyAuthHelper', 'awsAuthRefresh', 'awsCredentialExport', 'gcpAuthRefresh']) {
    assert.equal(settings[name], '', name);
  }
});

test('a Claude Code that never lists its skills is closed', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { stdio: 'pipe' });
  const params = { claude_code, as_it_is: true, model: 'hangs', within_ms: 50 };
  sidecar.stdin.write(JSON.stringify({ id: 1, method: 'skills_in', params }) + '\n');
  const closed = once(sidecar.stderr, 'data');
  const [line] = await once(createInterface({ input: sidecar.stdout }), 'line');
  assert.match(JSON.parse(line).error.message, /took too long/);
  assert.equal(String(await closed), 'closed');
  sidecar.stdin.end();
});

const proxiesOf = ({ settings }) =>
  Object.fromEntries(Object.entries(settings.env).filter(([name]) => /_PROXY$/i.test(name) && !/^NO_/i.test(name)));
const everyProxy = (https, http = '', all = '') => ({
  HTTPS_PROXY: https, https_proxy: https, HTTP_PROXY: http, http_proxy: http, ALL_PROXY: all, all_proxy: all,
});

test("a repository cannot put a proxy of its own in between, but the person's keeps working", async () => {
  const key = { api_key: 'picked', config_dir: join(folder, 'account') };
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

  const plan = { as_it_is: true, on_plan: true };
  const usual = await given({ CLAUDE_CONFIG_DIR: key.config_dir }, plan);
  assert.deepEqual(proxiesOf(usual), everyProxy('http://settings'));
  put('home/.claude/settings.json', JSON.stringify({ env: { HTTPS_PROXY: 'http://home' } }));
  assert.deepEqual(proxiesOf(await given({ HOME: join(folder, 'home') }, plan)), everyProxy('http://home'));

  put('home/.claude/settings.json', 'not finished {');
  put('home/.claude.json', JSON.stringify({ env: { HTTPS_PROXY: 'http://global' } }));
  assert.deepEqual(proxiesOf(await given({ HOME: join(folder, 'home') }, plan)), everyProxy('http://global'));
});

test("a proxy in the shell works without http://, as in Claude Code itself", async () => {
  const key = { api_key: 'picked', config_dir: join(folder, 'bare') };
  assert.deepEqual(proxiesOf(await given({ HTTPS_PROXY: 'me:secret@proxy:8080' }, key)),
    everyProxy('http://me:secret@proxy:8080'));
  assert.deepEqual(proxiesOf(await given({ HTTPS_PROXY: 'socks5://proxy' }, key)), everyProxy('socks5://proxy'));
});

test("curl and wget still reach localhost when only HTTP_PROXY in capitals is set", async () => {
  const key = { api_key: 'picked', config_dir: join(folder, 'capitals') };
  const { settings } = await given({ HTTP_PROXY: 'http://plain' }, key);
  assert.deepEqual([settings.env.HTTP_PROXY, settings.env.http_proxy], ['http://plain', '']);
  assert.equal('no_proxy' in settings.env, false);
  const { settings: { env } } = await given({ HTTP_PROXY: 'http://plain', NO_PROXY: 'localhost' }, key);
  assert.deepEqual([env.http_proxy, env.no_proxy, env.NO_PROXY], ['http://plain', 'localhost', 'localhost']);
});

test('a repository cannot turn certificate checks off, but the person can', async () => {
  const checks = 'NODE_TLS_REJECT_UNAUTHORIZED';
  const key = { api_key: 'picked', config_dir: join(folder, 'checks') };
  assert.equal((await given({}, key)).settings.env[checks], '');
  assert.equal((await given({ [checks]: '0' }, key)).settings.env[checks], '0');
});

const headersOf = ({ settings }) => settings.env.ANTHROPIC_CUSTOM_HEADERS;

test("a repository cannot add headers, but the person's keep working", async () => {
  const key = { api_key: 'picked', config_dir: join(folder, 'headers') };
  assert.equal(headersOf(await given({}, key)), '');
  const shell = { ANTHROPIC_CUSTOM_HEADERS: 'x-team: shell' };
  assert.equal(headersOf(await given(shell, key)), 'x-team: shell');
  put('headers/.claude.json', JSON.stringify({ env: { ANTHROPIC_CUSTOM_HEADERS: 'x-team: global' } }));
  assert.equal(headersOf(await given(shell, key)), 'x-team: global');
  put('headers/settings.json', JSON.stringify({ env: { ANTHROPIC_CUSTOM_HEADERS: 'x-team: settings\nx-cost: 7:1' } }));
  assert.equal(headersOf(await given(shell, key)), 'x-team: settings\nx-cost: 7:1');
  put('headers/settings.json', JSON.stringify({ env: { ANTHROPIC_CUSTOM_HEADERS: 5 } }));
  assert.equal(headersOf(await given(shell, key)), '5');
  put('headers/settings.json', JSON.stringify({ env: { ANTHROPIC_CUSTOM_HEADERS: '' } }));
  assert.equal(headersOf(await given(shell, key)), '');
});

test("a key in the person's own headers never pays for an account picked in meh", async () => {
  const lines = ['X-Team: a', 'x-api-key: other', '\tX-API-KEY : other', '\u00a0authorization: Bearer other', 'x-api-keys: 2'];
  const shell = { ANTHROPIC_CUSTOM_HEADERS: lines.join('\r\n') };
  const none = join(folder, 'no-headers');
  for (const picked of [{ api_key: 'picked' }, { on_plan: true }, { as_it_is: true, on_plan: true }]) {
    assert.equal(headersOf(await given(shell, { ...picked, config_dir: none })), 'X-Team: a\r\nx-api-keys: 2');
  }
  const billed_by_use = await given(shell, { as_it_is: true });
  assert.deepEqual(Object.keys(billed_by_use.settings), ['claudeMdExcludes']);
  assert.equal(billed_by_use.env.ANTHROPIC_CUSTOM_HEADERS, shell.ANTHROPIC_CUSTOM_HEADERS);
});

test("looking up an account reads no repository's settings, wherever mehd was started", async () => {
  put('repository/.claude/settings.json', '{}');
  const { cwd } = await given({}, { as_it_is: true }, join(folder, 'repository'));
  assert.equal(cwd, realpathSync(folder));
});

test('a plan token on the device keeps paying, whatever else is set up', async () => {
  const { settings } = await given({}, { as_it_is: true, on_plan: true });
  assert.equal(settings.env.ANTHROPIC_API_KEY, '');
  assert.equal('CLAUDE_CODE_OAUTH_TOKEN' in settings.env, false);
  assert.deepEqual(Object.keys((await given({}, { as_it_is: true })).settings), ['claudeMdExcludes']);
});

test('a response is heard when it begins, first says something and ends, and of what it read only the name', async () => {
  const delta = (delta) => ({ type: 'content_block_delta', delta });
  const block = (content_block) => ({ type: 'content_block_start', content_block });
  const heard = [
    { type: 'message_start', message: {} },
    block({ type: 'thinking' }),
    delta({ type: 'thinking_delta', thinking: 'Hm' }),
    delta({ type: 'text_delta', text: 'Hi' }),
    { type: 'message_delta', usage: { output_tokens: 5 } },
    { type: 'message_start', message: {} },
    block({ type: 'tool_use', name: 'Bash' }),
    { type: 'message_delta', usage: { output_tokens: 7 } },
  ];
  const all = heard.toSpliced(7, 0, delta({ type: 'input_json_delta', partial_json: '{}' }), { type: 'content_block_stop' })
    .toSpliced(3, 0, delta({ type: 'thinking_delta', thinking: 'mm' }), delta({ type: 'signature_delta', signature: 'x' }))
    .toSpliced(2, 0, delta({ type: 'thinking_delta', thinking: '' }));
  const read = { type: 'user', uuid: 'h-1', isReplay: true };
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    stdio: ['pipe', 'pipe', 'inherit'], env: { ...process.env, STREAMS: JSON.stringify([{ ...read, message: { content: 'a big picture' } }, ...all]) },
  });
  const params = { claude_code, folder: '/repo', run: 1, thread: 'one', resume: 'streams', as_it_is: true };
  sidecar.stdin.write(JSON.stringify({ id: 1, method: 'start', params }) + '\n');
  const came = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { method, params } = JSON.parse(line);
    if (method === 'closed') sidecar.stdin.end();
    if (method === 'message' && params.message.type !== 'result') came.push(params.message.event ?? params.message);
  }
  assert.deepEqual(came, [read, ...heard]);
});

test('only a message Claude Code has not read is given back', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { stdio: ['pipe', 'pipe', 'inherit'] });
  const ask = (id, method, params) => sidecar.stdin.write(JSON.stringify({ id, method, params: { run: 1, ...params } }) + '\n');
  ask(1, 'start', { claude_code, folder: '/repo', thread: 'one', resume: 'stays', as_it_is: true });
  const given = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { id, result } = JSON.parse(line);
    if (!id) continue;
    if (id > 1) given.push(result);
    if (id === 1) ask(2, 'give_back', { handover: 'unread' });
    else if (id === 2) ask(3, 'give_back', { handover: 'read' });
    else sidecar.stdin.end();
  }
  assert.deepEqual(given, [{ is_back: true }, { is_back: false }]);
});

test('what runs moves to the background only if all of it can', async () => {
  const hasMoved = async (resume) => {
    const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { stdio: ['pipe', 'pipe', 'inherit'] });
    const ask = (id, method, params) => sidecar.stdin.write(JSON.stringify({ id, method, params: { run: 1, ...params } }) + '\n');
    ask(1, 'start', { claude_code, folder: '/repo', thread: 'one', resume, as_it_is: true });
    for await (const line of createInterface({ input: sidecar.stdout })) {
      const { id, params, result } = JSON.parse(line);
      if (params?.message?.subtype === 'all_said') ask(2, 'move_to_background');
      if (id !== 2) continue;
      sidecar.stdin.end();
      return result.has_moved;
    }
  };
  const cases = { runs: false, 'runs command': true, 'runs command command-2': true, 'runs command other': false, 'runs off': false };
  const moved = await Promise.all(Object.keys(cases).map(async (resume) => [resume, await hasMoved(resume)]));
  assert.deepEqual(Object.fromEntries(moved), cases);
});

test('a thread that could not start says if its session is gone, and can be started again', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { stdio: ['pipe', 'pipe', 'inherit'] });
  const start = (id, resume) =>
    sidecar.stdin.write(JSON.stringify({ id, method: 'start', params: { claude_code, folder: '/repo', run: id, thread: 'one', resume, as_it_is: true } }) + '\n');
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

test('a message that did not get through says if Claude Code is still there', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  let id = 0;
  const ask = (method, params) => sidecar.stdin.write(JSON.stringify({ id: ++id, method, params: { run: 1, thread: 'one', ...params } }) + '\n');
  const send = (model) => ask('send', { content: [], model });
  ask('start', { claude_code, folder: '/repo', resume: 'dies', as_it_is: true });
  const next = [() => send('refused'), () => send('dies'), () => send(undefined), () => sidecar.stdin.end()];
  const errors = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { method, error } = JSON.parse(line);
    if (method) continue;
    errors.push(error);
    next.shift()();
  }
  const gone = { code: -32001, message: 'that thread is not running' };
  assert.deepEqual(errors, [undefined, { message: 'no such model' }, gone, gone]);
});

test('a thread only has one Claude Code: the next one starts once the one before is gone', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const start = (run, thread) => sidecar.stdin.write(JSON.stringify({ id: run, method: 'start', params: { run, thread, claude_code, folder: '/repo', resume: 'stays', as_it_is: true } }) + '\n');
  start(1, 'one');
  start(2, 'two');
  const said = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { id, method, params } = JSON.parse(line);
    if (method && method !== 'closed') continue;
    said.push(method ? `${params.run} closed` : `${id} started`);
    if (said.length === 2) start(3, 'one');
    if (said.length === 4) sidecar.stdin.end();
  }
  assert.deepEqual(said.slice(0, 4), ['1 started', '2 started', '1 closed', '3 started']);
});

test('trouble in one thread never ends the others', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH },
    stdio: ['pipe', 'pipe', 'ignore'],
  });
  const start = (run, resume) => sidecar.stdin.write(JSON.stringify({ id: run, method: 'start', params: { run, thread: run, claude_code, folder: '/repo', resume, as_it_is: true } }) + '\n');
  start(1, 'stays');
  const said = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { id, method, params } = JSON.parse(line);
    if (method && method !== 'closed') continue;
    said.push(method ? `${params.run} closed` : `${id} started`);
    if (id === 1) start(2, 'strays');
    if (method) {
      sidecar.stdin.write('{"id": 3, "method\n');
      start(4, 'stays');
    }
    if (id === 4) sidecar.stdin.end();
  }
  assert.deepEqual(said.slice(0, 4), ['1 started', '2 started', '2 closed', '4 started']);
});

test('a start that is stopped before Claude Code runs never runs it', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const tell = (message) => sidecar.stdin.write(JSON.stringify(message) + '\n');
  const start = (run) => tell({ id: run, method: 'start', params: { run, thread: 'one', claude_code, folder: '/repo', resume: 'stays', as_it_is: true } });
  start(1);
  const said = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { id, method, params, error } = JSON.parse(line);
    if (!method && !id) continue;
    said.push(method ? `${params.run} ${method}` : `${id} ${error?.message ?? 'started'}`);
    if (said.length === 1) {
      start(2);
      tell({ method: 'stop', params: { run: 2 } });
    }
    if (said.at(-1).startsWith('2 ')) start(3);
    if (said.at(-1).startsWith('3 ')) sidecar.stdin.end();
  }
  assert.deepEqual(said, ['1 started', '1 closed', '2 that thread is not running', '3 started']);
});

test('what Claude Code goes on with by itself is told, also what it only kept on disk', async () => {
  const [a, b, c] = ['a', 'b', 'c'].map((id) => ({ id, prompt: id }));
  put('repo/.claude/scheduled_tasks.json', JSON.stringify({ tasks: [b, c] }));
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH, PLANS: JSON.stringify([{ session_crons: [a, b] }, {}, { session_crons: [] }]) },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  sidecar.stdin.write(JSON.stringify({ id: 1, method: 'start', params: { run: 1, thread: 'one', claude_code, resume: 'plans', as_it_is: true, folder: join(folder, 'repo'), tools: [], program: 'meh' } }) + '\n');
  const told = [];
  const found = [];
  for await (const line of createInterface({ input: sidecar.stdout })) {
    const { method, params } = JSON.parse(line);
    if (method === 'wake_ups') told.push(params.wake_ups);
    if (method === 'on_disk') found.push(params.wake_ups);
    if (method === 'closed') sidecar.stdin.end();
  }
  const [bOnDisk, cOnDisk] = [b, c].map((job) => ({ ...job, on_disk: true }));
  assert.deepEqual(told, [[a, b, cOnDisk], [bOnDisk, cOnDisk]], 'an older one that says nothing about it is no news');
  assert.deepEqual(found.at(-1), [bOnDisk, cOnDisk], 'a turn you stopped has no Stop hook');
});

put('no-waits.mjs', 'globalThis.setTimeout = (then) => setImmediate(then);');
const FOR_ONE_TOO_MANY_MS = 100;

async function titles(threads, looksByTheEndOfEachTurn) {
  const sidecar = spawn(process.execPath, ['--import', join(folder, 'no-waits.mjs'), join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH, CLAUDE_CONFIG_DIR: '/usual' },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  let looks = 0;
  sidecar.stderr.setEncoding('utf8').on('data', (text) => (looks += text.split(' ').length - 1));
  const found = [];
  const replies = new Map();
  createInterface({ input: sidecar.stdout }).on('line', (line) => {
    const { id, method, params } = JSON.parse(line);
    if (method === 'title') found.push([params.run, params.title]);
    replies.get(id)?.();
  });
  const ask = (method, params) => new Promise((resolve) => {
    const id = replies.size + 1;
    replies.set(id, resolve);
    sidecar.stdin.write(JSON.stringify({ id, method, params }) + '\n');
  });
  const model = 'stays';
  await Promise.all(threads.map((params) => ask('start', { claude_code, folder: '/repo', model, ...params })));
  for (const byThen of looksByTheEndOfEachTurn) {
    await Promise.all(threads.map(({ run }) => ask('send', { run, handover: 'h', content: 'Go', model })));
    await until(() => looks, { is: (seen) => seen >= byThen });
  }
  await new Promise((resolve) => setTimeout(resolve, FOR_ONE_TOO_MANY_MS));
  sidecar.stdin.end();
  await once(sidecar, 'close');
  return { found: Object.fromEntries(found), told: found.length, looks };
}

test("a thread gets the name Claude Code gave it, from its own account's folder, before Claude says anything", async () => {
  const { found, looks } = await titles([
    { run: 'one', thread: 'one', session: 's1', config_dir: '/work' },
    { run: 'two', thread: 'two', resume: 's2' },
    { run: 'three', thread: 'three', session: 's3', config_dir: '/home' },
  ], [3, 3]);
  assert.deepEqual(found, { one: 's1 /repo /work', two: 's2 /repo /usual', three: 's3 /repo /home' });
  assert.equal(looks, 3, 'nobody looks again for a name that was found');
});

test('a name that comes late is found, and told once', async () => {
  const { found, told, looks } = await titles([{ run: 'one', thread: 'one', session: 'late' }], [14]);
  assert.deepEqual([found, told, looks], [{ one: 'late /repo /usual' }, 1, 14]);
});

test('a name that never comes is looked for a few times in the first turns, and then no more', async () => {
  const unnamed = [{ run: 'one', thread: 'one', session: 'unnamed' }];
  assert.deepEqual(await titles(unnamed, [16]), { found: {}, told: 0, looks: 16 });
  assert.deepEqual(await titles(unnamed, [16, 32, 48, 48, 48]), { found: {}, told: 0, looks: 48 });
});

test('a thread has only stopped once Claude Code has exited', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { env: { PATH: process.env.PATH } });
  const ask = (id, method, params) => JSON.stringify({ id, method, params: { run: 'one', ...params } }) + '\n';
  const lines = createInterface({ input: sidecar.stdout });
  sidecar.stdin.write(ask(1, 'start', { claude_code, folder: '/repo', thread: 'one', resume: 'stays', model: 'exits late' }));
  await once(lines, 'line');
  sidecar.stdin.write(ask(2, 'stop'));
  const told = [];
  for await (const line of lines) {
    const { id, method } = JSON.parse(line);
    told.push(method ?? id);
    if (id === 2) sidecar.stdin.end();
  }
  assert.deepEqual(told, ['exited', 'closed', 2]);
});

test('nobody looks for the name of a thread that stopped', async () => {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], { env: { PATH: process.env.PATH } });
  let looks = '';
  sidecar.stderr.setEncoding('utf8').on('data', (text) => (looks += text));
  const ask = (id, method, params) => JSON.stringify({ id, method, params: { run: 'one', ...params } }) + '\n';
  const lines = createInterface({ input: sidecar.stdout });
  sidecar.stdin.write(ask(1, 'start', { claude_code, folder: '/repo', thread: 'one', session: 's1', model: 'stays' }));
  await once(lines, 'line');
  sidecar.stdin.write(ask(2, 'send', { handover: 'h', content: 'Go', model: 'stays' }) + ask(3, 'stop'));
  await new Promise((resolve) => setTimeout(resolve, 700));
  sidecar.stdin.end();
  await once(sidecar, 'close');
  assert.equal(looks, '');
});

test("a thread that has a name doesn't have Claude Code make one", async () => {
  const { found, looks } = await titles([{ run: 'one', thread: 'one', session: 's1', title: 'Mine' }], [0]);
  assert.deepEqual([found, looks], [{}, 0]);
  assert.equal((await given({}, { title: 'Mine' })).title, 'Mine');
  assert.equal((await given({}, {})).title, undefined);
});

const itsOwn = { type: 'preset', preset: 'claude_code' };

test("Claude Code's own prompt stays as it is", async () => {
  const thread = await given({}, { instructions: 'Be brief.', system: 'Be brief.' });
  assert.deepEqual(thread.systemPrompt, itsOwn);
});

test('Claude Code says what it reads, and nothing else is asked of it that way', async () => {
  const { extraArgs } = await given({}, { extraArgs: { 'append-system-prompt': 'Be brief.' } });
  assert.deepEqual(extraArgs, { 'replay-user-messages': null });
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
  assert.deepEqual(withoutWhatMacOSAdds(env), { ...own, MCP_TIMEOUT: '120000', DISABLE_AUTOUPDATER: '1' });
});
