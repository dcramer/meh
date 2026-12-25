import { copyFileSync, mkdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const crates = resolve(import.meta.dirname, '../crates');
const [, number] = readFileSync(join(crates, 'meh-proto/src/extension.rs'), 'utf8').match(/^pub const API: u32 = (\d+);$/m);
const kept = join(crates, 'meh-extensions/api', number);

mkdirSync(kept);
for (const file of ['meh.d.ts', 'thread_activity.d.ts', 'messages.schema.json', 'plugin.schema.json', 'view.schema.json']) copyFileSync(join(crates, 'meh-extensions', file), join(kept, file));
console.log(`${kept} has what an extension can use now. It never changes again.`);
