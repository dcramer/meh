import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const astGrep = join(root, 'web/conversation/node_modules/.bin/ast-grep');
const APP = 'crates/meh-app/src';
const RULES = readFileSync(join(root, 'rules/features-are-views.yml'), 'utf8').split(/^---$/m);
const LISTED = /^  - '(crates\/meh-app\/src\/[^*']+)'\n/gm;

function scan(cwd, ...options) {
  const { stdout, stderr } = spawnSync(astGrep, ['scan', '--json=compact', ...options], { cwd, encoding: 'utf8', maxBuffer: 2 ** 28 });
  assert.ok(stdout, stderr);
  return JSON.parse(stdout);
}

function refused(file, code) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-rules-'));
  try {
    for (const its of ['rules', 'sgconfig.yml']) cpSync(join(root, its), join(folder, its), { recursive: true });
    const path = join(folder, APP, file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, code);
    return [...new Set(scan(folder).map(({ ruleId }) => ruleId))].filter((id) => id.startsWith('features-'));
  } finally {
    rmSync(folder, { recursive: true });
  }
}

const each = (files, expected) => {
  for (const [file, code] of files) assert.deepEqual(refused(file, code), expected, `${file}: ${code}`);
};

test('a new part of the window is not built on Shell', () => {
  each(
    [
      ['inbox.rs', 'impl Shell { fn render_inbox(&self) {} }'],
      ['inbox.rs', 'impl crate::shell::Shell { fn render_inbox(&self) {} }'],
      ['shell/inbox.rs', 'impl Shell { fn render_inbox(&self) {} }'],
      ['sidebar/inbox.rs', 'impl Inbox for Shell {}'],
    ],
    ['features-are-views'],
  );
  each(
    [
      ['inbox.rs', 'struct Inbox { shell: WeakEntity<Shell> }'],
      ['inbox.rs', 'fn a(shell: &Entity<crate::shell::Shell>) {}'],
      ['inbox.rs', 'fn a(cx: &mut Context<Shell>) {}'],
      ['inbox.rs', 'fn render_inbox(shell: &Shell, cx: &App) -> Div {}'],
      ['inbox.rs', "struct Inbox<'a> { shell: &'a mut Shell }"],
      ['inbox.rs', "fn a(cx: &mut Context<'_, Shell>) {}"],
    ],
    ['features-hold-no-shell'],
  );
  each([['shell.rs', 'pub struct Shell { pub hub: Entity<AppState>, inbox_scroll: ScrollHandle }']], ['features-keep-their-own-state']);
});

test('a view and a test are left alone', () => {
  each(
    [
      ['inbox.rs', 'impl InboxView { fn new(hub: Entity<AppState>, cx: &mut Context<Self>) {} }'],
      ['inbox.rs', 'mod tests { fn a(shell: Entity<Shell>) {} }'],
      ['inbox/tests/reading.rs', 'fn a(shell: &Shell) {}'],
      ['inbox/redraw_tests.rs', 'fn a(shell: Entity<Shell>) {}'],
      ['shell.rs', 'pub struct Shell { pub hub: Entity<AppState> } struct Opening { bounds: Bounds }'],
    ],
    [],
  );
});

test('what the rule still lists is still there', () => {
  const [views, handles, state] = RULES;
  for (const rule of [views, handles]) {
    const listed = [...rule.matchAll(LISTED)].map(([, file]) => file);
    assert.ok(listed.length);
    const found = new Set(scan(root, '--inline-rules', rule.replaceAll(LISTED, ''), APP).map(({ file }) => file));
    assert.deepEqual(listed.filter((file) => !found.has(file)), [], 'these are views now: take them off the list');
  }
  const [, listed] = state.match(/\^\(([\w|]+)\)\$/);
  const [, shell] = readFileSync(join(root, APP, 'shell.rs'), 'utf8').match(/^pub struct Shell \{\n([^]*?)^\}/m);
  const gone = listed.split('|').filter((field) => !new RegExp(`\\b${field}:`).test(shell));
  assert.deepEqual(gone, [], 'Shell no longer has these: take them off the list');
});
