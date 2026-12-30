const MINUTE = 60_000;
const MOST_KEPT = 10_000;

export type Counts = Map<number, { since: number; count: number }>;

export function isOverLimit(counts: Counts, person: number, most: number): boolean {
  const now = Date.now();
  const current = counts.get(person);
  if (current && now - current.since <= MINUTE) return ++current.count > most;
  if (counts.size >= MOST_KEPT) counts.clear();
  counts.set(person, { since: now, count: 1 });
  return false;
}
