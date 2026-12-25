import type { Call, Host, Id, Platform } from "../src/proto.ts";

export const appOn = (platform: Platform): Host => {
  const isDesktop = platform === "desktop";
  return { platform, hasPanel: isDesktop, hasSettings: isDesktop, isRounded: isDesktop, runsPages: true };
};

export function addressOf(frames: string, thread: Id, { of }: Extract<Call, { call: "frame" }>): string {
  const page = of.is === "card" ? `${thread}/${of.at.seq}/${of.at.index}` : of.is;
  return `${frames}${page}?${Math.random()}`;
}
