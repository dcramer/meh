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
    readonly options?: Readonly<Record<string, boolean>>;
    readonly saved?: Json;
    readonly saved_for_project?: Json;
    readonly cache: Cache;
    branch(): Promise<string | null>;
    changes(): Promise<Change[]>;
    diff(path: string): Promise<string>;
    list(path?: string): Promise<Entry[] | null>;
    read(path: string): Promise<File>;
    search(words: string): Promise<string[]>;
  }

  export type Resource = { readonly data: Json; readonly failed?: undefined } | { readonly failed: string; readonly data?: undefined };

  export interface PanelThread extends Thread {
    subthreads(): Promise<Listed[]>;
  }

  export interface DrawnThread extends PanelThread {
    readonly resources?: { readonly [name: string]: Resource | undefined };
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
    readonly options?: Readonly<Record<string, boolean>>;
    threads(): Promise<Listed[]>;
  }

  export type View = { readonly view: string };
  type Around = View & ({ readonly up: Plain } | { readonly search: Search });
  export type Button = { readonly label: string };
  type AskingButton = Button & { readonly ask: Asks | undefined };
  export type Icon = "folder" | "file" | "passed" | "failed" | "running" | "skipped" | "person" | "project";
  export type Tone = "good" | "warn" | "bad";
  export type Stat = { label: string; value: string; detail?: string; tone?: Tone };
  export type ChartUnit = "ms" | "percent" | "count" | "usd";
  export type ChartSeries = { label: string; values: (number | null)[]; tone?: Tone };
  export type ChartMarker = { at: number; label: string; detail?: string };
  export type Chart = { label?: string; labels: string[]; series: ChartSeries[]; markers?: ChartMarker[]; unit?: ChartUnit };
  export type PageDestination<At = Plain> = { page?: string; at?: At };
  export type RowTiming = { start_ms: number; duration_ms: number };
  export type Row<At = Plain> = {
    title: string;
    icon?: Icon;
    tone?: Tone;
    mono?: boolean;
    detail?: string;
    counts?: [added: number, removed: number];
    body?: string;
    indent?: number;
    trend?: Point[];
    says?: string;
    timing?: RowTiming;
    buttons?: (Button & { readonly ask?: undefined })[];
  } & (
    | { open?: At; thread?: undefined; destination?: undefined }
    | { thread: string; open?: undefined; destination?: undefined }
    | { destination: PageDestination; open?: undefined; thread?: undefined }
  );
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
  type MayBe<T> = Promise<T> | T;
  export type Glance = { says?: string; more?: string; counts?: [added: number, removed: number]; badge?: number; tone?: Tone; failed?: boolean };
  export type PageGlance = { latest?: string; unread?: boolean; tone?: Tone };

  export type ActionFeedback = { copy?: string; toast?: string };
  type Action<Its> = { does(its: Its, about?: Json): Promise<ActionFeedback | void> | ActionFeedback | void }["does"];

  export type ArtifactFile = { readonly path: string; readonly mime: string; readonly bytes: number };
  export type ArtifactBundle = { readonly handle: string; readonly bytes: number; readonly sha256: string; readonly warnings: readonly string[] };
  export type HttpMethod = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  export type HttpOptions = {
    method?: HttpMethod;
    headers?: Record<string, string>;
    body?: Plain;
    body_handle?: string;
    compress?: "gzip";
  };
  export type HttpResponse<T = Json> = {
    readonly status: number;
    readonly headers?: Readonly<Record<string, string>>;
    readonly json?: T;
    readonly text?: string;
  };
  export interface HttpClient {
    request<T = Json>(url: string, options?: HttpOptions): Promise<HttpResponse<T>>;
    get<T = Json>(url: string, options?: Omit<HttpOptions, "method" | "body" | "body_handle">): Promise<HttpResponse<T>>;
    post<T = Json>(url: string, body?: Plain, options?: Omit<HttpOptions, "method" | "body">): Promise<HttpResponse<T>>;
    put<T = Json>(url: string, body?: Plain, options?: Omit<HttpOptions, "method" | "body">): Promise<HttpResponse<T>>;
    delete<T = Json>(url: string, options?: Omit<HttpOptions, "method" | "body" | "body_handle">): Promise<HttpResponse<T>>;
  }

  export interface Artifact {
    readonly id: string;
    readonly name: string;
    readonly icon?: string;
    readonly version: number;
    readonly state_rev: number;
    readonly updated_at_ms: number;
    readonly scope: "thread" | "space" | "project" | "global";
    readonly archived: boolean;
    readonly is_sandboxed: boolean;
    readonly hosts: readonly string[];
    readonly account?: { readonly signed_in: boolean };
    readonly saved?: Json;
    files(): Promise<ArtifactFile[]>;
    read(path: string): Promise<File>;
    state(): Promise<Json>;
    bundle(options?: { include_state?: boolean }): Promise<ArtifactBundle>;
  }

  interface HasCache {
    readonly cache: Cache;
  }

  export interface DrawnArtifact extends Artifact, HasCache {}

  export interface ClickedArtifact extends DrawnArtifact {
    readonly idempotency_key?: string;
    save(what: Plain | undefined): Promise<void>;
    readonly http: HttpClient;
  }

  export interface ReadOnlyToolContext {
    readonly artifact?: Artifact;
    readonly hosts: readonly string[];
  }

  export interface ToolContext {
    readonly artifact?: ClickedArtifact;
    readonly hosts: readonly string[];
    readonly http: HttpClient;
    readonly cache: Cache;
    readonly idempotency_key?: string;
  }

  export type ToolPromptFact = {
    icon?: string;
    words: string;
    more?: string;
    is_mono?: boolean;
  };

  export type ToolPromptHint = {
    title?: string;
    text?: string;
    caution?: string;
    button?: string;
    badge_icon?: string;
    tone?: "plain" | "caution" | "danger";
    says?: string;
    doing?: string;
    done?: string;
    declined?: string;
    facts?: ToolPromptFact[];
    include_state?: boolean;
  };

  export type ToolResult = {
    text: string;
    data?: Plain;
  };

  export type ToolHandler<Args = Record<string, Json>> =
    | ((ctx: ToolContext, args: Args) => MayBe<ToolResult | string>)
    | {
        describe?(ctx: ReadOnlyToolContext, args: Args): MayBe<ToolPromptHint | void>;
        run(ctx: ToolContext, args: Args): MayBe<ToolResult | string>;
      };

  export interface ArtifactPanel<At = Json> {
    glance?(artifact: DrawnArtifact): MayBe<Glance | void>;
    render(artifact: DrawnArtifact, at?: At): MayBe<ViewOfSettings>;
    actions?: Record<string, Action<ClickedArtifact>>;
  }

  export interface Panel<At = Json> {
    glance?(thread: Thread): Promise<Glance | undefined> | Glance | undefined;
    render(thread: DrawnThread, at?: At): Promise<ViewOfThreads> | ViewOfThreads;
    actions?: Record<string, Action<ClickedThread>>;
  }

  export type PageRenderOptions = { readonly reload: boolean };
  export interface Page<At = Json, Of extends Project | Account = Project> {
    glance?(of: Of & HasCache): MayBe<PageGlance | void>;
    render(of: Of & HasCache, at?: At, options?: PageRenderOptions): Promise<ViewOf<Of>> | ViewOf<Of>;
  }

  type ViewOf<Of> = Of extends Account ? ViewOfAccount : ViewOfThreads;

  export interface Cache {
    get<T = Json>(key: string): Promise<T | undefined>;
    set(key: string, value: Plain, options?: { ttl_ms?: number }): Promise<void>;
    add(key: string, value: Plain, options?: { ttl_ms?: number }): Promise<boolean>;
    delete(key: string): Promise<void>;
    clear(prefix?: string): Promise<void>;
  }

  interface AccountKnows {
    readonly account: { readonly signed_in: boolean; readonly site?: string; readonly user_id?: string };
    readonly sends_to?: Readonly<Choice>;
    readonly options?: Readonly<Record<string, boolean>>;
  }
  export interface Account extends AccountKnows {
    get<T = Json>(url: string, options?: { pages?: number }): Promise<T>;
  }
  export interface AccountPage extends Account {
    readonly cache: Cache;
  }

  export type Destination = { url: string; pointer: string; label: string; value: Json };
  export interface ClickedAccount extends AccountKnows, HasCache {
    post<T = Json>(url: string, body: Plain): Promise<T>;
    send_threads_to(it: Destination | undefined): Promise<void>;
  }

  export interface Settings<At = Json> {
    render(its: Account & HasCache, at?: At): Promise<ViewOfSettings> | ViewOfSettings;
    actions?: Record<string, Action<ClickedAccount>>;
  }

  export type ToolStepContent =
    | { readonly type: "text"; readonly text: string }
    | { readonly type: "image" | "audio" | "file"; readonly index: number; readonly mime: string; readonly bytes: number; readonly name?: string }
    | { readonly type: "structured"; readonly value: Json };

  export type ToolStep = {
    readonly tool: string;
    readonly status: "running" | "done" | "failed";
    readonly input?: Json;
    readonly content: readonly ToolStepContent[];
    readonly structured?: Json;
  };

  export type WidgetRender = (step: ToolStep) => ViewOfSettings | null | undefined;

  interface Parts<Of extends Project | Account, Pages extends Record<string, Project | Account> = Record<string, Of>> {
    panel: Panel;
    artifact: ArtifactPanel;
    page: Page<Json, Of>;
    pages: { [Name in keyof Pages]: Page<Json, Pages[Name]> };
    settings: Settings;
    widgets: Record<string, WidgetRender>;
    tools: Record<string, ToolHandler<any>>;
  }
  export type Extension<Of extends Project | Account = Project, Pages extends Record<string, Project | Account> = Record<string, Of>> = {
    [Part in keyof Parts<Of, Pages>]: Pick<Parts<Of, Pages>, Part> & Partial<Parts<Of, Pages>>;
  }[keyof Parts<Of, Pages>];

  export function extension<Of extends Project | Account = Project, Pages extends Record<string, Project | Account> = Record<string, Of>>(it: Extension<Of, Pages>): Extension<Of, Pages>;

  export function visible(markdown: string | null | undefined): string;

  export type Step = { label: string; open?: Plain };
  export type Search = { label: string; typed?: string; open?: { readonly [key: string]: Plain | undefined } };

  type Some<T> = T | false | "" | null | undefined;
  type Many<T> = Some<T> | readonly Some<T>[];
  type Inside = View & { readonly up?: undefined; readonly search?: undefined; readonly updated_ms?: undefined; readonly data?: undefined };
  type HtmlView = View & { readonly data: Plain };
  type HtmlViewWithText = HtmlView & { readonly text: string };
  type HtmlViewWithThreads = HtmlViewWithText & { readonly threads: readonly ThreadRef[] };
  type ViewOfThreads = View & ({ readonly data?: undefined } | { readonly text: string });
  type ViewOfAccount = View & { readonly threads?: undefined };
  type ViewOfSettings = View & { readonly data?: undefined; readonly updated_ms?: undefined };
  export type ThreadRef = { thread: string; parent?: string };
  type Columns<Head extends readonly string[]> = number extends Head["length"] ? Head : Head["length"] extends 2 | 3 | 4 | 5 ? Head : "a table has 2 to 5 columns";
  export const ui: {
    under<Of extends View>(up: Plain, view: Of, more?: { trail?: Step[] }): Around & Of;
    search(it: Search, view: View & { readonly data?: undefined }): Around;
    updated<Of extends View>(ms: number, view: Of): Of & { readonly updated_ms: number };
    column(...children: Many<Inside>[]): View;
    heading(text: string): View;
    text(text: string): View;
    quiet(text: string): View;
    status(label: string, more?: { tone?: Tone; detail?: string }): View;
    notice(text: string, more?: { tone?: Tone; title?: string }): View;
    copy_field(value: string, more?: { label?: string; open?: string; primary?: boolean }): View;
    markdown(text: string | null | undefined): View;
    facts(facts: Record<string, string>, more?: { code?: string[] }): View;
    rows<At>(rows: Row<At>[], more?: { find?: string; total_ms?: number }): View;
    graph<At>(boxes: Box<At>[]): View;
    html<Data>(it: { data?: Data; text: string; threads?: undefined }): HtmlViewWithText;
    html<Data>(it: { data?: Data; text?: undefined; threads?: undefined }): HtmlView;
    html<Data>(it: { data?: Data; text: string; threads: ThreadRef[] }): HtmlViewWithThreads;
    diff(path: string, text: string): View;
    code(path: string, text: string, more?: { line?: number; saves?: boolean }): View;
    file(path: string): View;
    meter(label: string, percent: number): View;
    shares(shares: Share[]): View;
    stats(stats: Stat[]): View;
    chart(spec: Chart): View;
    table<const Head extends readonly string[]>(head: Columns<Head>, rows: string[][]): View;
    nothing(title: string, text?: string): View;
    pick(label: string, choices: Choice<Plain>[], more?: { chosen?: Plain; does?: string; none?: string; create?: Choice<Plain>; detail?: string }): View;
    buttons(...buttons: Many<Button>[]): View;
    button(label: string, does: string, more?: { about?: Plain; primary?: boolean; danger?: boolean; quiet?: boolean; confirm?: string; ask?: undefined }): Button;
    button(label: string, does: string, more?: { about?: Plain; primary?: boolean; danger?: boolean; quiet?: boolean; confirm?: string; ask?: Asks }): AskingButton;
    link(label: string, url: string): Button;
    copy(label: string, text: string, more?: { primary?: boolean }): Button;
    prompt(label: string, text: string, more?: { source?: string; primary?: boolean }): Button;
    destination(label: string, target: PageDestination, more?: { primary?: boolean }): Button;
    sign_in(label: string, more?: { primary?: boolean }): Button;
  };

  export type Theme = "dark" | "light";
  export type Platform = "desktop" | "mobile";
  type DefaultPlain<T> = [T] extends [Json] ? ([Json] extends [T] ? Plain : T) : T;
  export type RenderContext<Data = Json, At = Json> = { readonly at?: At; readonly data: Data; readonly theme: Theme; readonly platform: Platform; readonly threads?: ThreadActivities };
  export type OpenTarget<At = Plain> =
    | { at: At; replace?: boolean; thread?: undefined; link?: undefined; prompt?: undefined }
    | { thread: string; at?: undefined; replace?: undefined; link?: undefined; prompt?: undefined }
    | { link: string; at?: undefined; replace?: undefined; thread?: undefined; prompt?: undefined }
    | { prompt: string | { text: string; source?: string }; at?: undefined; replace?: undefined; thread?: undefined; link?: undefined };
  export interface Meh<Data = Json, State = Json, At = Json> {
    on_render(fn: (context: RenderContext<Data, At>) => void): void;
    open(target: OpenTarget<DefaultPlain<At>>): Promise<void>;
    run_action(name: string, options?: { about?: Plain; confirm?: string }): Promise<ActionResult>;
    thread_details(thread: string): Promise<ThreadDetails>;
    copy(text: string): Promise<void>;
    refresh(): Promise<void>;
    set_state(value: DefaultPlain<State> | undefined): void;
    readonly state: State | undefined;
  }
  export type Color = "--meh-background" | "--meh-raised" | "--meh-raised-more" | "--meh-line" | "--meh-text" | "--meh-quiet" | "--meh-focus" | "--meh-needs-you" | "--meh-failed" | "--meh-news" | "--meh-added" | "--meh-removed" | "--meh-red" | "--meh-green" | "--meh-yellow" | "--meh-blue" | "--meh-magenta" | "--meh-cyan";
  export type Font = "--meh-font" | "--meh-mono";
  export type Radius = "--meh-radius-control" | "--meh-radius-card" | "--meh-radius-popup" | "--meh-radius-frame";
  export type Size = "--meh-size-title" | "--meh-size-heading" | "--meh-size-body" | "--meh-size-control" | "--meh-size-note" | "--meh-size-code" | "--meh-control-height";
  export type Motion = "--meh-duration-quick" | "--meh-duration-usual" | "--meh-duration-slow" | "--meh-easing";
  export type IconName =
    | "arrow-up-right"
    | "asterisk"
    | "bot"
    | "check"
    | "chevron-down"
    | "chevron-right"
    | "circle-stop"
    | "copy"
    | "external-link"
    | "file-text"
    | "folder"
    | "git-branch"
    | "git-merge"
    | "git-merge-conflict"
    | "git-pull-request"
    | "git-pull-request-arrow"
    | "git-pull-request-closed"
    | "git-pull-request-draft"
    | "list-filter"
    | "locate-fixed"
    | "maximize"
    | "minus"
    | "pencil"
    | "play"
    | "plus"
    | "refresh-cw"
    | "search"
    | "terminal"
    | "wrench"
    | "x";
}

declare module "meh/test" {
  import type { Cache, Change, Choice, Destination, Glance, Json, Listed, PageGlance, PullRequest, ThreadActivity, ThreadDetails, Tone, ToolPromptHint, ToolResult, ToolStep } from "meh";

  type DeepPartial<T> = T extends readonly (infer Item)[] ? DeepPartial<Item>[] : T extends object ? { [Key in keyof T]?: DeepPartial<T[Key]> } : T;
  export type MockActivity = DeepPartial<ThreadActivity> & { thread: string; details?: DeepPartial<ThreadDetails> };

  export type MockThread = {
    id?: string;
    title?: string;
    project?: string;
    is_chat?: boolean;
    pull_request?: PullRequest;
    github?: { repository: string };
    resources?: Record<string, { data: unknown } | { failed: string }>;
    options?: Record<string, boolean>;
    saved?: Json;
    saved_for_project?: Json;
    branch?: string | null;
    changes?: Change[];
    diffs?: Record<string, string>;
    files?: Record<string, string | { too_big: true } | { not_text: true } | null>;
    subthreads?: Listed[];
    activity?: MockActivity[];
  };
  export type MockProject = { id?: string; name?: string; options?: Record<string, boolean>; threads?: Listed[]; activity?: MockActivity[] };
  export type MockResponse = { status?: number; headers?: Record<string, string>; json?: unknown };
  export type MockAccount = {
    signed_in?: boolean;
    user_id?: string;
    sends_to?: Choice;
    options?: Record<string, boolean>;
    responses?: Record<string, MockResponse> | ((url: string, request: { method: "GET" | "POST"; body?: Json; pages?: number }) => MockResponse | undefined);
  };

  export type TestCache = Cache;

  export const cache: {
    open(): Promise<TestCache>;
  };

  export type MockArtifact = {
    id?: string;
    name?: string;
    icon?: string;
    version?: number;
    state_rev?: number;
    updated_at_ms?: number;
    scope?: "thread" | "space" | "project" | "global";
    archived?: boolean;
    is_sandboxed?: boolean;
    hosts?: string[];
    account?: { signed_in: boolean };
    saved?: Json;
    files?: Record<string, string>;
    state?: Json;
    responses?: Record<string, MockResponse> | ((url: string, request: { method: string; body?: Json; headers?: Record<string, string>; compress?: string }) => MockResponse | undefined);
  };
  type WithCache = { cache?: Pick<Cache, "get" | "set" | "delete" | "clear"> };
  type ArtifactInput = { artifact: MockArtifact } & WithCache;
  type ThreadInput = { thread: MockThread } & WithCache;
  type ProjectInput = { project: MockProject } & WithCache;
  type AccountInput = { account: MockAccount } & WithCache;
  type AccountPageInput = AccountInput;
  type NamedPage = { page?: string };
  type AtStep = { at?: Json };
  type ReloadStep = { reload?: boolean };

  export type Effects = {
    sent: string[];
    started: { title: string; text: string; save?: Json }[];
    saved: Json[];
    saved_for_project: Json[];
    posted: { url: string; body: Json }[];
    sends_threads_to: (Destination | null)[];
    http?: { method: string; url: string; headers?: Record<string, string>; body?: Json; compress?: string }[];
    copied?: string[];
    toasted?: string[];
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

  export type WidgetLink = { readonly label: string; readonly url: string };
  export type WidgetStat = { readonly label: string; readonly value: string; readonly detail?: string; readonly tone?: Tone };
  export type WidgetRow = {
    readonly title: string;
    readonly tone?: Tone;
    readonly mono?: boolean;
    readonly detail?: string;
    readonly body?: string;
    readonly indent?: number;
    readonly says?: string;
    readonly url?: string;
  };
  export type WidgetBlock =
    | { readonly block: "heading"; readonly text: string }
    | { readonly block: "text"; readonly text: string }
    | { readonly block: "quiet"; readonly text: string }
    | { readonly block: "stats"; readonly stats: WidgetStat[] }
    | { readonly block: "facts"; readonly rows: [string, string][]; readonly code?: string[] }
    | { readonly block: "rows"; readonly rows: WidgetRow[] };
  export type Widget = {
    readonly title?: string;
    readonly link?: WidgetLink;
    readonly blocks: WidgetBlock[];
  };

  export type ToolInput = {
    tool: string;
    args?: Record<string, Json>;
    artifact?: MockArtifact;
    mode?: "run" | "describe";
    idempotency_key?: string;
    cache?: TestCache;
  };

  export type ToolRan = {
    readonly result: ToolResult | ToolPromptHint | null;
    readonly effects: Effects;
    readonly saved?: Json;
  };

  export const render: {
    panel(input: ThreadInput & AtStep): Promise<Rendered>;
    artifact(input: ArtifactInput & AtStep): Promise<Rendered>;
    page(input: (ProjectInput | AccountInput) & NamedPage & AtStep & ReloadStep): Promise<Rendered>;
    settings(input: AccountInput): Promise<Rendered>;
    glance(input: ThreadInput): Promise<Glance | undefined>;
    glance(input: ArtifactInput): Promise<Glance | undefined>;
    glance(input: (ProjectInput | AccountInput) & NamedPage): Promise<PageGlance | undefined>;
    widget(step: ToolStep): Promise<Widget | undefined>;
    tool(input: ToolInput): Promise<ToolRan>;
  };

  type Sample<Input> = Input & { clicks?: string[] };
  export type Samples = { panel?: Sample<ThreadInput>; page?: Sample<ProjectInput | AccountInput>; pages?: Record<string, Sample<ProjectInput | AccountInput>>; settings?: AccountInput };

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
