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
