declare module "meh" {
  export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
  type Plain = null | boolean | number | string | readonly Plain[] | { readonly [key: string]: Plain | undefined };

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
    start(it: { title: string; text: string; save?: Plain }): Promise<void>;
    save(what: Plain | undefined): Promise<void>;
    save_for_project(what: Plain | undefined): Promise<void>;
  }

  export type State = "needs_you" | "failed" | "unread" | "working" | "later" | "quiet";
  export type Listed = { id: string; title: string; parent?: string; state: State };

  export interface Project {
    readonly id: string;
    readonly name: string;
    threads(): Promise<Listed[]>;
  }

  export type View = { readonly view: string };
  type Around = View & ({ readonly up: Plain } | { readonly search: Search });
  export type Button = { readonly label: string };
  type AskingButton = Button & { readonly ask: Asks | undefined };
  export type Icon = "folder" | "file" | "passed" | "failed" | "running" | "skipped" | "person";
  export type Row<At = Plain> = {
    title: string;
    icon?: Icon;
    mono?: boolean;
    detail?: string;
    counts?: [added: number, removed: number];
    body?: string;
    indent?: number;
    trend?: Point[];
    says?: string;
    buttons?: (Button & { readonly ask?: undefined })[];
  } & ({ open?: At; thread?: undefined } | { thread: string; open?: undefined });
  export type Point = { value: number | null; says: string };
  export type Share = { label: string; value: number; says: string };
  export type Box<At = Plain> = { below?: string } & (
    | { thread: string; detail?: string }
    | { id?: string; title: string; detail?: string; open?: At }
  );
  export type Choice<T extends Plain = Json> = { label: string; value: T };
  export type Asks = { label: string; initial?: string };
  export type Typed<T extends Json = Json> = { text: string; about?: T };
  export type Refused = Error & { status?: number; json?: Json };
  export type Glance = { says?: string; more?: string; counts?: [added: number, removed: number]; badge?: number; failed?: boolean };

  type Action<Its> = { does(its: Its, about?: Json): Promise<void> | void }["does"];

  export interface Panel<At = Json> {
    glance?(thread: Thread): Promise<Glance | undefined> | Glance | undefined;
    render(thread: PanelThread, at?: At): Promise<ViewOfThreads> | ViewOfThreads;
    actions?: Record<string, Action<ClickedThread>>;
  }

  export interface Page<At = Json, Of extends Project | Account = Project> {
    render(of: Of, at?: At): Promise<ViewOf<Of>> | ViewOf<Of>;
  }

  type ViewOf<Of> = Of extends Account ? ViewOfAccount : ViewOfThreads;

  interface AccountKnows {
    readonly account: { readonly signed_in: boolean; readonly user_id?: string };
    readonly sends_to?: Readonly<Choice>;
  }
  export interface Account extends AccountKnows {
    get<T = Json>(url: string): Promise<T>;
  }

  export type Destination = { url: string; pointer: string; label: string; value: Json };
  export interface ClickedAccount extends AccountKnows {
    post<T = Json>(url: string, body: Plain): Promise<T>;
    send_threads_to(it: Destination | undefined): Promise<void>;
  }

  export interface Settings<At = Json> {
    render(its: Account, at?: At): Promise<ViewOfSettings> | ViewOfSettings;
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

  export type Step = { label: string; open?: Plain };
  export type Search = { label: string; typed?: string; open?: { readonly [key: string]: Plain | undefined } };

  type Some<T> = T | false | "" | null | undefined;
  type Inside = View & { readonly up?: undefined; readonly search?: undefined; readonly data?: undefined };
  type HtmlView = View & { readonly data: Plain };
  type HtmlViewWithText = HtmlView & { readonly text: string };
  type HtmlViewWithThreads = HtmlViewWithText & { readonly threads: readonly ThreadRef[] };
  type ViewOfThreads = View & ({ readonly data?: undefined } | { readonly text: string });
  type ViewOfAccount = View & { readonly threads?: undefined };
  type ViewOfSettings = View & { readonly data?: undefined };
  export type ThreadRef = { thread: string; parent?: string };
  type Columns<Head extends readonly string[]> = number extends Head["length"] ? Head : Head["length"] extends 2 | 3 | 4 | 5 ? Head : "a table has 2 to 5 columns";
  export const ui: {
    under<Of extends View>(up: Plain, view: Of, more?: { trail?: Step[] }): Around & Of;
    search(it: Search, view: View & { readonly data?: undefined }): Around;
    column(...children: Some<Inside>[]): View;
    heading(text: string): View;
    text(text: string): View;
    quiet(text: string): View;
    markdown(text: string | null | undefined): View;
    facts(facts: Record<string, string>): View;
    rows<At>(rows: Row<At>[], more?: { find?: string }): View;
    graph<At>(boxes: Box<At>[]): View;
    html<Data>(it: { data?: Data; text: string; threads?: undefined }): HtmlViewWithText;
    html<Data>(it: { data?: Data; text?: undefined; threads?: undefined }): HtmlView;
    html<Data>(it: { data?: Data; text: string; threads: ThreadRef[] }): HtmlViewWithThreads;
    diff(path: string, text: string): View;
    code(path: string, text: string, more?: { line?: number; saves?: boolean }): View;
    file(path: string): View;
    meter(label: string, percent: number): View;
    shares(shares: Share[]): View;
    table<const Head extends readonly string[]>(head: Columns<Head>, rows: string[][]): View;
    nothing(title: string, text?: string): View;
    pick(label: string, choices: Choice<Plain>[], more?: { chosen?: Plain; does?: string; none?: string; create?: Choice<Plain>; detail?: string }): View;
    buttons(...buttons: Some<Button>[]): View;
    button(label: string, does: string, more?: { about?: Plain; primary?: boolean; confirm?: string; ask?: undefined }): Button;
    button(label: string, does: string, more?: { about?: Plain; primary?: boolean; confirm?: string; ask?: Asks }): AskingButton;
    link(label: string, url: string): Button;
  };

  export type RenderContext<Data = Json> = { readonly at?: Json; readonly data: Data; readonly theme: "dark" | "light"; readonly threads?: ThreadActivities };
  type OpenTarget =
    | { at: Plain; replace?: boolean; thread?: undefined; link?: undefined }
    | { thread: string; at?: undefined; replace?: undefined; link?: undefined }
    | { link: string; at?: undefined; replace?: undefined; thread?: undefined };
  export interface Meh<Data = Json> {
    on_render(fn: (context: RenderContext<Data>) => void): void;
    open(target: OpenTarget): Promise<void>;
    run_action(name: string, options?: { about?: Plain; confirm?: string }): Promise<ActionResult>;
    thread_details(thread: string): Promise<ThreadDetails>;
    set_state(value: Plain | undefined): void;
    readonly state: Json | undefined;
  }
  export type Color = "--meh-background" | "--meh-raised" | "--meh-raised-more" | "--meh-line" | "--meh-text" | "--meh-quiet" | "--meh-focus" | "--meh-needs-you" | "--meh-failed" | "--meh-news" | "--meh-added" | "--meh-removed" | "--meh-red" | "--meh-green" | "--meh-yellow" | "--meh-blue" | "--meh-magenta" | "--meh-cyan";
  export type Font = "--meh-font" | "--meh-mono";
}

declare module "meh/test" {
  import type { Change, Choice, Destination, Glance, Json, Listed, PullRequest, ThreadActivity, ThreadDetails } from "meh";

  type DeepPartial<T> = T extends readonly (infer Item)[] ? DeepPartial<Item>[] : T extends object ? { [Key in keyof T]?: DeepPartial<T[Key]> } : T;
  export type MockActivity = DeepPartial<ThreadActivity> & { thread: string; details?: DeepPartial<ThreadDetails> };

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
    activity?: MockActivity[];
  };
  export type MockProject = { id?: string; name?: string; threads?: Listed[]; activity?: MockActivity[] };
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
  type AtStep = { at?: Json };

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
    panel(input: ThreadInput & AtStep): Promise<Rendered>;
    page(input: (ProjectInput | AccountInput) & AtStep): Promise<Rendered>;
    settings(input: AccountInput): Promise<Rendered>;
    glance(input: ThreadInput): Promise<Glance | undefined>;
  };

  type Sample<Input> = Input & { clicks?: string[] };
  export type Samples = { panel?: Sample<ThreadInput>; page?: Sample<ProjectInput | AccountInput>; settings?: AccountInput };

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
