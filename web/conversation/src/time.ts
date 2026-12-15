const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const pad = (n: number) => String(n).padStart(2, "0");

/** "12:44" (V11). */
export function clock(ms: number): string {
  const date = new Date(ms);
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** "14:30", "14:30 tomorrow", "14:30 on Thursday", "14:30 on 3 March". */
export function clockOn(ms: number, now: number): string {
  const days = Math.round((midnight(ms) - midnight(now)) / DAY);
  if (days === 0) return clock(ms);
  if (days === 1) return `${clock(ms)} tomorrow`;
  if (days === -1) return `${clock(ms)} yesterday`;
  const near = Math.abs(days) < 7;
  const day = new Date(ms).toLocaleDateString(
    "en-GB",
    near ? { weekday: "long" } : { day: "numeric", month: "long" },
  );
  return `${clock(ms)} on ${day}`;
}

/** "3 minutes", for inside a sentence (V11). */
export function duration(ms: number): string {
  if (ms < MINUTE) return "less than a minute";
  if (ms < HOUR) return count(Math.floor(ms / MINUTE), "minute");
  if (ms < DAY) return count(Math.floor(ms / HOUR), "hour");
  return count(Math.floor(ms / DAY), "day");
}

export function count(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

function midnight(ms: number): number {
  return new Date(ms).setHours(0, 0, 0, 0);
}
