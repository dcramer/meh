import assert from 'node:assert/strict';
import { globSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';

const root = join(import.meta.dirname, '..');

function snakeCase(name) {
  return name.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase();
}

function knownAsks() {
  const source = readFileSync(join(root, 'crates/meh-phone/src/commands.rs'), 'utf8');
  const start = source.indexOf('pub enum Ask {');
  assert.ok(start >= 0, 'Ask enum missing from crates/meh-phone/src/commands.rs');
  const body = source.slice(start + 'pub enum Ask {'.length);
  const names = new Set();
  let depth = 0;
  let renamed = null;
  for (const line of body.split('\n')) {
    const trimmed = line.trim();
    if (depth === 0 && trimmed === '}') break;
    if (depth === 0) {
      const rename = trimmed.match(/^#\[serde\([^)]*rename\s*=\s*"([^"]+)"/);
      if (rename) renamed = rename[1];
      const variant = trimmed.match(/^([A-Z][A-Za-z0-9_]*)\b/);
      if (variant) {
        names.add(renamed ?? snakeCase(variant[1]));
        renamed = null;
      }
    }
    depth += (line.match(/\{/g)?.length ?? 0) - (line.match(/\}/g)?.length ?? 0);
  }
  return names;
}

function askedIn(source) {
  const found = new Set();
  for (const start of ['"ask":', '"ask" to', 'ask(']) {
    for (const part of source.split(start).slice(1)) {
      const match = part.trimStart().match(/^"([^"]+)"/);
      if (match && match[1] !== 'ask') found.add(match[1]);
    }
  }
  return found;
}

test('both phone apps only ask what Ask in meh-phone answers', () => {
  const known = knownAsks();
  assert.ok(known.size > 40, `only found ${known.size} Ask variants`);
  for (const pattern of ['ios/Meh/**/*.swift', 'android/app/src/main/**/*.kt']) {
    const asked = new Set();
    for (const file of globSync(pattern, { cwd: root })) {
      for (const name of askedIn(readFileSync(join(root, file), 'utf8'))) asked.add(name);
    }
    assert.ok(asked.size > 40, `${pattern} asks only ${asked.size}`);
    for (const name of asked) {
      assert.ok(known.has(name), `${pattern} asks for ${name}, which nothing answers`);
    }
  }
});

test('the iPhone knows every state a thread can be in, or its whole view stops updating', () => {
  const status = readFileSync(join(root, 'crates/meh-proto/src/thread/status.rs'), 'utf8');
  const states = status.match(/pub enum State \{([^}]*)\}/)[1];
  const sent = [...states.matchAll(/^\s+([A-Z]\w*),/gm)].map(([, name]) => snakeCase(name));
  const gateway = readFileSync(join(root, 'ios/Meh/Gateway.swift'), 'utf8');
  const cases = gateway.match(/enum RowState[^{]*\{([^}]*)\}/)[1];
  const read = [...cases.matchAll(/case (\w+)(?: = "(\w+)")?/g)].map(([, name, raw]) => raw ?? name);
  assert.ok(sent.length > 3, `only found ${sent.length} states`);
  assert.deepEqual(read.toSorted(), sent.toSorted());
});
