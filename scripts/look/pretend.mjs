import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { randomFillSync } from 'node:crypto';
import { png } from './png.mjs';

export { setTimeout as sleep } from 'node:timers/promises';

export function title(exchange) {
  const [, asked] = /<asked>\s*(.+)/.exec(exchange) ?? [, 'A thread'];
  return (asked[0].toUpperCase() + asked.slice(1, 60)).replace(/ #\w+$/, '');
}

export const kind = (words) => /\b(adopt|artifact|quick|meanwhile|fail|long|slow|busy|huge|diffs|wait|later|background|notes|reply|pull|split|across|elsewhere|nest|pictures|models|show|mocks|wide|escape|leaves|connector|browser|blender|phone|offer|secret|suggest|panel|sees|low|out|rounds|tells|wants|links|tools|install|connects|gives)\b/i.exec(words)?.[1].toLowerCase();

export function fix(folder) {
  const file = join(folder, 'calc.py');
  const text = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : 'def add(a, b):\n    return a - b\n';
  fs.writeFileSync(file, text.replace('a - b', 'a + b'));
}

export function pushMore(folder, all) {
  const git = (...args) => execFileSync('git', ['-C', folder, '-c', 'user.name=dana', '-c', 'user.email=dana@example.com', ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  const its = git('branch', '--show-current');
  const more = Array.from({ length: all - 1 }, (_, at) => `more-${at + 2}`);
  for (const branch of more) {
    git('switch', '--quiet', '--create', branch, its);
    git('commit', '--quiet', '--allow-empty', '--message', `Work on ${branch}`);
  }
  git('push', '--quiet', 'origin', ...more);
  git('switch', '--quiet', its);
}

export function skills(folder, packs = []) {
  const isIn = (all, from = '') => fs.readdirSync(all).map((name) => {
    const text = fs.readFileSync(join(all, name, 'SKILL.md'), 'utf8');
    return { name: `${from}${name}`, about: /^description: "?(.+?)"?$/m.exec(text)[1] };
  });
  const own = join(folder, '.agents/skills');
  const given = packs.filter((pack) => fs.existsSync(join(pack, 'plugin.json'))).flatMap((pack) => {
    const { name } = JSON.parse(fs.readFileSync(join(pack, 'plugin.json'), 'utf8'));
    return isIn(join(pack, 'skills'), `${name}:`);
  });
  return [...(fs.existsSync(own) ? isIn(own) : []), ...given];
}

const refresh = Array.from({ length: 300 }, (_, at) => `const LINE_${at + 1}: usize = ${at + 1};`).join('\n');

export function diffs(folder) {
  fix(folder);
  const src = join(folder, 'src');
  fs.mkdirSync(src, { recursive: true });
  const large = Array.from({ length: 10_000 }, (_, at) =>
    at % 250 === 0
      ? `pub fn section_${at}(input: &str) -> String { format!("long_segment_alpha={} long_segment_beta={} long_segment_gamma={} long_segment_delta={}", input, ${at}, ${at * 2}, ${at * 3}) }`
      : `    let value_${at} = compute(${at}, "line_${at}");`,
  ).join('\n');
  fs.writeFileSync(join(src, 'large.rs'), `${large}\n`);
  for (let i = 0; i < 44; i++) {
    const body = Array.from({ length: 120 }, (_, at) => `    let entry_${at} = ${i * 1000 + at};`).join('\n');
    fs.writeFileSync(join(src, `module_${String(i).padStart(2, '0')}.rs`), `pub fn run_${i}() {\n${body}\n}\n`);
  }
  return 'Wrote 45 changed files including a 10,000-line diff in `src/large.rs`.';
}

export function links(folder, words) {
  fs.mkdirSync(join(folder, 'src'), { recursive: true });
  fs.writeFileSync(join(folder, 'src/refresh.rs'), `${refresh}\n`);
  fs.writeFileSync(join(folder, 'src/short.rs'), `${refresh.split('\n').slice(0, 40).join('\n')}\n`);
  fs.rmSync(join(folder, 'away'), { force: true });
  fs.symlinkSync('/etc', join(folder, 'away'));
  const beside = join(folder, '..', 'built');
  fs.mkdirSync(beside, { recursive: true });
  fs.writeFileSync(join(beside, 'banner.png'), Buffer.from(picture(3), 'base64'));
  fs.writeFileSync(join(beside, 'mehd-linux-x64'), randomFillSync(Buffer.alloc(60_000_000)));
  const inside = {
    bare: 'src/refresh.rs',
    line: 'src/refresh.rs:41',
    lines: 'src/refresh.rs:10-20',
    hash: 'src/refresh.rs#L10',
    dotted: './src/refresh.rs',
    full: `${folder}/src/refresh.rs:150`,
    last: 'src/refresh.rs:299',
    short: 'src/short.rs:35',
    windows: `\\\\wsl.localhost\\Ubuntu${folder.replaceAll('/', '\\')}\\src\\refresh.rs:41`,
  };
  const outside = {
    picture: join(beside, 'banner.png'),
    build: join(beside, 'mehd-linux-x64'),
    elsewhere: '/etc/hostname:1',
    through: 'away/hostname:1',
  };
  const cant = { above: '../secret.rs:3', drive: 'C:\\work\\secret.rs:3', gone: 'src/gone.rs:4' };
  const list = (all) => Object.entries(all).map(([name, to]) => `- [${name}](${to})`).join('\n');
  const [thread] = /meh:\/\/thread\/\w+/.exec(words) ?? [];
  const other = thread ? `> Overlap: [The other thread](${thread}) changes \`calc.py\` too.\n\n` : '';
  return `${other}These should open:\n\n${list(inside)}\n\nSo should these, from outside the worktree:\n\n${list(outside)}\n\nThese shouldn't:\n\n${list(cant)}`;
}

export const long = [
  '## What it does\n\n`add` takes **two numbers** and gives back their difference, which is [not what adding is](https://example.com).',
  '- The function is in `calc.py`\n- Its test is in `test_calc.py`\n  - which fails\n\n1. Fix it\n2. Run the test again',
  '```python\ndef add(a, b):\n    """Adds two numbers, however long the line that explains it to you happens to be in the end."""\n    return a + b\n```',
  '| Input | Now | Should be |\n| --- | --- | --- |\n| 1, 2 | -1 | 3 |\n| 5, 5 | 0 | 10 |',
  '> Nothing else in the project calls it.\n\n' + 'That makes it a small change, with little that could go wrong. '.repeat(8),
];

export function picture(of) {
  const [width, height] = [1280, 900];
  const rows = Buffer.alloc(height * (1 + width * 3));
  for (let y = 0, at = 0; y < height; y++) {
    rows[at++] = 0;
    for (let x = 0; x < width; x++) for (const by of [37, 91, 53]) rows[at++] = 60 + ((of * by) % 150);
  }
  for (let y = 0; y < 55; y++) randomFillSync(rows, (y + 20) * (1 + width * 3) + 1, width * 3);
  return png(width, height, rows).toString('base64');
}

const record = (session) => join(homedir(), `${session}.pretend-session`);
export const heardIn = (session) => (fs.existsSync(record(session)) ? fs.readFileSync(record(session), 'utf8').split('\n').filter(Boolean) : null);
export const saveHeard = (session, handover) => fs.appendFileSync(record(session), `${handover}\n`);
