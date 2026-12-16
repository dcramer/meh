import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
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
  export const query = ({ options }) => ({
    accountInfo: async () => options,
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

async function given(env, params, method = 'inspect') {
  const sidecar = spawn(process.execPath, [join(folder, 'claude.mjs')], {
    env: { PATH: process.env.PATH, ...env },
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const claude = { path: '/usr/bin/claude', is_own: true };
  sidecar.stdin.write(JSON.stringify({ id: 1, method, params: { claude, ...params } }) + '\n');
  for await (const line of createInterface({ input: sidecar.stdout })) {
    sidecar.stdin.end();
    const { result, error } = JSON.parse(line);
    assert.equal(error, undefined);
    return method === 'ask' ? JSON.parse(result) : result.account;
  }
}

const everyWay = {
  ANTHROPIC_API_KEY: 'key',
  ANTHROPIC_AUTH_TOKEN: 'token',
  ANTHROPIC_BASE_URL: 'https://gateway.example.com',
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
  const { MCP_TIMEOUT, ...rest } = env;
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
    for (const name of ['ANTHROPIC_AUTH_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN', 'CLAUDE_CODE_USE_BEDROCK']) {
      assert.equal(env[name], undefined, name);
    }
  }
});

test('a title is written with the sign-in in your settings, but without your hooks', async () => {
  const own = await given({}, { as_it_is: true, system: 's', prompt: 'p' }, 'ask');
  assert.deepEqual([own.settingSources, own.settings], [['user'], { disableAllHooks: true }]);
  const picked = await given({}, { api_key: 'picked', system: 's', prompt: 'p' }, 'ask');
  assert.deepEqual([picked.settingSources, picked.settings], [[], undefined]);
});
