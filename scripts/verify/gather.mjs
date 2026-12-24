import { cpSync, existsSync, mkdirSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { PARTS, read, whatsWrong, write } from './record.mjs';

const about = ({ version, commit, previous, sums, at }) => JSON.stringify({ version, commit, previous, sums, at });

export const gather = (report, parts) => {
  mkdirSync(report, { recursive: true });
  for (const part of parts) for (const name of readdirSync(part)) if (/\.(png|log)$/.test(name)) cpSync(join(part, name), join(report, name));
  const records = parts.map((part) => read(part, PARTS.mac)).filter(Boolean);
  if (!records.length) throw new Error('none of the Macs has a result');
  const [first] = records;
  if (records.some((record) => about(record) !== about(first))) throw new Error('these are results of different files');
  const tried = records.flatMap(({ checks }) => Object.keys(checks));
  if (new Set(tried).size !== tried.length) throw new Error(`two results of the same: ${tried.join(', ')}`);
  const all = (name) => Object.assign({}, ...records.map((record) => record[name]));
  const record = { ...first, checks: all('checks'), seconds: all('seconds'), pictures: all('pictures') };
  write(report, record, PARTS.mac);
  return { wrong: whatsWrong(record, PARTS.mac.needed), notTried: record.notTried };
};

if (import.meta.main) {
  const [report, from] = process.argv.slice(2);
  const { wrong, notTried } = gather(report, existsSync(from) ? readdirSync(from).map((name) => join(from, name)) : []);
  console.log(`${wrong.length ? `Not fine:\n${wrong.join('\n')}` : 'All of it is fine.'}\n\nNever tried here:\n${notTried.join('\n')}`);
  process.exitCode = wrong.length ? 1 : 0;
}
