import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { pretendAgent } from './verify/agent.mjs';

test('The pretend agent runs from only what is copied into a VM', () => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-pretend-agent-'));
  try {
    execFileSync('tar', ['-xf', '-', '-C', folder], { input: pretendAgent().brings });
    const said = execFileSync(process.execPath, [join(folder, 'scripts/look/claude.mjs'), '--version'], { encoding: 'utf8' });
    assert.match(said, /Claude Code/);
  } finally {
    rmSync(folder, { recursive: true });
  }
});
