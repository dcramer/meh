import type { Host, Platform } from "../src/proto.ts";

export const appOn = (platform: Platform, frames: string): Host => {
  const isDesktop = platform === "desktop";
  return { platform, hasPanel: isDesktop, hasSettings: isDesktop, isRounded: isDesktop, frames, runsPages: true };
};
