import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const SCRIPT = fileURLToPath(new URL('symbols.sh', import.meta.url));

test('one program built for two chips keeps the debug files of both', (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-symbols-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const target = join(folder, 'target');
  const tools = join(folder, 'tools');
  mkdirSync(tools);
  const places = (name, script) => {
    writeFileSync(join(tools, name), `#!/bin/sh\n${script}\n`);
    chmodSync(join(tools, name), 0o755);
  };
  places('cargo', `echo '{"target_directory":"${target}"}'`);
  places('x86_64-w64-mingw32-strip', 'cp "$4" "$3"');

  const chips = ['aarch64-its-chip', 'x86_64-its-chip'];
  for (const chip of chips) {
    const built = join(target, chip, 'release/meh-app.exe');
    mkdirSync(dirname(built), { recursive: true });
    writeFileSync(built, chip);
    const env = { ...process.env, PATH: `${tools}:${process.env.PATH}` };
    execFileSync(SCRIPT, [built, join(folder, 'meh-app.exe')], { env });
  }

  for (const chip of chips) {
    assert.equal(readFileSync(join(target, 'symbols', chip, 'meh-app.exe'), 'utf8'), chip);
  }
});
