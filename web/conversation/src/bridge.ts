import type { Block, Event, Id, Live, PrCard, Step, SubthreadNow, Summary } from "./proto.ts";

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

export interface BlockRef {
  seq: number;
  index: number;
}

export interface Place {
  key: string;
  offset: number;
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
  reply(text: string): void;
  choose(number: number | null): void;
  latest(): void;
  find(seq: number, words: string[]): void;
  dismiss(): void;
  appReply(id: number, reply: AppReply): void;
}

export type Call =
  | { call: "answer"; question: Id; text: string }
  | { call: "openPanel"; name: "changes" | "thread" | "file" | "page" | "attachment"; detail: string }
  | { call: "openLink"; url: string }
  | { call: "dontResume" }
  | { call: "resume" }
  | { call: "signIn" }
  | { call: "editMessage"; message: Id; text: string }
  | { call: "removeMessage"; message: Id }
  | { call: "sendNow"; message: Id }
  | { call: "takeBack"; message: Id }
  | { call: "moveMessage"; message: Id; before: Id | null }
  | { call: "stopAndSend" }
  | { call: "cancelWait"; wait: Id }
  | { call: "suggestion"; suggestion: Id; act: "start" | "here" | "dismiss" }
  | { call: "updateNow" }
  | { call: "changeLimit" }
  | { call: "startAnyway" }
  | { call: "stopTask"; task: string }
  | { call: "broke"; kind: string; error: string; stack: string }
  | { call: "state"; text: string }
  | { call: "system"; lessMotion: boolean }
  | { call: "place"; place: Place | null }
  | { call: "key"; key: string; ctrl: boolean; meta: boolean; alt: boolean; shift: boolean }
  | { call: "released"; key: string }
  | { call: "closable"; on: boolean }
  | { call: "queues"; on: boolean }
  | { call: "pressed" }
  | { call: "entered" }
  | { call: "askToFix"; seq: number }
  | { call: "copy"; text: string }
  | { call: "copyBlock"; block: BlockRef }
  | { call: "saveBlock"; block: BlockRef }
  | { call: "needEvents"; after: number }
  | { call: "needStep"; seq: number }
  | { call: "needTurn"; seq: number }
  | { call: "drawn"; script: number }
  | {
      call: "app";
      id: number;
      block: BlockRef;
      method: "tools/call" | "resources/read" | "ui/message" | "ui/update-model-context";
      params: unknown;
    };

export type Posted = { call: "ready" } | ({ token: string; thread: Id } & Call);
