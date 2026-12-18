declare module "meh" {
  export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

  export type PullRequest = { number: number; url: string; state: "draft" | "open" | "merged" | "closed" };
  export type Change = { path: string; added: number; removed: number };
  export type Entry = { name: string; folder: boolean };
  export type File = { text: string } | { too_big: true } | { not_text: true };

  export interface Thread {
    readonly id: string;
    readonly title: string;
    readonly project: string;
    readonly is_chat: boolean;
    readonly pull_request?: PullRequest;
    readonly github?: { readonly repository: string; readonly me?: string };
    readonly kept?: Json;
    readonly chosen?: Json;
    branch(): Promise<string | null>;
    screen(): Promise<{ says: string } | null>;
    changes(): Promise<Change[]>;
    diff(path: string): Promise<string>;
    list(path?: string): Promise<Entry[] | null>;
    read(path: string): Promise<File>;
    ask<T = Json>(url: string): Promise<T>;
    call<T = Json>(service: string, tool: string, input?: { [key: string]: Json }): Promise<T>;
    send(text: string): Promise<void>;
    start(it: { title: string; text: string; keep?: Json }): Promise<void>;
    keep(what: Json | undefined): Promise<void>;
    choose(what: Json | undefined): Promise<void>;
  }

  export type View = { readonly view: string };
  export type Button = { readonly label: string };
  export type Icon = "folder" | "file" | "passed" | "failed" | "running" | "skipped" | "person";
  export type Row<At = Json> = {
    title: string;
    icon?: Icon;
    mono?: boolean;
    detail?: string;
    counts?: [added: number, removed: number];
    body?: string;
    indent?: number;
    open?: At;
    buttons?: Button[];
  };
  export type Glance = { says?: string; more?: string; counts?: [added: number, removed: number]; badge?: number; failed?: boolean };

  export interface Extension<At = Json> {
    glance?(thread: Thread): Promise<Glance | undefined> | Glance | undefined;
    panel(thread: Thread, at?: At): Promise<View> | View;
    actions?: Record<string, (thread: Thread, about?: Json) => Promise<void> | void>;
  }

  export function extension<At = Json>(it: Extension<At>): Extension<At>;

  export function visible(markdown: string | null | undefined): string;

  type Some<T> = T | false | null | undefined;
  export const ui: {
    under(up: Json, view: View): View;
    column(...children: Some<View>[]): View;
    heading(text: string): View;
    text(text: string): View;
    quiet(text: string): View;
    markdown(text: string | null | undefined): View;
    facts(facts: Record<string, string>): View;
    rows<At>(rows: Row<At>[], more?: { find?: string }): View;
    diff(path: string, text: string): View;
    code(path: string, text: string, more?: { line?: number }): View;
    meter(label: string, percent: number): View;
    screen(): View;
    nothing(title: string, text: string): View;
    buttons(...buttons: Some<Button>[]): View;
    button(label: string, does: string, more?: { about?: Json; primary?: boolean; confirm?: string }): Button;
    link(label: string, url: string): Button;
  };
}
