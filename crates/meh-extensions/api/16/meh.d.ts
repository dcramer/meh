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
    readonly github?: { readonly repository: string };
    readonly saved?: Json;
    readonly saved_for_project?: Json;
    branch(): Promise<string | null>;
    changes(): Promise<Change[]>;
    diff(path: string): Promise<string>;
    list(path?: string): Promise<Entry[] | null>;
    read(path: string): Promise<File>;
    search(words: string): Promise<string[]>;
  }

  export interface PanelThread extends Thread {
    subthreads(): Promise<Listed[]>;
  }

  export interface ClickedThread extends PanelThread {
    send(text: string): Promise<void>;
    start(it: { title: string; text: string; save?: Json }): Promise<void>;
    save(what: Json | undefined): Promise<void>;
    save_for_project(what: Json | undefined): Promise<void>;
  }

  export type State = "needs_you" | "failed" | "unread" | "working" | "later" | "quiet";
  export type Listed = { id: string; title: string; parent?: string; state: State };

  export interface Project {
    readonly id: string;
    readonly name: string;
    threads(): Promise<Listed[]>;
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
    trend?: Point[];
    says?: string;
    buttons?: Button[];
  } & ({ open?: At; thread?: undefined } | { thread: string; open?: undefined });
  export type Point = { value: number | null; says: string };
  export type Share = { label: string; value: number; says: string };
  export type Box<At = Json> = { below?: string } & (
    | { thread: string; detail?: string }
    | { id?: string; title: string; detail?: string; open?: At }
  );
  export type Choice<T extends Json = Json> = { label: string; value: T };
  export type Asks = { label: string; initial?: string };
  export type Typed<T extends Json = Json> = { text: string; about?: T };
  export type Refused = Error & { status?: number; json?: Json };
  export type Glance = { says?: string; more?: string; counts?: [added: number, removed: number]; badge?: number; failed?: boolean };

  type Action<Its> = { does(its: Its, about?: Json): Promise<void> | void }["does"];

  export interface Panel<At = Json> {
    glance?(thread: Thread): Promise<Glance | undefined> | Glance | undefined;
    render(thread: PanelThread, at?: At): Promise<View> | View;
    actions?: Record<string, Action<ClickedThread>>;
  }

  export interface Page<At = Json, Of extends Project | Account = Project> {
    render(of: Of, at?: At): Promise<View> | View;
  }

  interface AccountKnows {
    readonly account: { readonly signed_in: boolean; readonly user_id?: string };
    readonly sends_to?: Readonly<Choice>;
  }
  export interface Account extends AccountKnows {
    get<T = Json>(url: string): Promise<T>;
  }

  export type Destination = { url: string; pointer: string; label: string; value: Json };
  export interface ClickedAccount extends AccountKnows {
    post<T = Json>(url: string, body: Json): Promise<T>;
    send_threads_to(it: Destination | undefined): Promise<void>;
  }

  export interface Settings<At = Json> {
    render(its: Account, at?: At): Promise<View> | View;
    actions?: Record<string, Action<ClickedAccount>>;
  }

  interface Parts<Of extends Project | Account> {
    panel: Panel;
    page: Page<Json, Of>;
    settings: Settings;
  }
  export type Extension<Of extends Project | Account = Project> = {
    [Part in keyof Parts<Of>]: Pick<Parts<Of>, Part> & Partial<Parts<Of>>;
  }[keyof Parts<Of>];

  export function extension<Of extends Project | Account = Project>(it: Extension<Of>): Extension<Of>;

  export function visible(markdown: string | null | undefined): string;

  export type Step = { label: string; open?: Json };
  export type Search = { label: string; typed?: string; open?: { [key: string]: Json } };

  type Some<T> = T | false | "" | null | undefined;
  export const ui: {
    under(up: Json, view: View, more?: { trail?: Step[] }): View;
    search(it: Search, view: View): View;
    column(...children: Some<View>[]): View;
    heading(text: string): View;
    text(text: string): View;
    quiet(text: string): View;
    markdown(text: string | null | undefined): View;
    facts(facts: Record<string, string>): View;
    rows<At>(rows: Row<At>[], more?: { find?: string }): View;
    graph<At>(boxes: Box<At>[]): View;
    diff(path: string, text: string): View;
    code(path: string, text: string, more?: { line?: number; saves?: boolean }): View;
    file(path: string): View;
    meter(label: string, percent: number): View;
    shares(shares: Share[]): View;
    table(head: string[], rows: string[][]): View;
    nothing(title: string, text?: string): View;
    pick(label: string, choices: Choice[], more?: { chosen?: Json; does?: string; none?: string; create?: Choice; detail?: string }): View;
    buttons(...buttons: Some<Button>[]): View;
    button(label: string, does: string, more?: { about?: Json; primary?: boolean; confirm?: string; ask?: Asks }): Button;
    link(label: string, url: string): Button;
  };
}
