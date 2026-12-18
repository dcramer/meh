export type Id = string;

export type Data = { text: string } | { base64: string } | { blob: { id: Id; bytes: number; text?: boolean } };

export type Block =
  | { type: "text"; text: string }
  | { type: "image"; mime: string; data: Data; name?: string; size?: { width: number; height: number } }
  | { type: "audio"; mime: string; data: Data }
  | { type: "resource_link"; uri: string; name: string; mime?: string }
  | { type: "resource"; uri: string; mime: string; data: Data }
  | { type: "structured"; value: unknown }
  | {
      type: "app";
      server: string;
      uri: string;
      html: Data;
      domains?: string[];
      input: unknown;
      result: unknown;
    };

export type Action = "read" | "edit" | "run" | "search" | "other";

export interface Step {
  id: string;
  action: Action;
  subject: string;
  status: "running" | "done" | "failed";
  files?: { path: string; added: number; removed: number }[];
  result?: Block[];
  helper?: string;
}

export interface ModelChoice {
  model: string;
  effort?: string;
}

export interface Usage {
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  cost_micros?: number;
}

export interface PlanItem {
  text: string;
  status: "pending" | "doing" | "done";
}

export interface BackgroundTask {
  id: string;
  subject: string;
}

export interface Wait {
  id: Id;
  for: { what: "threads"; threads: Id[] } | { what: "checks" | "review" | "time" | "unknown" };
  text: string;
  until_ms: number;
}

export interface PullRequest {
  number: number;
  url: string;
  state: "draft" | "open" | "merged" | "closed";
  checks: "none" | "pending" | "passing" | "failing";
  changes_requested: boolean;
}

export interface SubthreadNow {
  state: "needs_you" | "failed" | "unread" | "working" | "later" | "quiet";
  is_working: boolean;
  asks: string | null;
  device: string | null;
  pr: number | null;
}

export interface PrCard {
  number: number;
  url: string;
  title: string;
  state: PullRequest["state"];
  size: { files: number; added: number; removed: number } | null;
  trouble?: string | null;
}

export type CutOff = "meh" | "agent" | "unknown";

export interface Sender {
  thread: Id;
  title: string;
}

export interface Suggestion {
  id: Id;
  title: string;
  why: string;
  prompt: string;
}

export type SubthreadEnd = "finished" | "stopped" | "failed";

export type EventKind =
  | { kind: "created"; title: string; profile: Id; choice: ModelChoice; parent?: Id }
  | { kind: "renamed"; title: string }
  | { kind: "user_message"; id: Id; content: Block[]; device: Id | null; queued?: boolean; from?: Sender }
  | { kind: "delivered"; messages: Id[]; answers?: Id[] }
  | { kind: "message_edited"; id: Id; content: Block[] }
  | { kind: "message_removed"; id: Id }
  | { kind: "message_moved"; id: Id; before?: Id | null }
  | { kind: "turn_started" }
  | { kind: "agent_message"; id: Id; content: Block[] }
  | { kind: "replied"; id: Id; content: Block[] }
  | { kind: "plan"; items: PlanItem[] }
  | { kind: "compacted" }
  | ({ kind: "waiting" } & Wait)
  | { kind: "wait_over"; id: Id; end: "happened" | "too_late" | "cancelled"; note: string }
  | ({ kind: "step" } & Step)
  | { kind: "background"; tasks: BackgroundTask[] }
  | { kind: "shown"; content: Block[]; by: string }
  | { kind: "note"; text: string }
  | { kind: "asked"; id: Id; question: string; choices: string[]; pick: number | null; offer?: { title: string; prompt: string } }
  | { kind: "answered"; id: Id; answer: string; device: Id; queued?: boolean }
  | ({ kind: "suggested" } & Suggestion)
  | { kind: "suggestion_over"; id: Id; end: "started"; thread: Id }
  | { kind: "suggestion_over"; id: Id; end: "here" | "dismissed" | "withdrawn" | "unknown" }
  | { kind: "thread_split_off"; thread: Id; title: string }
  | { kind: "subthread_started"; thread: Id; title: string }
  | { kind: "subthread_finished"; thread: Id; summary: string; end?: SubthreadEnd }
  | { kind: "thread_told"; thread: Id; title: string; message: string }
  | { kind: "thread_read" | "thread_stopped"; thread: Id; title: string }
  | { kind: "model_changed"; choice: ModelChoice }
  | { kind: "paused"; window: string; until_ms: number; auto_resume: boolean; tries_again?: boolean; cut_off?: CutOff }
  | { kind: "resumed" }
  | { kind: "sign_in_needed"; text: string; told?: boolean }
  | {
      kind: "turn_finished";
      outcome: "finished" | "interrupted" | "failed";
      error?: string;
      usage: Usage;
    }
  | { kind: "pr_changed"; pr: PullRequest; note: string }
  | { kind: "pinned"; pinned: boolean }
  | { kind: "archived"; why: "by_hand" | "merged" | "closed" | "empty" | "with_parent" }
  | { kind: "restored" };

export type Event = { seq: number; at_ms: number } & EventKind;

export type Live =
  | { live: "text"; message: Id; append: string }
  | { live: "trouble"; text: string }
  | { live: "thinking" }
  | { live: "background"; task: string; command: string; output: string; last_output_ms: number | null };

export interface Summary {
  seq: number;
  title: string;
  profile: Id;
  choice: ModelChoice;
  parent: Id | null;
  running: boolean;
  question: Id | null;
  waiting_since_ms: number | null;
  paused_until_ms: number | null;
  auto_resume: boolean;
  tries_again?: boolean;
  cut_off?: CutOff;
  failed: boolean;
  pr: PullRequest | null;
  usage: Usage;
  last_active_ms: number;
  sign_in?: string;
  background?: BackgroundTask[];
}
