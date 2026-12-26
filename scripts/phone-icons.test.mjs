import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { globSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, utimesSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

const script = join(import.meta.dirname, 'phone-icons.mjs');

test('the icons named directly in the phone apps have drawings', () => {
  const list = execFileSync(process.execPath, [script, 'list'], { encoding: 'utf8' });
  const icons = new Set(list.trim().split('\n'));
  const root = join(import.meta.dirname, '..');
  for (const pattern of ['ios/Meh/**/*.swift', 'android/app/src/main/**/*.kt']) {
    const literal = /(?:\b(?:Icon|IconButton|RoundButton)\(\s*(?:name:\s*)?|\bicon\s*[:=]\s*)"([^"]+)"/g;
    let checked = 0;
    for (const file of globSync(pattern, { cwd: root })) {
      for (const [, name] of readFileSync(join(root, file), 'utf8').matchAll(literal)) {
        assert.ok(icons.has(name), `${file} names a missing icon, ${name}`);
        checked++;
      }
    }
    assert.ok(checked > 0, pattern);
  }
});

test('both phones get the Lucide pack and an unchanged catalog stays untouched', (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-icons-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const generate = (platform) => execFileSync(process.execPath, [script, platform, folder]);
  generate('ios');
  generate('android');
  const ios = join(folder, 'Lucide.xcassets');
  const android = join(folder, 'lucide');
  const files = readdirSync(android);
  assert.ok(files.includes('rocket.svg') && files.includes('puzzle.svg'));
  assert.match(readFileSync(join(android, 'barrel.svg'), 'utf8'), /a41 41 0 0 0 0 18/);
  assert.match(readFileSync(join(android, 'galaxy.svg'), 'utf8'), /7\.288-60\.76 0 1 4\.029/);
  assert.match(readFileSync(join(android, 'leaf.svg'), 'utf8'), /a10 10 0 0 0 10-10 25\.9 25\.9 0 0 0 -1\.04/);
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
