export type Point = { x: number; y: number };
export type Size = { width: number; height: number };
export type Zoom = Point & { by: number };

export const WHOLE: Zoom = { by: 1, x: 0, y: 0 };

export const isWhole = ({ by }: Zoom) => by === 1;

export function zoomed({ by, x, y }: Zoom, to: number, at: Point): Zoom {
  const more = to / by;
  return { by: to, x: at.x - (at.x - x) * more, y: at.y - (at.y - y) * more };
}

export function within({ by, x, y }: Zoom, picture: Size, room: Size): Zoom {
  if (by <= 1) return WHOLE;
  return { by, x: held(x, picture.width * by - room.width), y: held(y, picture.height * by - room.height) };
}

function held(at: number, sticksOut: number): number {
  const most = Math.max(0, sticksOut / 2);
  return Math.min(most, Math.max(-most, at));
}
