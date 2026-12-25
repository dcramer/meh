declare module "meh/test" {
  import type { Change, Choice, Destination, Glance, Json, Listed, PullRequest } from "meh";

  export type PretendThread = {
    id?: string;
    title?: string;
    project?: string;
    is_chat?: boolean;
    pull_request?: PullRequest;
    github?: { repository: string };
    saved?: Json;
    saved_for_project?: Json;
    branch?: string | null;
    changes?: Change[];
    diffs?: Record<string, string>;
    files?: Record<string, string | { too_big: true } | { not_text: true } | null>;
    subthreads?: Listed[];
  };
  export type PretendProject = { id?: string; name?: string; threads?: Listed[] };
  export type Answer = { status?: number; json?: unknown };
  export type PretendAccount = {
    signed_in?: boolean;
    user_id?: string;
    sends_to?: Choice;
    answers?: Record<string, Answer> | ((url: string, asked: { method: "GET" | "POST"; body?: Json }) => Answer | undefined);
  };

  type OfThread = { thread: PretendThread };
  type OfProject = { project: PretendProject };
  type OfAccount = { account: PretendAccount };

  export type Effects = {
    sent: string[];
    started: { title: string; text: string; save?: Json }[];
    saved: Json[];
    saved_for_project: Json[];
    posted: { url: string; body: Json }[];
    sends_threads_to: (Destination | null)[];
  };

  export interface Tried {
    readonly text: string;
    readonly data: { readonly view: string; readonly [field: string]: any };
    readonly effects: Effects;
    readonly requests: string[];
    row(title: string, which?: number): Tried;
    open(title: string): Promise<Tried>;
    back(): Promise<Tried>;
    pick(label: string, choice: string): Promise<Tried>;
    search(words: string): Promise<Tried>;
    click(label: string, more?: { typed?: string }): Promise<Tried>;
  }

  export const tries: {
    panel(given: OfThread): Promise<Tried>;
    page(given: OfProject | OfAccount): Promise<Tried>;
    settings(given: OfAccount): Promise<Tried>;
    glance(given: OfThread): Promise<Glance | undefined>;
  };

  export type Samples = { panel?: OfThread; page?: OfProject | OfAccount; settings?: OfAccount };

  export function test(name: string, run: () => Promise<void> | void): void;

  type Message = string | Error;
  export const assert: {
    ok(value: unknown, message?: Message): asserts value;
    equal<T>(actual: unknown, expected: T, message?: Message): asserts actual is T;
    deepEqual<T>(actual: unknown, expected: T, message?: Message): asserts actual is T;
    match(text: string, wanted: RegExp, message?: Message): void;
    rejects(run: Promise<unknown> | (() => Promise<unknown>), wanted?: RegExp | Function | object | Error | string, message?: Message): Promise<void>;
  };
}
