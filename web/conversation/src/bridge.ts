// Everything that crosses between the page and its host. Nothing else does.
//
// The host calls `window.meh.*`. The page posts one JSON string per call to
// `window.ipc.postMessage`, which is what wry provides.

import type { Block, Event, Id, Live, Summary } from "./proto.ts";

export type Theme = "light" | "dark";

/** How much moves. `system` follows what the system asks for, which the page can see. */
export type Motion = "system" | "less";

export interface Capabilities {
  device: "desktop" | "phone";
  /**
   * Where the host serves frames for apps and HTML. The page appends
   * `<thread>/<seq>/<index>`. It must be another origin than the page's. Null when
   * this host can't, and then an app shows as a card that says so.
   */
  frames: string | null;
}

/** Names the events only have IDs for. Anything missing is left out of the sentence. */
export interface Names {
  /** As it reads after "from": "your phone", "atlas". */
  devices: Record<Id, string>;
  /** `agent` is "Claude", `name` is "Work Claude". */
  profiles: Record<Id, { agent: string; name: string }>;
  /** Model ID to what people call it: "Sonnet". */
  models: Record<string, string>;
}

export interface Setup {
  /**
   * Random, and new for each page load. Every call carries it back, and the host must
   * drop calls without it: on WebKit an app's frame can reach the same
   * `postMessage`, and this is what tells the two apart.
   */
  token: string;
  theme: Theme;
  motion: Motion;
  /** How much longer things take to move, for looking closely. Usually 1. */
  pace?: number;
  capabilities: Capabilities;
  names: Names;
}

/** One block of one event. The host has the event, so it can find the content itself. */
export interface BlockRef {
  seq: number;
  index: number;
}

/** Where you were reading: an entry, and how far its top is below the window's. */
export interface Place {
  key: string;
  offset: number;
}

export type AppReply = { result: unknown } | { error: string };

/** Host to page: `window.meh`. */
export interface Page {
  /** Once, after `ready`. */
  start(setup: Setup): void;
  /**
   * Show a thread, from its first event. Also how to switch threads. It opens at the
   * end, or at `place` if you had scrolled up.
   */
  load(thread: Id, summary: Summary, events: Event[], place?: Place | null): void;
  /** Instead of `load`: fill the page with one block, for the side panel. */
  only(thread: Id, ref: BlockRef, block: Block): void;
  /** Out of order or repeated is fine. */
  append(event: Event, summary: Summary): void;
  live(live: Live): void;
  theme(theme: Theme): void;
  motion(motion: Motion): void;
  capabilities(capabilities: Capabilities): void;
  names(names: Names): void;
  /**
   * What was typed in the composer while a question is open. The page sends it on as
   * `answer`, after a warning if it looks like a password or a key. Clear the
   * composer when `answer` arrives.
   */
  reply(text: string): void;
  /** You sent something, so that's where to look. */
  latest(): void;
  /** The answer to an `app` call. */
  appReply(id: number, reply: AppReply): void;
}

/** Page to host. */
export type Call =
  | { call: "answer"; question: Id; text: string }
  /** `changes` (a path), `thread` (its ID), `file` (a path), `attachment` ("seq/index"). */
  | { call: "openPanel"; name: "changes" | "thread" | "file" | "attachment"; detail: string }
  /** Always http, https or mailto. */
  | { call: "openLink"; url: string }
  | { call: "dontResume" }
  /** Something in the page itself went wrong. */
  | { call: "broke"; kind: string; error: string; stack: string }
  /** What the system asks for: when a thread first loads, and whenever it changes. */
  | { call: "system"; lessMotion: boolean }
  /** You stopped scrolling. Null means at the end. */
  | { call: "place"; place: Place | null }
  /**
   * A key the page has no use for, so shortcuts and typing work wherever the focus is.
   * `key` is what `KeyboardEvent.key` says.
   */
  | { call: "key"; key: string; ctrl: boolean; meta: boolean; alt: boolean; shift: boolean }
  /** Something here was clicked, or an app took the focus. Closes any menu over the page. */
  | { call: "pressed" }
  /** The mouse came in. The app doesn't see it leave for here. */
  | { call: "entered" }
  /** `seq` is the `pr_changed` event with the comment or failure in it. */
  | { call: "askToFix"; seq: number }
  | { call: "copy"; text: string }
  | { call: "copyBlock"; block: BlockRef }
  | { call: "saveBlock"; block: BlockRef }
  /** Events are missing after this one. Send them with `append`. */
  | { call: "needEvents"; after: number }
  /**
   * An app asks for something. Take the server from the block, not from the app.
   * `tools/call` goes to its server, `ui/message` becomes a message in the thread,
   * `ui/update-model-context` joins the next turn.
   */
  | {
      call: "app";
      id: number;
      block: BlockRef;
      method: "tools/call" | "resources/read" | "ui/message" | "ui/update-model-context";
      params: unknown;
    };

/** What is actually posted. `ready` is the one message sent before there is a token. */
export type Posted = { call: "ready" } | ({ token: string; thread: Id } & Call);
