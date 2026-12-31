import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { DIRECT_MCP_SERVERS, settingsFor } from '../settings.mjs';

test('meh, meh_spaces, and meh_automations use direct exposure while other MCP servers are deferred', () => {
  const keepsIn = mkdtempSync(join(tmpdir(), 'meh-pi-settings-'));
  try {
    const dir = settingsFor('test-session', {
      keeps_in: keepsIn,
      provider: null,
      servers: [
        { name: 'meh', command: '/opt/meh/mehd', args: ['mcp'], environment: {} },
        { name: 'meh_spaces', command: '/opt/meh/mehd', args: ['mcp', 'meh_spaces'], environment: {} },
        { name: 'meh_automations', command: '/opt/meh/mehd', args: ['mcp', 'meh_automations'], environment: {} },
        { name: 'meh_artifacts', command: '/opt/meh/mehd', args: ['mcp', 'meh_artifacts'], environment: {} },
        { name: 'meh_connectors', command: '/opt/meh/mehd', args: ['mcp', 'meh_connectors'], environment: {} },
        { name: 'docs', command: '/opt/meh/mehd', args: ['mcp', 'docs'], environment: {} },
      ],
    });
    const { mcpServers } = JSON.parse(readFileSync(join(dir, 'mcp.json'), 'utf8'));
    assert.equal(mcpServers.meh.exposure, 'direct');
    assert.equal(mcpServers.meh_spaces.exposure, 'direct');
    assert.equal(mcpServers.meh_automations.exposure, 'direct');
    assert.equal(mcpServers.meh_artifacts.exposure, 'deferred');
    assert.equal(mcpServers.meh_connectors.exposure, 'deferred');
    assert.equal(mcpServers.docs.exposure, 'deferred');
  } finally {
    rmSync(keepsIn, { recursive: true, force: true });
  }
});

test('DIRECT_MCP_SERVERS matches eager_in_harnesses entries in built_in.rs', () => {
  const source = readFileSync(new URL('../../../crates/meh-mcp-server/src/built_in.rs', import.meta.url), 'utf8');
  const names = Object.fromEntries(
    [...source.matchAll(/pub const (\w+): &str = "([^"]+)";/g)].map(([, ident, value]) => [ident, value]),
  );
  const table = source.split('pub const BUILT_IN_SERVERS: &[BuiltInServer] = &[')[1].split('];')[0];
  const eager = [...table.matchAll(/BuiltInServer\s*\{([^}]+)\}/g)]
    .map(([, body]) => ({
      name: names[body.match(/name:\s*(\w+)/)[1]],
      eager: body.match(/eager_in_harnesses:\s*(true|false)/)[1] === 'true',
    }))
    .filter(({ eager }) => eager)
    .map(({ name }) => name);
  assert.ok(eager.length > 0);
  assert.deepEqual([...DIRECT_MCP_SERVERS].sort(), eager.sort());
});

test('Pi context fallback is operational while zero or missing catalog windows stay omitted by the adapter', () => {
  const keepsIn = mkdtempSync(join(tmpdir(), 'meh-pi-settings-'));
  try {
    const provider = {
      id: 'acme',
      name: 'Acme',
      word: 'a-word',
      apis: { chat_completions: 'http://acme.test/v1' },
      models: [
        { id: 'acme/zero', name: 'Zero', apis: ['chat_completions'], efforts: [], context: 0, longest_answer: 0 },
        { id: 'acme/none', name: 'None', apis: ['chat_completions'], efforts: [], longest_answer: 0 },
      ],
    };
    const dir = settingsFor('test-session', { keeps_in: keepsIn, provider, servers: [] });
    const { providers } = JSON.parse(readFileSync(join(dir, 'models.json'), 'utf8'));
    assert.deepEqual(
      providers.meh.models.map(({ id, contextWindow }) => [id, contextWindow]),
      [
        ['acme/zero', 128_000],
        ['acme/none', 128_000],
      ],
    );
  } finally {
    rmSync(keepsIn, { recursive: true, force: true });
  }
});

test('OpenRouter prefers chat completions so Pi can read its billed cost', () => {
  const keepsIn = mkdtempSync(join(tmpdir(), 'meh-pi-settings-'));
  try {
    const model = {
      id: 'anthropic/claude-opus-4.6',
      name: 'Claude Opus 4.6',
      apis: ['responses', 'chat_completions', 'pi_messages'],
      efforts: [],
      context: 200_000,
      longest_answer: 64_000,
      sees_images: true,
    };
    const openrouter = {
      id: 'openrouter',
      name: 'OpenRouter',
      word: 'a-word',
      apis: {
        messages: 'http://openrouter.test/messages',
        responses: 'http://openrouter.test/responses',
        chat_completions: 'http://openrouter.test/chat',
        pi_messages: 'http://openrouter.test/pi',
      },
      models: [model],
    };
    const dir = settingsFor('openrouter-session', { keeps_in: keepsIn, provider: openrouter, servers: [] });
    const { providers } = JSON.parse(readFileSync(join(dir, 'models.json'), 'utf8'));
    assert.equal(providers.meh.models[0].api, 'openai-completions');
    assert.equal(providers.meh.models[0].baseUrl, 'http://openrouter.test/chat');

    const other = { ...openrouter, id: 'acme', models: [{ ...model, id: 'acme/one', apis: ['chat_completions', 'responses'] }] };
    const otherDir = settingsFor('acme-session', { keeps_in: keepsIn, provider: other, servers: [] });
    const otherProviders = JSON.parse(readFileSync(join(otherDir, 'models.json'), 'utf8')).providers;
    assert.equal(otherProviders.meh.models[0].api, 'openai-responses');
    assert.equal(otherProviders.meh.models[0].baseUrl, 'http://openrouter.test/responses');
  } finally {
    rmSync(keepsIn, { recursive: true, force: true });
  }
});

test('a model that always thinks is reasoning even when it names no efforts', () => {
  const keepsIn = mkdtempSync(join(tmpdir(), 'meh-pi-settings-'));
  try {
    const base = { name: 'One', apis: ['chat_completions'], context: 200_000, longest_answer: 64_000, sees_images: false };
    const provider = {
      id: 'acme',
      name: 'Acme',
      word: 'a-word',
      apis: { chat_completions: 'http://acme.test/v1' },
      models: [
        { ...base, id: 'acme/always', efforts: [], always_thinks: true },
        { ...base, id: 'acme/never', efforts: [], always_thinks: false },
        { ...base, id: 'acme/effort', efforts: ['high'] },
      ],
    };
    const dir = settingsFor('thinking-session', { keeps_in: keepsIn, provider, servers: [] });
    const { providers } = JSON.parse(readFileSync(join(dir, 'models.json'), 'utf8'));
    assert.deepEqual(
      providers.meh.models.map(({ id, reasoning, thinkingLevelMap }) => [id, reasoning, thinkingLevelMap.off]),
      [
        ['acme/always', true, null],
        ['acme/never', false, undefined],
        ['acme/effort', true, undefined],
      ],
    );
  } finally {
    rmSync(keepsIn, { recursive: true, force: true });
  }
});
