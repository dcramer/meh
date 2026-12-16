// What both pretend agents have in common.

import * as fs from 'node:fs';
import { join } from 'node:path';
import { randomFillSync } from 'node:crypto';
import { png } from './png.mjs';

export { setTimeout as sleep } from 'node:timers/promises';

/** A thread is called what you typed, so you know what to click. */
export function title(exchange) {
  const [, asked] = /<asked>\s*(.+)/.exec(exchange) ?? [, 'A thread'];
  return asked[0].toUpperCase() + asked.slice(1, 60);
}

/** What your message asks for, if it isn't the usual. */
export const kind = (words) => /\b(quick|fail|long|slow|huge|wait|reply|pictures)\b/i.exec(words)?.[1].toLowerCase();

/** A real change, so there's something to show for it. */
export function fix(folder) {
  const file = join(folder, 'calc.py');
  fs.writeFileSync(file, fs.readFileSync(file, 'utf8').replace('a - b', 'a + b'));
}

/** Enough to scroll, with a bit of everything an agent writes. */
export const long = [
  '## What it does\n\n`add` takes **two numbers** and gives back their difference, which is [not what adding is](https://example.com).',
  '- The function is in `calc.py`\n- Its test is in `test_calc.py`\n  - which fails\n\n1. Fix it\n2. Run the test again',
  '```python\ndef add(a, b):\n    """Adds two numbers, however long the line that explains it to you happens to be in the end."""\n    return a + b\n```',
  '| Input | Now | Should be |\n| --- | --- | --- |\n| 1, 2 | -1 | 3 |\n| 5, 5 | 0 | 10 |',
  '> Nothing else in the project calls it.\n\n' + 'That makes it a small change, with little that could go wrong. '.repeat(8),
];

/** About as big as a picture of a screen, in a color of its own. */
export function picture(of) {
  const [width, height] = [1280, 900];
  const rows = Buffer.alloc(height * (1 + width * 3));
  for (let y = 0, at = 0; y < height; y++) {
    rows[at++] = 0;
    for (let x = 0; x < width; x++) for (const by of [37, 91, 53]) rows[at++] = 60 + ((of * by) % 150);
  }
  // Noise doesn't get any smaller, so this decides its size.
  for (let y = 0; y < 55; y++) randomFillSync(rows, (y + 20) * (1 + width * 3) + 1, width * 3);
  return png(width, height, rows).toString('base64');
}
