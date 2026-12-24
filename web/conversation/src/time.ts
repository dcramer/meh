const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const pad = (n: number) => String(n).padStart(2, "0");

let timeOfDay: Intl.DateTimeFormat | null = null;
export function clock(ms: number): string {
  timeOfDay ??= new Intl.DateTimeFormat(undefined, { timeStyle: "short" });
  return timeOfDay.format(ms);
}

let whole: Intl.DateTimeFormat | null = null;
export function fully(ms: number): string {
  whole ??= new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
  return whole.format(ms);
}

export function date(ms: number, now = Date.now()): string {
  const day = new Date(ms);
  const year = day.getFullYear() === new Date(now).getFullYear() ? {} : { year: "numeric" as const };
  return day.toLocaleDateString("en-GB", { day: "numeric", month: "long", ...year });
}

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

export function duration(ms: number): string {
  if (ms < MINUTE) return "less than a minute";
  if (ms < HOUR) return count(Math.floor(ms / MINUTE), "minute");
  if (ms < DAY) return count(Math.floor(ms / HOUR), "hour");
  return count(Math.floor(ms / DAY), "day");
}

export function spent(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes}m ${pad(seconds % 60)}s` : `${Math.floor(minutes / 60)}h ${pad(minutes % 60)}m`;
}

export function brief(ms: number): string {
  const minutes = Math.floor(ms / MINUTE);
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${pad(minutes % 60)}m`;
}

export function lasts(minutes: number): string {
  if (minutes % 60 === 0) return count(minutes / 60, "hour");
  return minutes < 120 ? count(minutes, "minute") : brief(minutes * MINUTE);
}

export function count(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

function midnight(ms: number): number {
  return new Date(ms).setHours(0, 0, 0, 0);
}
