import type { Call, Id, Tell } from "./proto.ts";

export interface Page {
  hear(tell: Tell): void;
}

export type Posted = { call: "ready"; key: string } | ({ token: string; thread: Id } & Call);
