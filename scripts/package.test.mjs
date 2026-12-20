import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

const PACKAGE = resolve(import.meta.dirname, 'package.sh');
const KINDS = ['linux-x64', 'linux-arm64', 'darwin-x64', 'darwin-arm64'];

test('no app is packed without a mehd for every kind of device', async () => {
  for (const missing of KINDS) {
    const folder = await mkdtemp(join(tmpdir(), 'meh-package-'));
    try {
      const carried = KINDS.filter((kind) => kind !== missing);
      for (const kind of carried) await writeFile(join(folder, `mehd-${kind}`), '#!/bin/sh\nexit 1\n', { mode: 0o755 });
      for (const own of carried) {
        const windows = own === 'linux-x64' ? [[], ['--windows']] : [[]];
        for (const option of windows) {
          const { status, stderr } = spawnSync('sh', [PACKAGE, ...option, join(folder, `mehd-${own}`), folder], { encoding: 'utf8' });
          assert.equal(status, 1);
          assert.match(stderr, new RegExp(`has to carry every mehd, and there's no .*/mehd-${missing}\\n`));
        }
      }
    } finally {
      await rm(folder, { recursive: true });
    }
  }
});
