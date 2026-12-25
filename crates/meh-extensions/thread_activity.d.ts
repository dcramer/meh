declare module "meh" {
  export type ActionResult =
    | { "status": "done", thread?: string, no_effect?: boolean }
    | { "status": "changed" }
    | { "status": "refused", reason: string }
    | { "status": "unknown", reason: string };
  export type ActivityGroup = {
    id: string;
    title?: string;
    state: RunState;
    started_ms: number;
    ended_ms?: number;
    step_counts: Array<StepCount>;
    current_step?: StepSummary;
    result?: string;
    files: Array<Change>;
    omitted_files: number;
    omitted_steps: number;
    subagents: Array<Subagent>;
  };
  export type ActivityGroupDetails = {
    id: string;
    title?: string;
    prompt?: string;
    state: RunState;
    started_ms: number;
    ended_ms?: number;
    steps: Array<ActivityStep>;
    omitted_steps: number;
    files: Array<Change>;
    subagents: Array<SubagentDetails>;
  };
  export type ActivityStep = {
    id: string;
    kind: StepKind;
    target: string;
    description?: string;
    started_ms: number;
    ended_ms?: number;
    failed?: boolean;
    result?: string;
  };
  export type Interval = { state: IntervalState, started_ms: number, ended_ms?: number };
  export type IntervalState = "working" | "asking";
  export type MergeStatus =
    | "conflicts"
    | "checks_failed"
    | "changes_requested"
    | "dequeued"
    | "draft"
    | "checks_running"
    | "in_review"
    | "blocked"
    | "open"
    | "auto_merge"
    | "queued"
    | "ready"
    | "behind"
    | "merged"
    | "closed";
  export type Needs = "answer" | "sign_in" | "message";
  export type PlanItem = { text: string, status: PlanStatus };
  export type PlanProgress = { done: number, in_progress: number, total: number };
  export type PlanStatus = "pending" | "in_progress" | "done";
  export type PullRequestState = "draft" | "open" | "merged" | "closed";
  export type PullRequestStatus = { number: number, url: string, state: PullRequestState, status: MergeStatus };
  export type Question = { text: string, choices: Array<string> };
  export type RunState = "running" | "done" | "failed";
  export type StepCount = { kind: StepKind, count: number, last: StepSummary };
  export type StepKind = "read" | "edit" | "run" | "search" | "other";
  export type StepSummary = { kind: StepKind, target: string, description?: string };
  export type Subagent = {
    id: string;
    title?: string;
    state: RunState;
    started_ms: number;
    ended_ms?: number;
    current_step?: StepSummary;
    result?: string;
  };
  export type SubagentDetails = {
    id: string;
    title?: string;
    state: RunState;
    started_ms: number;
    ended_ms?: number;
    result?: string;
    steps: Array<ActivityStep>;
    omitted_steps: number;
  };
  export type ThreadActivities = { items: Array<ThreadActivity>, omitted: number };
  export type ThreadActivity = {
    thread: string;
    parent?: string;
    title: string;
    state: State;
    failed?: boolean;
    stopped?: boolean;
    offline?: boolean;
    needs?: Needs;
    sign_in_to?: string;
    question?: Question;
    answer?: string;
    problem?: string;
    waiting_on: Array<WaitingOn>;
    resumes_ms?: number;
    pull_requests: Array<PullRequestStatus>;
    omitted_pull_requests: number;
    plan?: PlanProgress;
    started_ms: number;
    ended_ms?: number;
    intervals: Array<Interval>;
    groups: Array<ActivityGroup>;
    omitted_groups: number;
  };
  export type ThreadDetails = {
    thread: string;
    plan: Array<PlanItem>;
    prompt?: string;
    answer?: string;
    problem?: string;
    question?: Question;
    groups: Array<ActivityGroupDetails>;
    omitted_groups: number;
  };
  export type WaitingOn =
    | { "kind": "threads", threads: string[] }
    | { "kind": "checks" }
    | { "kind": "review" }
    | { "kind": "queue" }
    | { "kind": "usage_limit" }
    | { "kind": "interruption" }
    | { "kind": "other", text: string };
}
