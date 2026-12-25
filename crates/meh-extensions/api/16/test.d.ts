declare module "meh/test" {
  import type { Change, Choice, Destination, Glance, Json, Listed, PullRequest } from "meh";

  export type MockThread = {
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
  export type MockProject = { id?: string; name?: string; threads?: Listed[] };
  export type MockResponse = { status?: number; json?: unknown };
  export type MockAccount = {
    signed_in?: boolean;
    user_id?: string;
    sends_to?: Choice;
    responses?: Record<string, MockResponse> | ((url: string, request: { method: "GET" | "POST"; body?: Json }) => MockResponse | undefined);
  };

  type ThreadInput = { thread: MockThread };
  type ProjectInput = { project: MockProject };
  type AccountInput = { account: MockAccount };

  export type Effects = {
    sent: string[];
    started: { title: string; text: string; save?: Json }[];
    saved: Json[];
    saved_for_project: Json[];
    posted: { url: string; body: Json }[];
    sends_threads_to: (Destination | null)[];
  };

  export interface Rendered {
    readonly text: string;
    readonly data: { readonly view: string; readonly [field: string]: any };
    readonly effects: Effects;
    readonly requests: string[];
    row(title: string, which?: number): Rendered;
    open(title: string): Promise<Rendered>;
    back(): Promise<Rendered>;
    pick(label: string, choice: string): Promise<Rendered>;
    search(words: string): Promise<Rendered>;
    click(label: string, more?: { typed?: string }): Promise<Rendered>;
  }

  export const render: {
    panel(input: ThreadInput): Promise<Rendered>;
    page(input: ProjectInput | AccountInput): Promise<Rendered>;
    settings(input: AccountInput): Promise<Rendered>;
    glance(input: ThreadInput): Promise<Glance | undefined>;
  };

  export type Samples = { panel?: ThreadInput; page?: ProjectInput | AccountInput; settings?: AccountInput };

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
