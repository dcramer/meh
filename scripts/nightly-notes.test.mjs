import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, before, test } from 'node:test';
import { write } from './nightly-notes.mjs';
import { commits } from './nightly-notes/commits.mjs';
import { contributors, identities } from './nightly-notes/contributors.mjs';

let repo;
const git = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' }).trim();
const land = (message, files) => {
  for (const [file, lines] of Object.entries(files)) {
    mkdirSync(dirname(join(repo, file)), { recursive: true });
    writeFileSync(join(repo, file), `${message}\n`.repeat(lines));
  }
  git('add', '-A');
  git('commit', '-qm', message);
  return git('rev-parse', 'HEAD');
};
const app = (lines) => ({ 'crates/meh-app/src/a.rs': lines });
let number = 0;
const since = () => {
  const tag = `v0.1.1-dev.${(number += 1)}`;
  git('tag', tag);
  return tag;
};
const notes = (from) => write(commits(from, repo), from, 'v0.1.1-dev.999');

before(() => {
  repo = mkdtempSync(join(tmpdir(), 'meh-notes-'));
  git('init', '-q', '-b', 'main');
  land('one', app(1));
});
after(() => rmSync(repo, { recursive: true }));

test('the titles of what is in a nightly, the largest first', () => {
  const from = since();
  land('fix(app): Small', app(1));
  land('fix(ios): Large (#12)', { 'ios/Meh/A.swift': 40 });
  land('feat(agents)!: Move', { 'crates/mehd/src/a.rs': 2 });
  land('feat(threads): Add', { 'crates/mehd/src/b.rs': 2 });
  land('refactor(app): Tidy', app(9));
  land('fix(nightly): Name it', { 'scripts/nightly.sh': 9, '.github/workflows/nightly.yml': 9 });
  land('fix(ios): Tap', { 'ios/UITests/A.swift': 9 });
  land('feat(android): Alone', { 'android/a.kt': 9 });
  land('fix(conversation): Accént', { 'web/conversation/src/é.ts': 1 });
  land('fix(app): On a Mac', { 'web/conversation/src/b.ts': 1 });
  land('fix(connectors): Shared', { 'crates/meh-client/src/a.rs': 1 });
  const { page, phone } = notes(from);
  const stable = write(commits(from, repo), from, 'v0.4.1');
  assert.match(stable.page, /still in beta/);
  assert.match(stable.page, /\]\(https:\/\/meh\.tools\/iphone\)/);
  assert.doesNotMatch(stable.page, /Nobody has tried/);
  const shown = page.split('\n').filter((line) => /^(##|-)/.test(line));
  assert.deepEqual(shown, ['## New', '- Add', '## Changed for you', '- Move', '## Fixed', '- Large', '- Small', '- Accént', '- On a Mac', '- Shared']);
  assert.equal(phone, 'Fixed\n\n- Large\n- Accént');
  assert.match(page, new RegExp(`\\(https://github\\.com/dcramer/meh/compare/${git('rev-parse', from)}\\.\\.\\.v0\\.1\\.1-dev\\.999\\)\n$`), 'an old tag goes before this page does');
});

test('what was undone the same day is nothing, and from before it is said', () => {
  const old = land('feat(app): Older', app(3));
  const from = since();
  const added = land('feat(app): Add it', app(5));
  land(`revert: Add it\n\nThis takes back ${added.slice(0, 7)}.`, app(6));
  land('fix(app): Same name', app(7));
  land('Revert "fix(app): Same name"', app(8));
  assert.match(notes(from).page, /nothing in it that you'd notice/);
  land(`revert: Older\n\nThis takes back ${old.slice(0, 7)}.`, app(9));
  land('fix(gateway): Before', app(3));
  const then = since();
  git('revert', '--no-edit', 'HEAD');
  assert.match(notes(from).page, /## Changed for you\n\n- Taken back: Older\n/);
  assert.match(notes(then).page, /## Changed for you\n\n- Taken back: Before\n/);
});

test('a title pings nobody, links nowhere and is no HTML', () => {
  const from = since();
  land('fix(app): Thank @someone for a/b#1 <img src=x> [it](x) `@a <b>`', app(2));
  land('fix(app): See https://example.com', app(3));
  land('fix(app): Undo 4a0206d', app(4));
  land('fix(app): Take ed25519 keys', app(5));
  const { page } = notes(from);
  assert.ok(page.includes('- Take ed25519 keys\n'));
  assert.ok(page.includes('- Thank @\u200bsomeone for a/b\u200b#1 \\<img src=x\\> \\[it\\](x) `@a <b>`\n'), page);
  assert.doesNotMatch(page, /example\.com|4a0206d/);
});

test('a busy day stays short, and says how much it leaves out', () => {
  const from = since();
  for (let at = 1; at <= 15; at += 1) land(`feat(app): Number ${at}`, app(at + 20));
  const { page } = notes(from);
  assert.equal(page.match(/^- /gm).length, 12);
  assert.match(page, /\n\nAnd 3 more\.\n\n/);
});

test('a stable release thanks who helped from outside the team, each once, and a nightly nobody', () => {
  const from = since();
  const by = (name, email, ...others) => {
    writeFileSync(join(repo, 'who.txt'), `${(number += 1)}`);
    git('add', '-A');
    const trailers = others.map((other) => `Co-Authored-By: ${other}`).join('\n');
    git('-c', `user.name=${name}`, '-c', `user.email=${email}`, 'commit', '-qm', `fix(app): By ${name}\n\n${trailers}`);
  };
  by('Team', 'team@example.com', 'Ada <Ada@example.com>', 'Claude <noreply@anthropic.com>');
  by('Team', 'team@example.com', 'Ada <ada@example.com>', 'Helper <helper@agents.example>');
  by('Ada', 'ada@home.example');
  by('Bo', '12+bo@users.noreply.github.com', 'Bo <12+bo@users.noreply.github.com>');
  by('Team', 'old@example.com', 'C @d [x](y) <c@example.com>');

  const people = identities(git('rev-parse', from), repo);
  assert.deepEqual(people.map(({ email, commits: its }) => `${email} ${its}`), ['team@example.com 2', 'ada@example.com 2', 'old@example.com 1', 'c@example.com 1', '12+bo@users.noreply.github.com 1', 'ada@home.example 1', 'helper@agents.example 1']);

  const logins = { 'team@example.com': 'team', 'ada@example.com': 'ada-l', '12+bo@users.noreply.github.com': 'bo', 'helper@agents.example': 'helper-bot' };
  const ask = (what, ...args) => {
    if (what !== 'graphql') return [{ login: 'team' }];
    assert.ok(!args.some((arg) => arg.includes('@')), 'no address is sent');
    const nodes = Object.entries(logins).map(([email, login]) => ({ email, user: { login } }));
    return { data: { repository: { c0: { authors: { nodes: [...nodes, { email: 'c@example.com', user: null }] } }, c1: null } } };
  };
  const thanked = contributors(people, ask);
  const page = (tag) => write(commits(from, repo), from, tag, null, thanked).page;
  const line = '\n\n**Thank you** to @ada-l, C @\u200bd \\[x\\](y) and @bo for helping to make this release.\n\n[Everything since';
  assert.ok(page('v0.4.1').includes(line), page('v0.4.1'));
  assert.doesNotMatch(page('v0.4.1-dev.9'), /Thank you/);
  assert.doesNotMatch(notes(from).phone, /Thank you/);
  assert.doesNotMatch(write(commits(from, repo), from, 'v0.4.1').page, /Thank you/);
  assert.deepEqual(contributors([], () => assert.fail('nobody to ask about')), []);
});

test('without a version to go on from there are no notes', () => {
  for (const from of ['', '--all', 'main', 'v9.9.9']) assert.throws(() => commits(from, repo), from);
  const from = since();
  git('checkout', '-q', '--orphan', 'elsewhere');
  land('fix(app): Elsewhere', app(1));
  assert.throws(() => commits(from, repo));
  git('checkout', '-q', 'main');
});
