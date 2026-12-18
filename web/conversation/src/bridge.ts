import type { Block, BlockRef, Call, Event, Id, Live, Place, PrCard, Step, SubthreadNow, Summary } from "./proto.ts";

export type Theme = "light" | "dark";

export type Motion = "system" | "less";

export interface Capabilities {
  device: "desktop" | "phone";
  frames: string | null;
}

export interface Names {
  devices: Record<Id, string>;
  profiles: Record<Id, { agent: string; name: string }>;
  models: Record<string, string>;
}

export interface Setup {
  token: string;
  theme: Theme;
  motion: Motion;
  pace?: number;
  capabilities: Capabilities;
  names: Names;
}

export interface Sending {
  id: Id;
  at_ms: number;
  queued: boolean;
  starts: boolean;
  goes_back: boolean;
  busy: boolean;
  waits: string | null;
  not_sent: string | null;
  content: Block[];
}

export type Held =
  | { by: "update"; device: string; left: number; of: number; until_ms: number; can_start_anyway: boolean }
  | { by: "updating"; device: string }
  | { by: "away"; device: string }
  | { by: "limit"; device: string; most: number; ahead: number };

export type AppReply = { result: unknown } | { error: string };

export interface Page {
  start(setup: Setup): void;
  load(thread: Id, summary: Summary, events: Event[], place?: Place | null, sending?: Sending[]): void;
  only(thread: Id, ref: BlockRef, block: Block): void;
  step(seq: number, step: Step | null): void;
  turn(seq: number, events: Event[] | null): void;
  older(events: Event[]): void;
  append(event: Event, summary: Summary): void;
  summary(summary: Summary): void;
  sending(messages: Sending[]): void;
  live(live: Live): void;
  pullRequest(thread: Id, card: PrCard | null): void;
  subthreads(thread: Id, now: Record<Id, SubthreadNow>): void;
  held(thread: Id, held: Held | null): void;
  theme(theme: Theme): void;
  motion(motion: Motion): void;
  capabilities(capabilities: Capabilities): void;
  names(names: Names): void;
  inset(bottom: number, joined?: boolean): void;
  round(corners: boolean): void;
  place(computer: string | null): void;
  answering(answer: { question: Id; text: string } | null): void;
  reply(text: string): void;
  choose(number: number | null): void;
  latest(): void;
  find(seq: number, words: string[]): void;
  dismiss(): void;
  appReply(id: number, reply: AppReply): void;
}

export type Posted = { call: "ready" } | ({ token: string; thread: Id } & Call);
