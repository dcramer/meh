import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { skills } from './look/pretend.mjs';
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

test("a project's skills are listed once, also when meh shares them in a folder of its own", () => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-pretend-skills-'));
  const put = (path, text) => {
    mkdirSync(join(folder, path, '..'), { recursive: true });
    writeFileSync(join(folder, path), text);
  };
  try {
    put('calc/.agents/skills/ship/SKILL.md', 'description: Ship it');
    put('shared/.claude/skills/ship/SKILL.md', 'description: Ship it');
    put('acme/plugin.json', '{"name": "acme"}');
    put('acme/skills/deploy/SKILL.md', 'description: Deploy it');
    const all = skills(join(folder, 'calc'), [join(folder, 'shared'), join(folder, 'acme')]);
    assert.deepEqual(all.map(({ name }) => name), ['ship', 'acme:deploy']);
  } finally {
    rmSync(folder, { recursive: true });
  }
});
