import { existsSync, readFileSync } from 'node:fs';

export function whatWasSkipped(listed) {
  const needs = listed.split('\n').filter(Boolean).map((line) => line.split('\t')[0]);
  const counts = Map.groupBy(needs, (need) => need);
  return [...counts].map(([need, { length }]) => `skipped ${length} ${length === 1 ? 'test, which needs' : 'tests, which need'} ${need}`);
}

export const tellSkipped = (list) => {
  if (existsSync(list)) for (const line of whatWasSkipped(readFileSync(list, 'utf8'))) console.log(line);
};

if (process.argv[1] === import.meta.filename) tellSkipped(process.argv[2]);
