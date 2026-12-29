import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { settingsFor } from '../settings.mjs';

test('meh and meh_spaces use direct exposure while other MCP servers are deferred', () => {
  const keepsIn = mkdtempSync(join(tmpdir(), 'meh-pi-settings-'));
  try {
    const dir = settingsFor('test-session', {
      keeps_in: keepsIn,
      provider: null,
      servers: [
        { name: 'meh', command: '/opt/meh/mehd', args: ['mcp'], environment: {} },
        { name: 'meh_spaces', command: '/opt/meh/mehd', args: ['mcp', 'meh_spaces'], environment: {} },
        { name: 'meh_connectors', command: '/opt/meh/mehd', args: ['mcp', 'meh_connectors'], environment: {} },
        { name: 'docs', command: '/opt/meh/mehd', args: ['mcp', 'docs'], environment: {} },
      ],
    });
    const { mcpServers } = JSON.parse(readFileSync(join(dir, 'mcp.json'), 'utf8'));
    assert.equal(mcpServers.meh.exposure, 'direct');
    assert.equal(mcpServers.meh_spaces.exposure, 'direct');
    assert.equal(mcpServers.meh_connectors.exposure, 'deferred');
    assert.equal(mcpServers.docs.exposure, 'deferred');
  } finally {
    rmSync(keepsIn, { recursive: true, force: true });
  }
});
