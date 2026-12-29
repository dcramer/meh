export interface Measured {
  height: number;
  width: number;
  view: number;
}

export function isNewHeight(last: Measured | null, now: Measured): boolean {
  if (!last) return true;
  const grew = now.height - last.height;
  const onlyFollowsTheFrame = now.width === last.width && grew > 0 && grew <= now.view - last.view;
  return grew !== 0 && !onlyFollowsTheFrame;
}
