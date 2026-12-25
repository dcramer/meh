declare module "meh" {
  export type Details = {
    thread: string;
    plan: Array<PlanItem>;
    asked?: string;
    answer?: string;
    problem?: string;
    question?: Question;
    parts: Array<PartDetails>;
    omitted_parts?: number;
  };
  export type Did =
    | { "did": "done", thread?: string, says?: string, but?: string, nothing?: boolean }
    | { "did": "refused", why: string }
    | { "did": "changed" }
    | { "did": "may_have_worked", why: string };
  type DidSome = { kind: StepKind, many: number, last?: Doing };
  type Doing = { kind: StepKind, what: string, about?: string };
  export type HelperDetails = {
    id: string;
    title?: string;
    state: PartIs;
    from_ms: number;
    to_ms?: number;
    result?: string;
    steps: Array<WorkedStep>;
    omitted_steps?: number;
  };
  type Needs = "answer" | "sign_in" | "message";
  export type PartDetails = {
    id: string;
    title?: string;
    asked?: string;
    state: PartIs;
    from_ms: number;
    to_ms?: number;
    steps: Array<WorkedStep>;
    omitted_steps?: number;
    files: Array<Change>;
    helpers: Array<HelperDetails>;
  };
  type PartIs = "going" | "done" | "failed";
  export type PlanItem = { text: string, status: PlanStatus };
  type PlanSoFar = { done: number, doing: number, of: number };
  type PlanStatus = "pending" | "doing" | "done";
  type PrState = "draft" | "open" | "merged" | "closed";
  type PrStatus =
    | "conflicts"
    | "checks_fail"
    | "changes_requested"
    | "dropped"
    | "draft"
    | "checks_run"
    | "in_review"
    | "blocked"
    | "open"
    | "merges_itself"
    | "queued"
    | "ready"
    | "behind"
    | "merged"
    | "closed";
  type PullRequestOfWork = { number: number, url: string, state: PrState, status: PrStatus };
  export type Question = { text: string, choices: Array<string> };
  type Span = { is: Spent, from_ms: number, to_ms?: number };
  type Spent = "working" | "asking";
  type StepKind = "read" | "edit" | "run" | "search" | "other";
  type WaitsFor =
    | { "for": "threads", threads: string[] }
    | { "for": "checks" }
    | { "for": "review" }
    | { "for": "place" }
    | { "for": "limit" }
    | { "for": "cut_off" }
    | { "for": "other", text: string };
  export type Work = {
    thread: string;
    below?: string;
    title: string;
    state: State;
    failed?: boolean;
    stopped?: boolean;
    away?: boolean;
    needs?: Needs;
    sign_in_to?: string;
    question?: Question;
    answer?: string;
    problem?: string;
    waits: Array<WaitsFor>;
    until_ms?: number;
    pull_requests: Array<PullRequestOfWork>;
    omitted_pull_requests?: number;
    plan?: PlanSoFar;
    from_ms: number;
    to_ms?: number;
    spans: Array<Span>;
    parts: Array<WorkedPart>;
    omitted_parts?: number;
  };
  export type Worked = { items: Array<Work>, omitted: number };
  export type WorkedHelper = {
    id: string;
    title?: string;
    state: PartIs;
    from_ms: number;
    to_ms?: number;
    now?: Doing;
    result?: string;
  };
  export type WorkedPart = {
    id: string;
    title?: string;
    state: PartIs;
    from_ms: number;
    to_ms?: number;
    did: Array<DidSome>;
    now?: Doing;
    result?: string;
    files: Array<Change>;
    omitted_files?: number;
    omitted_steps?: number;
    helpers: Array<WorkedHelper>;
  };
  export type WorkedStep = {
    id: string;
    kind: StepKind;
    what: string;
    about?: string;
    from_ms: number;
    to_ms?: number;
    failed?: boolean;
    result?: string;
  };
  export {};
}
