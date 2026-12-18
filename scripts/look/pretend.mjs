import * as fs from 'node:fs';
import { join } from 'node:path';
import { randomFillSync } from 'node:crypto';
import { png } from './png.mjs';

export { setTimeout as sleep } from 'node:timers/promises';

export function title(exchange) {
  const [, asked] = /<asked>\s*(.+)/.exec(exchange) ?? [, 'A thread'];
  return asked[0].toUpperCase() + asked.slice(1, 60);
}

export const kind = (words) => /\b(quick|meanwhile|fail|long|slow|huge|wait|later|background|reply|pull|split|elsewhere|nest|pictures|show|wide|escape|connector|browser|offer|suggest|panel|low|out|rounds|tells)\b/i.exec(words)?.[1].toLowerCase();

export function fix(folder) {
  const file = join(folder, 'calc.py');
  const text = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : 'def add(a, b):\n    return a - b\n';
  fs.writeFileSync(file, text.replace('a - b', 'a + b'));
}

const own = [
  { name: 'changelog', about: 'Writes what changed since the last release, for the people who use it.' },
  { name: 'pr-writer', about: 'How this project describes its pull requests.' },
];

export function skills(packs = []) {
  const named = packs.flatMap((pack) => {
    const { name: from } = JSON.parse(fs.readFileSync(join(pack, 'plugin.json'), 'utf8'));
    return fs.readdirSync(join(pack, 'skills')).map((name) => {
      const text = fs.readFileSync(join(pack, 'skills', name, 'SKILL.md'), 'utf8');
      return { name: `${from}:${name}`, about: /^description: (.+)$/m.exec(text)[1] };
    });
  });
  return [...own, ...named];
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
