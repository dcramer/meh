let stopped: number | null = null;

export const clock = () => stopped ?? Date.now();

export function stopClock(at: number | null) {
  stopped = at;
}
