let stopped: number | null = null;
let cutOff: number | null = null;

export const clock = () => stopped ?? Date.now();
export const clockElsewhere = () => cutOff ?? Date.now();

export function stopClock(awaySince: number | null, cutOffSince: number | null) {
  stopped = awaySince ?? cutOffSince;
  cutOff = cutOffSince;
}
