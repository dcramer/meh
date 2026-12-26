import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync, utimesSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

test('both phones get the Lucide pack and an unchanged catalog stays untouched', (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-icons-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const generate = (platform) => execFileSync(process.execPath, [join(import.meta.dirname, 'phone-icons.mjs'), platform, folder]);
  generate('ios');
  generate('android');
  const ios = join(folder, 'Lucide.xcassets');
  const android = join(folder, 'lucide');
  const files = readdirSync(android);
  assert.ok(files.includes('rocket.svg') && files.includes('puzzle.svg'));
  const sets = readdirSync(ios).filter((name) => name.endsWith('.imageset'));
  assert.deepEqual(sets.sort(), files.map((file) => file.replace(/\.svg$/, '.imageset')).sort());
  for (const file of files) {
    const set = join(ios, file.replace(/\.svg$/, '.imageset'));
    const contents = JSON.parse(readFileSync(join(set, 'Contents.json')));
    assert.equal(contents.images[0].filename, file);
    assert.deepEqual(readFileSync(join(set, file)), readFileSync(join(android, file)));
  }
  const rocket = join(ios, 'rocket.imageset/rocket.svg');
  utimesSync(rocket, 1, 1);
  generate('ios');
  assert.equal(statSync(rocket).mtimeMs, 1000);
});
